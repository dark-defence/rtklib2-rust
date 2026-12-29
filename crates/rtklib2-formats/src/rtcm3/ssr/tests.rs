//! Test frames are made by a bit writer of the tests. Expected values are written by hand
//! from the field scales of the module; the field order follows the RTKLIB-EX source
//! (read). The values that RTKLIB-EX gives for stored messages are in
//! `tests/ssr_reference.rs`.

use super::*;
use crate::navmsg::bits::{set_bits, set_bitu};

/// A frame from fields `(width, value)` after the message number.
pub(super) fn frame(number: u32, fields: &[(usize, i64)]) -> Rtcm3Frame {
    let mut payload = vec![0_u8; 1023];
    set_bitu(&mut payload, 0, 12, number).unwrap();
    let mut pos = 12;
    for &(len, value) in fields {
        if value < 0 {
            set_bits(&mut payload, pos, len, value as i32).unwrap();
        } else {
            set_bitu(&mut payload, pos, len, value as u32).unwrap();
        }
        pos += len;
    }
    Rtcm3Frame::from_payload(&payload[..pos.div_ceil(8)]).unwrap()
}

/// A decoder at week 2442, time of week 1000 s.
pub(super) fn decoder() -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2442, 1000.0).unwrap());
    decoder
}

pub(super) fn message(output: Result<Rtcm3Output, Error>) -> SsrMessage {
    match output {
        Ok(Rtcm3Output::Corrections(message)) => message,
        other => panic!("no corrections: {other:?}"),
    }
}

/// The head of a GPS clock message: epoch, interval 2 (5 s), sync, issue 3, provider 500,
/// solution 6, count.
fn clock_head(tow: i64, sync: i64, count: i64) -> Vec<(usize, i64)> {
    vec![
        (20, tow),
        (4, 2),
        (1, sync),
        (4, 3),
        (16, 500),
        (4, 6),
        (6, count),
    ]
}

/// A combined message of GPS: the fields of one record as steps of the scales.
#[test]
fn combined_message_gives_orbit_and_clock() {
    let mut fields = vec![(20, 1030), (4, 3), (1, 1), (1, 1), (4, 2), (16, 7), (4, 1)];
    fields.extend([(6, 1), (6, 5), (8, 99)]);
    fields.extend([
        (22, 10_000),
        (20, -2500),
        (20, 1),
        (21, -5),
        (19, 2),
        (19, 0),
    ]);
    fields.extend([(22, -20_000), (21, 3), (27, -1)]);
    let got = message(decoder().decode_frame(&frame(1060, &fields)));
    assert_eq!((got.number, got.igs_subtype), (1060, None));
    assert_eq!((got.more_follows, got.provider, got.solution), (true, 7, 1));
    let time = Time::from_gps_week(2442, 1030.0).unwrap();
    assert_eq!(got.time, time);
    let satellite = Satellite::new(System::Gps, 5).unwrap();
    let validity = Validity::new(time, 10.0, 2);
    let mut orbit = OrbitCorrection::new(
        validity,
        99,
        [1.0, -1.0, 4e-4],
        [-5.0 * 1e-6, 2.0 * 4e-6, 0.0],
    );
    orbit.regional_datum = true;
    let clock = ClockCorrection::new(validity, [-2.0, 3.0 * 1e-6, -2e-8]);
    let expected = [
        (satellite, CorrectionPart::Orbit(orbit)),
        (satellite, CorrectionPart::Clock(clock)),
    ];
    assert_eq!(got.parts, expected);
    let mut store = Corrections::default();
    got.apply(&mut store);
    assert!(store.satellite(satellite).unwrap().clock.is_some());
    assert!(store.satellite(satellite).unwrap().orbit.is_some());
}

/// A head that does not fit is refused and moves no time; the head alone is taken.
#[test]
fn short_head_leaves_the_time() {
    let mut decoder = decoder();
    let before = decoder.time();
    let whole = frame(1058, &clock_head(1030, 0, 1));
    let short = &whole.payload()[..whole.payload().len() - 1];
    let short = Rtcm3Frame::from_payload(short).unwrap();
    assert!(matches!(
        decoder.decode_frame(&short),
        Err(Error::Rtcm3 { number: 1058, .. })
    ));
    assert_eq!(decoder.time(), before);
    let got = message(decoder.decode_frame(&whole));
    assert!(got.parts.is_empty() && !got.more_follows);
    assert_eq!(decoder.time(), Some(got.time));
    assert_ne!(decoder.time(), before);
}

/// Without a time the message is refused: known difference KD-RC5 of `Rtcm3Decoder`.
#[test]
fn message_needs_the_time() {
    let mut decoder = Rtcm3Decoder::new();
    assert!(
        decoder
            .decode_frame(&frame(1058, &clock_head(1030, 0, 0)))
            .is_err()
    );
    assert!(decoder.time().is_none());
}

/// GPS signal numbers of an RTCM message: 0 is 1C, 1 is 1P, 25 has no code. The signal
/// given twice keeps the last value; the values are in the order of the codes.
#[test]
fn code_biases_keep_the_last_value_of_a_signal() {
    let mut fields = clock_head(1030, 0, 1);
    fields.extend([(6, 3), (5, 4)]);
    fields.extend([(5, 1), (14, 100), (5, 0), (14, 200), (5, 25), (14, 300)]);
    fields.extend([(5, 1), (14, -400)]);
    let got = message(decoder().decode_frame(&frame(1059, &fields)));
    let validity = Validity::new(got.time, 5.0, 3);
    let values = vec![(Code::L1C, 2.0), (Code::L1P, -4.0)];
    let part = CorrectionPart::CodeBiases(CodeBiases::new(validity, values));
    let satellite = Satellite::new(System::Gps, 3).unwrap();
    assert_eq!(got.parts, [(satellite, part)]);
}

/// Accuracy index 37 and a high-rate clock of -2500 steps of 0.1 mm, for QZSS with its
/// 4-bit count and satellite number.
#[test]
fn accuracy_and_high_rate_clock() {
    let satellite = Satellite::new(System::Qzss, 194).unwrap();
    for (number, len, value) in [(1250, 6, 37), (1251, 22, -2500)] {
        let head = [(20, 1030), (4, 0), (1, 0), (4, 1), (16, 0), (4, 0), (4, 1)];
        let mut fields = head.to_vec();
        fields.extend([(4, 2), (len, value)]);
        let got = message(decoder().decode_frame(&frame(number, &fields)));
        let validity = Validity::new(got.time, 1.0, 1);
        let part = if number == 1250 {
            CorrectionPart::Accuracy(RangeAccuracy::new(validity, 37))
        } else {
            CorrectionPart::HighRateClock(HighRateClock::new(validity, -0.25))
        };
        assert_eq!(got.parts, [(satellite, part)]);
    }
}

/// The last bias of an RTCM phase bias message is read although the frame ends right
/// after it (KD-RS1): 1C and 1P of G07.
#[test]
fn last_phase_bias_is_read() {
    let mut fields = vec![
        (20, 1030),
        (4, 2),
        (1, 0),
        (4, 3),
        (16, 500),
        (4, 6),
        (2, 0),
    ];
    fields.extend([(6, 1), (6, 7), (5, 2), (9, 0), (8, 0)]);
    fields.extend([(5, 0), (7, 0), (20, 100), (5, 1), (7, 0), (20, 200)]);
    let got = message(decoder().decode_frame(&frame(1265, &fields)));
    let CorrectionPart::PhaseBiases(biases) = &got.parts[0].1 else {
        panic!("no phase biases");
    };
    assert_eq!(biases.values, [(Code::L1C, 0.01), (Code::L1P, 0.02)]);
}

/// IGS GPS phase biases (subtype 26): yaw 64 steps of 180/256 degrees, rate -16 steps of
/// 180/8192 degrees per second, 1C of 5000 steps of 0.1 mm. A converter takes the message
/// as data also with the sync flag.
#[test]
fn phase_biases_with_yaw_angle() {
    let mut fields = vec![(3, 1), (8, 26), (20, 1030), (4, 2), (1, 1), (4, 3)];
    fields.extend([(16, 500), (4, 6), (2, 2), (6, 1)]);
    fields.extend([
        (6, 8),
        (5, 1),
        (9, 64),
        (8, -16),
        (5, 0),
        (7, 127),
        (20, 5000),
    ]);
    let got = message(decoder().decode_frame(&frame(4076, &fields)));
    assert!(got.more_follows && got.is_data());
    let validity = Validity::new(got.time, 5.0, 3);
    let mut biases = PhaseBiases::new(validity, vec![(Code::L1C, 0.5)]);
    biases.yaw_angle = 45.0_f64.to_radians();
    biases.yaw_rate = (-0.3515625_f64).to_radians();
    let satellite = Satellite::new(System::Gps, 8).unwrap();
    assert_eq!(
        got.parts,
        [(satellite, CorrectionPart::PhaseBiases(biases))]
    );
}

/// A VTEC message of 2 layers of degree and order 1: cosine (0,0), (1,0), (1,1), then
/// sine (1,1), in steps of 1/200 TECU.
fn vtec_fields() -> Vec<(usize, i64)> {
    let mut fields = vec![(20, 1030), (4, 2), (1, 1), (4, 3), (16, 500), (4, 6)];
    fields.extend([(9, 40), (2, 1)]);
    for layer in [1, 2] {
        fields.extend([(8, 35 * layer), (4, 0), (4, 0)]);
        for value in [200, 400, 600, -800] {
            fields.push((16, value * layer));
        }
    }
    fields
}

/// Both layers keep their values (KD-RS2). The expected values are the fields times
/// their steps.
#[test]
fn vtec_keeps_all_layers() {
    let got = message(decoder().decode_frame(&frame(1264, &vtec_fields())));
    assert!(got.is_data() && got.parts.is_empty());
    assert_eq!(
        (got.more_follows, got.provider, got.solution),
        (true, 500, 6)
    );
    let ionosphere = got.ionosphere.clone().unwrap();
    assert_eq!(ionosphere.validity, Validity::new(got.time, 5.0, 3));
    assert_eq!(ionosphere.quality, 2.0);
    for (layer, factor) in ionosphere.layers.iter().zip([1.0, 2.0]) {
        assert_eq!(
            (layer.height, layer.degree, layer.order),
            (350_000.0 * factor, 1, 1)
        );
        assert_eq!(layer.cosine[0][0], factor);
        assert_eq!(layer.cosine[1][0], 2.0 * factor);
        assert_eq!(layer.cosine[1][1], 3.0 * factor);
        assert_eq!(layer.sine[1][1], -4.0 * factor);
    }
    assert_eq!(ionosphere.layers.len(), 2);
    let mut store = Corrections::default();
    got.apply(&mut store);
    assert_eq!(store.ionosphere, Some(ionosphere));
}

/// A second VTEC message takes the place of the first one in the store: the quality value
/// (field 9 of the message) is 40 steps of 0.05 TECU, then 60.
#[test]
fn a_new_vtec_replaces_the_old_one() {
    let mut fields = vtec_fields();
    let first = message(decoder().decode_frame(&frame(1264, &fields)));
    fields[6] = (9, 60);
    let second = message(decoder().decode_frame(&frame(1264, &fields)));
    assert_ne!(first.ionosphere, second.ionosphere);
    let mut store = Corrections::default();
    first.apply(&mut store);
    second.apply(&mut store);
    assert_eq!(store.ionosphere, second.ionosphere);
}

/// Each shorter frame is refused and leaves the time (KD-RS3); the whole one is taken.
#[test]
fn short_vtec_is_refused() {
    let whole = frame(1264, &vtec_fields());
    let mut decoder = decoder();
    let before = decoder.time();
    for len in 2..whole.payload().len() {
        let short = Rtcm3Frame::from_payload(&whole.payload()[..len]).unwrap();
        assert!(decoder.decode_frame(&short).is_err(), "{len}");
        assert_eq!(decoder.time(), before, "{len}");
    }
    assert!(decoder.decode_frame(&whole).is_ok());
    assert_ne!(decoder.time(), before);
}

/// A layer of degree and order 16 (KD-RS4): 153 cosine and 136 sine values, the last of
/// each at degree 16 and order 16.
#[test]
fn vtec_of_degree_16() {
    let mut fields = vec![(20, 1030), (4, 2), (1, 0), (4, 3), (16, 500), (4, 6)];
    fields.extend([(9, 40), (2, 0), (8, 45), (4, 15), (4, 15)]);
    fields.extend((1..=153 + 136).map(|value| (16, value)));
    let got = message(decoder().decode_frame(&frame(1264, &fields)));
    let layer = got.ionosphere.unwrap().layers.remove(0);
    assert_eq!((layer.degree, layer.order), (16, 16));
    assert_eq!(layer.cosine[16][0], 17.0 / 200.0);
    assert_eq!(layer.cosine[16][16], 153.0 / 200.0);
    assert_eq!(layer.sine[1][1], 154.0 / 200.0);
    assert_eq!(layer.sine[16][16], 289.0 / 200.0);
}

/// Subtype 201 of message 4076 gives the content of message 1264 (KD-RS5).
#[test]
fn igs_vtec_message_is_read() {
    let mut fields = vec![(3, 1), (8, 201)];
    fields.extend(vtec_fields());
    let got = message(decoder().decode_frame(&frame(4076, &fields)));
    let rtcm = message(decoder().decode_frame(&frame(1264, &vtec_fields())));
    assert_eq!((got.number, got.igs_subtype), (4076, Some(201)));
    assert_eq!(got.ionosphere, rtcm.ionosphere);
}
