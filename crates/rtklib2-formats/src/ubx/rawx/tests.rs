use super::super::Frame;
use super::super::frame::PayloadWriter;
use super::*;

// Sources of the expected values: the field table of 3.17.6 of UBX-22008968 R01
// (every payload is written byte by byte by `PayloadWriter` from it) and the C
// function `decode_rxmrawx` at the reference commit, worked by hand. Each test
// names the C lines of its rule. No expected value comes from this decoder.

const GPS: u8 = 0;
const SBAS: u8 = 1;
const GALILEO: u8 = 2;
const BEIDOU: u8 = 3;
const QZSS: u8 = 5;
const GLONASS: u8 = 6;
const NAVIC: u8 = 7;

/// `trkStat` bits (3.17.6).
const PR: u8 = 1;
const CP: u8 = 2;
const HALF: u8 = 4;
const SUB: u8 = 8;

/// One measurement with the values of the tests; change a field with the
/// struct syntax.
pub(crate) fn meas(gnss_id: u8, sv_id: u8) -> RawxMeasurement {
    RawxMeasurement {
        pr_m: 21_000_000.5,
        cp_cycles: 110_000_000.25,
        do_hz: -1500.5,
        gnss_id,
        sv_id,
        sig_id: 0,
        freq_id: 0,
        locktime_ms: 5000,
        cno_dbhz: 42,
        pr_std_index: 3,
        cp_std_index: 2,
        do_std_index: 1,
        pr_valid: true,
        cp_valid: true,
        half_cycle_valid: true,
        half_cycle_subtracted: false,
    }
}

pub(crate) fn rawx(version: u8, measurements: Vec<RawxMeasurement>) -> Rawx {
    Rawx {
        rcv_tow_s: 345_600.0,
        week: 2000,
        leap_s: 18,
        leap_sec_known: true,
        clock_reset: false,
        version,
        measurements,
    }
}

/// The payload of 3.17.6 written from a [`Rawx`], byte by byte.
pub(crate) fn payload(rawx: &Rawx) -> Vec<u8> {
    let mut w = PayloadWriter::new();
    w.put_r8(rawx.rcv_tow_s)
        .put_u2(rawx.week)
        .put_i1(rawx.leap_s)
        .put_u1(rawx.measurements.len() as u8)
        .put_u1(u8::from(rawx.leap_sec_known) | u8::from(rawx.clock_reset) << 1)
        .put_u1(rawx.version)
        .put_bytes(&[0, 0]);
    for m in &rawx.measurements {
        let mut track = 0;
        for (flag, bit) in [
            (m.pr_valid, PR),
            (m.cp_valid, CP),
            (m.half_cycle_valid, HALF),
            (m.half_cycle_subtracted, SUB),
        ] {
            if flag {
                track |= bit;
            }
        }
        w.put_r8(m.pr_m)
            .put_r8(m.cp_cycles)
            .put_r4(m.do_hz as f32)
            .put_u1(m.gnss_id)
            .put_u1(m.sv_id)
            .put_u1(m.sig_id)
            .put_u1(m.freq_id)
            .put_u2(m.locktime_ms)
            .put_u1(m.cno_dbhz)
            .put_u1(m.pr_std_index)
            .put_u1(m.cp_std_index)
            .put_u1(m.do_std_index)
            .put_u1(track)
            .put_u1(0);
    }
    w.finish()
}

fn sat(system: System, prn: u8) -> Satellite {
    Satellite::new(system, prn).unwrap()
}

/// An `svId` that is inside the PRN range of the system (SBAS starts at 120).
fn valid_sv(gnss_id: u8) -> u8 {
    if gnss_id == SBAS { 131 } else { 5 }
}

/// Decodes one message with a new decoder and gives the signals of the one
/// satellite that it must hold.
fn one(version: u8, m: RawxMeasurement) -> Option<SignalObs> {
    let epoch = RawxDecoder::new().decode(&rawx(version, vec![m])).unwrap();
    assert!(epoch.satellites.len() <= 1);
    let satellite = epoch.satellites.into_iter().next()?;
    assert_eq!(satellite.signals.len(), 1);
    satellite.signals.into_iter().next()
}

/// Decodes a message with a decoder that has state and gives the only signal.
fn next(decoder: &mut RawxDecoder, m: RawxMeasurement) -> SignalObs {
    let epoch = decoder.decode(&rawx(1, vec![m])).unwrap();
    epoch.satellites[0].signals[0].clone()
}

#[test]
fn field_test_three_measurements() {
    // Written from the table of 3.17.6; the numbers are chosen so that every field
    // differs. Offsets: rcvTow 0, week 8, leapS 10, numMeas 11, recStat 12,
    // version 13, then 32 bytes per measurement.
    let mut bytes = Vec::new();
    bytes.extend(345_678.125f64.to_le_bytes());
    bytes.extend(2345u16.to_le_bytes());
    bytes.push((-18i8) as u8);
    bytes.push(3);
    bytes.push(0b11); // leapSec and clkReset
    bytes.push(1);
    bytes.extend([0, 0]);
    // (prMes, cpMes, doMes, gnssId, svId, sigId, freqId, locktime, cno, prStdev,
    //  cpStdev, doStdev, trkStat)
    let rows = [
        (
            2.0e7f64, 1.0e8f64, 100.5f32, 0u8, 7u8, 3u8, 0u8, 1000u16, 45u8, 0x31u8, 0x22u8,
            0x13u8, 0b0111u8,
        ),
        (
            2.1e7, -1.1e8, -2000.25, 6, 9, 2, 11, 64500, 30, 0x0f, 0xf4, 0x7e, 0b1001,
        ),
        (3.6e7, 0.0, 0.0, 3, 1, 1, 0, 0, 0, 0x00, 0x0f, 0x00, 0b0000),
    ];
    for r in rows {
        bytes.extend(r.0.to_le_bytes());
        bytes.extend(r.1.to_le_bytes());
        bytes.extend(r.2.to_le_bytes());
        bytes.extend([r.3, r.4, r.5, r.6]);
        bytes.extend(r.7.to_le_bytes());
        bytes.extend([r.8, r.9, r.10, r.11, r.12, 0]);
    }
    assert_eq!(bytes.len(), 16 + 3 * 32);
    let decoded = Rawx::from_payload(&bytes).unwrap();
    assert_eq!(decoded.rcv_tow_s, 345_678.125);
    assert_eq!(decoded.week, 2345);
    assert_eq!(decoded.leap_s, -18);
    assert!(decoded.leap_sec_known && decoded.clock_reset);
    assert_eq!(decoded.version, 1);
    assert_eq!(decoded.measurements.len(), 3);

    let a = &decoded.measurements[0];
    assert_eq!((a.pr_m, a.cp_cycles, a.do_hz), (2.0e7, 1.0e8, 100.5));
    assert_eq!((a.gnss_id, a.sv_id, a.sig_id, a.freq_id), (0, 7, 3, 0));
    assert_eq!((a.locktime_ms, a.cno_dbhz), (1000, 45));
    // The index is bits 3 to 0 of the byte: 0x31 gives 1, 0x22 gives 2, 0x13 gives 3.
    assert_eq!((a.pr_std_index, a.cp_std_index, a.do_std_index), (1, 2, 3));
    assert!(a.pr_valid && a.cp_valid && a.half_cycle_valid);
    assert!(!a.half_cycle_subtracted);

    let b = &decoded.measurements[1];
    assert_eq!((b.pr_m, b.cp_cycles, b.do_hz), (2.1e7, -1.1e8, -2000.25));
    assert_eq!((b.gnss_id, b.sv_id, b.sig_id, b.freq_id), (6, 9, 2, 11));
    assert_eq!((b.locktime_ms, b.cno_dbhz), (64500, 30));
    assert_eq!(
        (b.pr_std_index, b.cp_std_index, b.do_std_index),
        (15, 4, 14)
    );
    assert!(b.pr_valid && !b.cp_valid && !b.half_cycle_valid);
    assert!(b.half_cycle_subtracted);

    let c = &decoded.measurements[2];
    assert_eq!((c.pr_m, c.cp_cycles, c.do_hz), (3.6e7, 0.0, 0.0));
    assert_eq!((c.gnss_id, c.sv_id, c.sig_id), (3, 1, 1));
    assert_eq!((c.locktime_ms, c.cno_dbhz), (0, 0));
    assert_eq!((c.pr_std_index, c.cp_std_index, c.do_std_index), (0, 15, 0));
    assert!(!c.pr_valid && !c.cp_valid && !c.half_cycle_valid);
    assert!(!c.half_cycle_subtracted);
}

#[test]
fn rec_stat_bits_are_separate() {
    let mut r = rawx(1, vec![]);
    for (leap, reset) in [(false, false), (true, false), (false, true), (true, true)] {
        r.leap_sec_known = leap;
        r.clock_reset = reset;
        let d = Rawx::from_payload(&payload(&r)).unwrap();
        assert_eq!((d.leap_sec_known, d.clock_reset), (leap, reset));
    }
}

#[test]
fn payload_round_trip_through_a_frame() {
    let r = rawx(1, vec![meas(GPS, 3), meas(GALILEO, 5)]);
    let frame = Frame::new(0x02, 0x15, payload(&r)).unwrap();
    assert_eq!(frame.decode::<Rawx>().unwrap().unwrap(), r);
    // Another id gives None.
    let other = Frame::new(0x02, 0x14, payload(&r)).unwrap();
    assert!(other.decode::<Rawx>().is_none());
}

#[test]
fn message_decoder_example_values_are_exact() {
    // R4 is widened without loss.
    let mut m = meas(GPS, 1);
    m.do_hz = -1234.5;
    let d = Rawx::from_payload(&payload(&rawx(1, vec![m]))).unwrap();
    assert_eq!(d.measurements[0].do_hz, -1234.5);
}

// ---- Length errors (C: src/rcv/ublox.c:390 and 399) ----

#[test]
fn length_errors_are_ubx_errors() {
    let full = payload(&rawx(1, vec![meas(GPS, 1), meas(GPS, 2)]));
    assert_eq!(full.len(), 16 + 64);
    // Shorter than 16 (C: len < 24, line 390).
    for len in 0..16 {
        let mut bytes = full[..len].to_vec();
        if len > 11 {
            bytes[11] = 0;
        }
        assert!(
            matches!(
                Rawx::from_payload(&bytes),
                Err(Error::Ubx {
                    class: 0x02,
                    id: 0x15,
                    ..
                })
            ),
            "length {len}"
        );
    }
    // 16 bytes and numMeas 0 is a message (C: len = 24 passes both checks).
    let mut empty = full[..16].to_vec();
    empty[11] = 0;
    assert!(Rawx::from_payload(&empty).unwrap().measurements.is_empty());
    // numMeas 2 and fewer bytes than 16 + 32 * 2 (C: line 399).
    for len in 16..full.len() {
        assert!(
            matches!(Rawx::from_payload(&full[..len]), Err(Error::Ubx { .. })),
            "length {len}"
        );
    }
    // Exact length and a longer payload (C accepts it, line 399).
    assert_eq!(Rawx::from_payload(&full).unwrap().measurements.len(), 2);
    let mut longer = full.clone();
    longer.extend([0xaa; 7]);
    assert_eq!(Rawx::from_payload(&longer).unwrap().measurements.len(), 2);
    // numMeas 255 with a short payload.
    let mut big = full[..16].to_vec();
    big[11] = 255;
    assert!(Rawx::from_payload(&big).is_err());
}

#[test]
fn no_payload_panics() {
    // Every byte value at the numMeas place and every length up to 140 bytes.
    let base = payload(&rawx(1, vec![meas(GPS, 1), meas(QZSS, 2), meas(BEIDOU, 3)]));
    for count in 0..=255u8 {
        for len in 0..140 {
            let mut bytes: Vec<u8> = base.iter().copied().cycle().take(len).collect();
            if len > 11 {
                bytes[11] = count;
            }
            if let Ok(r) = Rawx::from_payload(&bytes) {
                let _ = RawxDecoder::new().decode(&r);
            }
        }
    }
}

// ---- Tests of decode_rxmrawx ----

#[test]
fn week_zero_gives_no_epoch_and_no_state() {
    // C line 403: week 0 returns before the loop, so the Gen 9 flag (line 458)
    // is not set by it.
    let mut decoder = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    m.sig_id = 3;
    let mut r = rawx(1, vec![m]);
    r.week = 0;
    assert!(decoder.decode(&r).is_none());
    // Still the Gen 8 limit 5: cpStdev 6 is invalid.
    let mut m = meas(GPS, 1);
    m.cp_std_index = 6;
    assert_eq!(next(&mut decoder, m).phase, None);
}

#[test]
fn time_is_gpst2time_of_week_and_tow() {
    // C line 407: gpst2time(week,tow) = GPS origin + week * 604800 + tow. By hand:
    // the origin 1980-01-06 is 315964800 s after 1970-01-01; 2000 weeks are
    // 1209600000 s; the time of week adds 345600 s; the sum is 1525910400 s, and
    // the fraction is .25.
    let mut r = rawx(1, vec![]);
    r.week = 2000;
    r.rcv_tow_s = 345_600.25;
    let epoch = RawxDecoder::new().decode(&r).unwrap();
    assert_eq!(epoch.time.secs(), 315_964_800 + 1_209_600_000 + 345_600);
    assert_eq!(epoch.time.frac(), 0.25);
}

#[test]
fn trk_stat_bits_are_separate() {
    // 3.17.6: trkStat is the byte at 16 + 30 of the payload for the first
    // measurement; bit 0 prValid, bit 1 cpValid, bit 2 halfCyc, bit 3 subHalfCyc.
    // The bytes are written by hand, one flag bit at a time, and every other
    // byte of the payload is 0.
    const TRK_STAT_BYTE: usize = 16 + 30;
    let rows: [(u8, [bool; 4]); 5] = [
        (0b0000, [false, false, false, false]),
        (0b0001, [true, false, false, false]),
        (0b0010, [false, true, false, false]),
        (0b0100, [false, false, true, false]),
        (0b1000, [false, false, false, true]),
    ];
    for (track, expected) in rows {
        let mut bytes = vec![0u8; 16 + 32];
        bytes[11] = 1; // numMeas
        bytes[TRK_STAT_BYTE] = track;
        let m = &Rawx::from_payload(&bytes).unwrap().measurements[0];
        assert_eq!(
            [
                m.pr_valid,
                m.cp_valid,
                m.half_cycle_valid,
                m.half_cycle_subtracted
            ],
            expected,
            "trkStat {track:#06b}"
        );
    }
}

#[test]
fn bad_time_of_week_gives_no_epoch() {
    // K3.
    for tow in [f64::NAN, f64::INFINITY, 2.0e9, -2.0e9] {
        let mut r = rawx(1, vec![meas(GPS, 1)]);
        r.rcv_tow_s = tow;
        assert!(RawxDecoder::new().decode(&r).is_none(), "{tow}");
    }
}

#[test]
fn bad_time_of_week_changes_no_state() {
    // K3. C uses tow 0 for a value outside +-1E9 (`src/rtkcmn.c:1676`) and runs the
    // loop; for NaN the test is false and the `(int)` conversion is undefined. This
    // decoder returns before the loop, and the test proves that no state changes.
    // First a good epoch: GPS 1 L1 C/A with lock time 5000 ms.
    let mut d = RawxDecoder::new();
    let mut good = meas(GPS, 1);
    good.locktime_ms = 5000;
    assert_eq!(next(&mut d, good.clone()).lli, 0);
    // A message with a bad time, sigId 3 (above 1, line 458, would set the Gen 9
    // flag) and a lock time of 9000 ms for the same signal (line 507 would store
    // it), and a GLONASS channel (line 473).
    let mut bad_sig = meas(GPS, 1);
    bad_sig.sig_id = 3;
    let mut bad_lock = meas(GPS, 1);
    bad_lock.locktime_ms = 9000;
    let mut glonass = meas(GLONASS, 8);
    glonass.freq_id = 13;
    let mut r = rawx(1, vec![bad_sig, bad_lock, glonass]);
    r.rcv_tow_s = f64::NAN;
    assert!(d.decode(&r).is_none());
    assert_eq!(d.glonass_channel(sat(System::Glonass, 8)), None);
    // Lock time 5000 again with cpStdev 6: the phase is still invalid (Gen 8 limit
    // 5, lines 421-423; a Gen 9 flag would make it valid). This epoch alone does
    // not show the lock time: a stored 9000 would only set the pending slip
    // (lines 503 and 506), and the phase is invalid, so line 516 does not report it.
    let mut again = good.clone();
    again.cp_std_index = 6;
    let s = next(&mut d, again);
    assert_eq!((s.phase, s.lli), (None, 0));
    // Lock time 6000 with a valid phase: no fall from the kept 5000, nothing
    // pending, LLI 0. With 9000 stored by the bad message, line 503 gives a slip at
    // the epoch before, and line 516 reports it here.
    let mut last = good;
    last.locktime_ms = 6000;
    let s = next(&mut d, last);
    assert_eq!((s.phase.is_some(), s.lli), (true, 0));
}

#[test]
fn glonass_channel_is_set_for_a_signal_that_is_dropped() {
    // C line 473 sets the channel before `sig_idx` (line 485) drops the signal.
    // `ubx_sig` (lines 187-190) has GLONASS sigId 0 and 2 only, so sigId 1 gives
    // CODE_NONE, which has no frequency index: `sig_idx` returns -1.
    let mut d = RawxDecoder::new();
    let mut m = meas(GLONASS, 8);
    m.sig_id = 1;
    m.freq_id = 12; // slot 5
    let epoch = d.decode(&rawx(1, vec![m])).unwrap();
    assert!(epoch.satellites.is_empty());
    assert_eq!(d.glonass_channel(sat(System::Glonass, 8)), Some(5));
}

#[test]
fn plain_measurement_gives_every_value() {
    // Lines 444-446, 456-457 (valid), 534-541, GPS L1 C/A (sigId 0, version 1).
    let s = one(1, meas(GPS, 4)).unwrap();
    assert_eq!(s.code, Code::L1C);
    assert_eq!(s.pseudorange, Some(21_000_000.5));
    assert_eq!(s.phase, Some(110_000_000.25));
    assert_eq!(s.doppler, Some(-1500.5));
    assert_eq!(s.snr, Some(42.0));
    // lockt 5000 ms > 0, not below the old 0, halfc 0 = old 0, cpstd 2 < 15: no
    // slip; half cycle valid: LLI 0.
    assert_eq!(s.lli, 0);
}

#[test]
fn pseudorange_is_invalid_when_pr_valid_is_clear() {
    // Line 456: !(tstat&1) gives P=0.0.
    let mut m = meas(GPS, 1);
    m.pr_valid = false;
    let s = one(1, m).unwrap();
    assert_eq!(s.pseudorange, None);
    assert_eq!(s.phase, Some(110_000_000.25));
}

#[test]
fn phase_is_invalid_for_each_of_the_three_reasons() {
    // Line 457: !(tstat&2) || L==-0.5 || cpstd>cpstd_valid gives L=0.0.
    let mut a = meas(GPS, 1);
    a.cp_valid = false;
    assert_eq!(one(1, a).unwrap().phase, None);
    let mut b = meas(GPS, 1);
    b.cp_cycles = -0.5;
    assert_eq!(one(1, b).unwrap().phase, None);
    let mut b2 = meas(GPS, 1);
    b2.cp_cycles = -0.25; // not the marker value
    assert_eq!(one(1, b2).unwrap().phase, Some(-0.25));
    let mut c = meas(GPS, 1);
    c.cp_std_index = 6; // Gen 8 limit is 5
    assert_eq!(one(1, c).unwrap().phase, None);
    // A phase of exactly 0.0 is "not there" in C and here.
    let mut d = meas(GPS, 1);
    d.cp_cycles = 0.0;
    assert_eq!(one(1, d).unwrap().phase, None);
}

#[test]
fn gen8_and_gen9_limits() {
    // Lines 420-423 and 458. Gen 8 (the start): limit 5.
    let mut d = RawxDecoder::new();
    for (std, valid) in [(4u8, true), (5, true), (6, false), (14, false)] {
        let mut m = meas(GPS, 1);
        m.cp_std_index = std;
        assert_eq!(next(&mut d, m).phase.is_some(), valid, "gen8 {std}");
    }
    // A message with sigId 3: the limit of THIS message is still 5 (it was chosen
    // before the loop), line 421-423 before line 458.
    let mut m = meas(GPS, 1);
    m.sig_id = 3;
    m.cp_std_index = 6;
    assert_eq!(next(&mut d, m).phase, None);
    // From the next message the limit is 14.
    for (std, valid) in [(5u8, true), (6, true), (14, true), (15, false)] {
        let mut m = meas(GPS, 1);
        m.cp_std_index = std;
        assert_eq!(next(&mut d, m).phase.is_some(), valid, "gen9 {std}");
    }
}

#[test]
fn gen9_flag_is_set_by_a_dropped_measurement() {
    // Line 458 is before the system check (460), so a measurement of an unknown
    // system with sigId 2 sets the flag.
    let mut d = RawxDecoder::new();
    let mut m = meas(4, 1); // IMES, no system
    m.sig_id = 2;
    assert!(d.decode(&rawx(1, vec![m])).unwrap().satellites.is_empty());
    let mut m = meas(GPS, 1);
    m.cp_std_index = 6;
    assert!(next(&mut d, m).phase.is_some());
    // sigId 1 does not set it (the test is sigid>1).
    let mut d = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    m.sig_id = 1;
    let _ = d.decode(&rawx(1, vec![m]));
    let mut m = meas(GPS, 1);
    m.cp_std_index = 6;
    assert!(next(&mut d, m).phase.is_none());
}

#[test]
fn unknown_systems_and_satellites_are_dropped() {
    // Lines 460-463 (ubx_sys gives 0 for gnssId 4 IMES, 8, 255) and 465-471.
    let measurements = vec![
        meas(4, 1),
        meas(8, 1),
        meas(255, 1),
        meas(GLONASS, 255), // line 466, no warning in C
        meas(GLONASS, 28),  // outside the C PRN range (src/rtklib.h:174)
        meas(BEIDOU, 51),   // outside the C PRN range (src/rtklib.h:211)
        meas(GPS, 0),
        meas(GPS, 33),
        meas(GPS, 9), // the only one that stays
    ];
    let epoch = RawxDecoder::new().decode(&rawx(1, measurements)).unwrap();
    assert_eq!(epoch.satellites.len(), 1);
    assert_eq!(epoch.satellites[0].satellite, sat(System::Gps, 9));
}

#[test]
fn qzss_prn_is_sv_id_plus_192() {
    // Line 464.
    let epoch = RawxDecoder::new()
        .decode(&rawx(1, vec![meas(QZSS, 1), meas(QZSS, 10)]))
        .unwrap();
    let prns: Vec<u8> = epoch.satellites.iter().map(|s| s.satellite.prn()).collect();
    assert_eq!(prns, [193, 202]);
    assert!(
        epoch
            .satellites
            .iter()
            .all(|s| s.satellite.system() == System::Qzss)
    );
}

#[test]
fn glonass_channel_is_freq_id_minus_7_and_set_once() {
    // Lines 472-474: set when 0 (not set), frqid-7+8.
    let mut d = RawxDecoder::new();
    let r8 = sat(System::Glonass, 8);
    let r9 = sat(System::Glonass, 9);
    assert_eq!(d.glonass_channel(r8), None);
    let mut a = meas(GLONASS, 8);
    a.freq_id = 13; // slot 6
    let mut b = meas(GLONASS, 9);
    b.freq_id = 0; // slot -7
    let mut c = meas(GPS, 1);
    c.freq_id = 9; // not GLONASS: no channel
    d.decode(&rawx(1, vec![a, b, c])).unwrap();
    assert_eq!(d.glonass_channel(r8), Some(6));
    assert_eq!(d.glonass_channel(r9), Some(-7));
    assert_eq!(d.glonass_channel(sat(System::Gps, 1)), None);
    // A later value does not replace the first one.
    let mut a = meas(GLONASS, 8);
    a.freq_id = 7;
    d.decode(&rawx(1, vec![a])).unwrap();
    assert_eq!(d.glonass_channel(r8), Some(6));
    // svId 255 has no channel; an unset satellite has none.
    let mut e = meas(GLONASS, 255);
    e.freq_id = 9;
    d.decode(&rawx(1, vec![e])).unwrap();
    assert_eq!(d.glonass_channel(sat(System::Glonass, 10)), None);
    // K4: freqId 255 minus 7 is 248, which is not an i8.
    let mut f = meas(GLONASS, 11);
    f.freq_id = 255;
    d.decode(&rawx(1, vec![f])).unwrap();
    assert_eq!(d.glonass_channel(sat(System::Glonass, 11)), None);
}

#[test]
fn beidou_geo_phase_gets_half_a_cycle() {
    // Lines 495-497: prn<=5 || prn>=59, and only for a valid phase (L!=0.0).
    for (prn, shifted) in [(1u8, true), (5, true), (6, false), (30, false), (50, false)] {
        let s = one(1, meas(BEIDOU, prn)).unwrap();
        let expected = 110_000_000.25 + if shifted { 0.5 } else { 0.0 };
        assert_eq!(s.phase, Some(expected), "C{prn}");
    }
    // An invalid phase stays invalid (L!=0.0 is false).
    let mut m = meas(BEIDOU, 2);
    m.cp_valid = false;
    assert_eq!(one(1, m).unwrap().phase, None);
    // Other systems with a small PRN are not shifted.
    assert_eq!(one(1, meas(GPS, 2)).unwrap().phase, Some(110_000_000.25));
}

#[test]
fn slip_on_lock_time_zero() {
    // Line 503: lockt==0. Then line 506 keeps the flag until a valid phase.
    let mut d = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    m.locktime_ms = 0;
    assert_eq!(next(&mut d, m).lli, LLI_SLIP);
    // Next epoch, lock time grows, phase valid: the flag was cleared at line 542.
    let mut m = meas(GPS, 1);
    m.locktime_ms = 1000;
    assert_eq!(next(&mut d, m).lli, 0);
}

#[test]
fn slip_on_falling_lock_time() {
    // Line 503: lockt*1E-3 < raw->lockt. Equal is no slip.
    let mut d = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    m.locktime_ms = 5000;
    assert_eq!(next(&mut d, m).lli, 0);
    let mut m = meas(GPS, 1);
    m.locktime_ms = 5000; // equal
    assert_eq!(next(&mut d, m).lli, 0);
    let mut m = meas(GPS, 1);
    m.locktime_ms = 4999; // falls
    assert_eq!(next(&mut d, m).lli, LLI_SLIP);
    let mut m = meas(GPS, 1);
    m.locktime_ms = 5000; // grows again from 4999
    assert_eq!(next(&mut d, m).lli, 0);
}

#[test]
fn lock_time_state_is_kept_for_each_signal() {
    // State is per satellite and slot: L5 falling does not slip L1.
    let mut d = RawxDecoder::new();
    let mut l1 = meas(GPS, 1);
    l1.locktime_ms = 9000;
    let mut l5 = meas(GPS, 1);
    l5.sig_id = 6;
    l5.locktime_ms = 9000;
    d.decode(&rawx(1, vec![l1.clone(), l5.clone()])).unwrap();
    l1.locktime_ms = 9500;
    l5.locktime_ms = 100;
    let epoch = d.decode(&rawx(1, vec![l1, l5])).unwrap();
    let signals = &epoch.satellites[0].signals;
    assert_eq!((signals[0].code, signals[0].lli), (Code::L1C, 0));
    assert_eq!((signals[1].code, signals[1].lli), (Code::L5I, LLI_SLIP));
    // Another satellite is independent too.
    let mut other = meas(GPS, 2);
    other.locktime_ms = 100;
    assert_eq!(next(&mut d, other).lli, 0);
}

#[test]
fn slip_on_half_cycle_subtracted_change() {
    // Lines 504, 513-514 and 511. The old bit starts at 0.
    let mut d = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    m.half_cycle_subtracted = true; // 0 -> 1: change
    assert_eq!(next(&mut d, m.clone()).lli, LLI_HALFA | LLI_SLIP);
    // 1 -> 1: no change, HALFA stays.
    m.locktime_ms = 6000;
    assert_eq!(next(&mut d, m).lli, LLI_HALFA);
    // 1 -> 0: change, no HALFA.
    let mut m = meas(GPS, 1);
    m.locktime_ms = 7000;
    assert_eq!(next(&mut d, m).lli, LLI_SLIP);
}

#[test]
fn slip_on_cp_std_of_15_and_carry_to_the_next_valid_phase() {
    // Line 505: cpstd>=15 is a slip. The phase of this epoch is invalid (15 is above
    // both limits), so line 516 does not report it; line 506 stores the flag and
    // line 542 clears it only after a valid phase.
    let mut d = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    assert_eq!(next(&mut d, m.clone()).lli, 0);
    m.locktime_ms = 6000;
    m.cp_std_index = 15;
    let s = next(&mut d, m.clone());
    assert_eq!((s.phase, s.lli), (None, 0));
    // Another epoch with no valid phase: still carried, still not reported.
    m.locktime_ms = 7000;
    m.cp_valid = false;
    m.cp_std_index = 2;
    let s = next(&mut d, m.clone());
    assert_eq!((s.phase, s.lli), (None, 0));
    // The first valid phase after the slip carries LLI_SLIP.
    m.locktime_ms = 8000;
    m.cp_valid = true;
    let s = next(&mut d, m.clone());
    assert_eq!((s.phase.is_some(), s.lli), (true, LLI_SLIP));
    // And only that one.
    m.locktime_ms = 9000;
    assert_eq!(next(&mut d, m).lli, 0);
}

#[test]
fn cp_std_of_14_is_no_slip() {
    // Line 505 uses >= 15.
    let mut d = RawxDecoder::new();
    let mut m = meas(GPS, 1);
    m.sig_id = 3; // Gen 9 from the next message
    let _ = next(&mut d, m);
    let mut m = meas(GPS, 1);
    m.sig_id = 3;
    m.cp_std_index = 14;
    m.locktime_ms = 6000;
    let s = next(&mut d, m);
    assert_eq!((s.phase.is_some(), s.lli), (true, 0));
}

#[test]
fn lli_halfc_when_the_half_cycle_is_not_valid() {
    // Line 509: !halfv && L!=0.0.
    let mut m = meas(GPS, 1);
    m.half_cycle_valid = false;
    assert_eq!(one(1, m.clone()).unwrap().lli, LLI_HALFC);
    // With an invalid phase there is no flag.
    m.cp_valid = false;
    assert_eq!(one(1, m).unwrap().lli, 0);
}

#[test]
fn lli_halfa_when_the_half_cycle_is_subtracted() {
    // Line 511 together with line 513 (first epoch: change from 0 to 1).
    let mut m = meas(GPS, 1);
    m.half_cycle_subtracted = true;
    m.half_cycle_valid = false;
    assert_eq!(one(1, m).unwrap().lli, LLI_HALFC | LLI_HALFA | LLI_SLIP);
}

#[test]
fn lli_halfa_is_set_even_when_the_phase_is_invalid() {
    // Line 511 has no test of L.
    let mut m = meas(GPS, 1);
    m.half_cycle_subtracted = true;
    m.cp_valid = false;
    let s = one(1, m).unwrap();
    assert_eq!((s.phase, s.lli), (None, LLI_HALFA | LLI_SLIP));
}

#[test]
fn sbas_half_cycle_rule() {
    // Lines 498-499: lockt>8000 gives valid; the bit trkStat&4 is not used.
    for (lock, bit, lli) in [
        (8000u16, true, LLI_HALFC),
        (8001, false, 0),
        (64500, false, 0),
        (1, true, LLI_HALFC),
    ] {
        let mut m = meas(SBAS, 131);
        m.locktime_ms = lock;
        m.half_cycle_valid = bit;
        let s = one(1, m).unwrap();
        // The first lock time is above 0, so there is no slip.
        assert_eq!(s.lli, lli, "lock {lock} bit {bit}");
    }
    // The same numbers for GPS use the bit.
    let mut m = meas(GPS, 1);
    m.locktime_ms = 8001;
    m.half_cycle_valid = false;
    assert_eq!(one(1, m).unwrap().lli, LLI_HALFC);
}

#[test]
fn version_0_codes_ignore_the_sig_id() {
    // Line 482: BeiDou 2I, Galileo 1X, every other system 1C.
    for (gnss, sv, code) in [
        (GPS, 1u8, Code::L1C),
        (GLONASS, 1, Code::L1C),
        (GALILEO, 1, Code::L1X),
        (BEIDOU, 7, Code::L2I),
        (QZSS, 1, Code::L1C),
        (SBAS, 131, Code::L1C),
        (NAVIC, 1, Code::L1C),
    ] {
        for sig_id in [0u8, 3, 9, 200] {
            let mut m = meas(gnss, sv);
            m.sig_id = sig_id;
            assert_eq!(one(0, m).unwrap().code, code, "{gnss} sig {sig_id}");
        }
    }
}

#[test]
fn version_1_codes_follow_the_c_table_row_by_row() {
    // Every row of `ubx_sig` (src/rcv/ublox.c:178-229) as (gnssId, sigId, RINEX code).
    // A code that C drops with NFREQ=4, NEXOBS=3 has None. Written from the C lines,
    // not from `ids::signal`.
    let rows: [(u8, u8, &str); 36] = [
        (GPS, 0, "1C"),
        (GPS, 3, "2L"),
        (GPS, 4, "2S"),
        (GPS, 6, "5I"),
        (GPS, 7, "5Q"),
        (GLONASS, 0, "1C"),
        (GLONASS, 2, "2C"),
        (GALILEO, 0, "1C"),
        (GALILEO, 1, "1B"),
        (GALILEO, 3, "5I"),
        (GALILEO, 4, "5Q"),
        (GALILEO, 5, "7I"),
        (GALILEO, 6, "7Q"),
        (GALILEO, 8, "6B"),
        (GALILEO, 9, "6C"),
        (GALILEO, 10, "6A"),
        (QZSS, 0, "1C"),
        (QZSS, 1, "1Z"),
        (QZSS, 4, "2S"),
        (QZSS, 5, "2L"),
        (QZSS, 8, "5I"),
        (QZSS, 9, "5Q"),
        (BEIDOU, 0, "2I"),
        (BEIDOU, 1, "2I"),
        (BEIDOU, 2, "7I"),
        (BEIDOU, 3, "7I"),
        (BEIDOU, 4, "6I"),
        (BEIDOU, 5, "1P"), // dropped by sig_idx: index 4 is not below NFREQ
        (BEIDOU, 6, "1D"), // dropped likewise
        (BEIDOU, 7, "5P"),
        (BEIDOU, 8, "5D"),
        (BEIDOU, 10, "6I"),
        (NAVIC, 0, "5A"),
        (SBAS, 0, "1C"),
        (SBAS, 1, ""), // not in the table
        (GPS, 5, ""),  // not in the table
    ];
    for (gnss, sig_id, rinex) in rows {
        let mut m = meas(gnss, valid_sv(gnss));
        m.sig_id = sig_id;
        let got = one(1, m).map(|s| s.code.rinex());
        let dropped = gnss == BEIDOU && (sig_id == 5 || sig_id == 6);
        let expected = if rinex.is_empty() || dropped {
            None
        } else {
            Some(rinex)
        };
        assert_eq!(got, expected, "gnssId {gnss} sigId {sig_id}");
    }
}

#[test]
fn sig_idx_keeps_what_c_keeps_for_every_pair() {
    // Independent oracle for lines 284-300 with NFREQ=4, NEXOBS=3: the slot of a
    // code is the frequency index of the first character of its RINEX code
    // (src/rtkcmn.c:611-706), and the special cases keep their codes. A pair is
    // kept when `ubx_sig` has a code for it and the slot is below 4 or special.
    fn index(gnss: u8, first: char) -> Option<usize> {
        match (gnss, first) {
            (GPS | QZSS, '1') | (GLONASS | SBAS, '1') | (GALILEO, '1') => Some(0),
            (GPS | QZSS, '2') | (GLONASS, '2') => Some(1),
            (GPS | QZSS, '5') | (GALILEO, '5') => Some(2),
            (GALILEO, '7') => Some(1),
            (GALILEO, '6') | (QZSS, '6') => Some(3),
            (BEIDOU, '2') => Some(0),
            (BEIDOU, '7') => Some(1),
            (BEIDOU, '5') => Some(2),
            (BEIDOU, '6') => Some(3),
            (BEIDOU, '1') => Some(4),
            (NAVIC, '5') => Some(0),
            (SBAS, '5') => Some(1),
            _ => None,
        }
    }
    for gnss in 0..=255u8 {
        for sig_id in 0..=20u8 {
            let mut m = meas(gnss, valid_sv(gnss));
            m.sig_id = sig_id;
            let got = one(1, m);
            let listed = ids::signal(gnss, sig_id);
            let expected = listed.filter(|code| {
                let first = code.rinex().chars().next().unwrap();
                let special = matches!(
                    (gnss, code.rinex()),
                    (GPS | QZSS, "2S") | (GALILEO, "1B") | (GALILEO, "7I") | (QZSS, "1Z")
                );
                special || index(gnss, first).is_some_and(|i| i < 4)
            });
            assert_eq!(got.map(|s| s.code), expected, "{gnss}/{sig_id}");
        }
    }
}

#[test]
fn two_measurements_of_one_satellite_and_code_keep_the_last() {
    // Lines 518-541: the second record writes the same slot again.
    let mut a = meas(GPS, 3);
    a.pr_m = 2.0e7;
    let mut b = meas(GPS, 3);
    b.pr_m = 2.5e7;
    let epoch = RawxDecoder::new().decode(&rawx(1, vec![a, b])).unwrap();
    assert_eq!(epoch.satellites.len(), 1);
    assert_eq!(epoch.satellites[0].signals.len(), 1);
    assert_eq!(epoch.satellites[0].signals[0].pseudorange, Some(2.5e7));
}

#[test]
fn satellites_and_signals_keep_the_message_order() {
    // Lines 518-533: a new satellite is appended at the first measurement.
    let mut g2_l5 = meas(GPS, 2);
    g2_l5.sig_id = 6;
    let measurements = vec![
        meas(GALILEO, 4),
        meas(GPS, 2),
        meas(GPS, 1),
        g2_l5,
        meas(GALILEO, 4),
    ];
    let epoch = RawxDecoder::new().decode(&rawx(1, measurements)).unwrap();
    let ids: Vec<String> = epoch
        .satellites
        .iter()
        .map(|s| s.satellite.to_string())
        .collect();
    assert_eq!(ids, ["E04", "G02", "G01"]);
    let g2: Vec<Code> = epoch.satellites[1].signals.iter().map(|s| s.code).collect();
    assert_eq!(g2, [Code::L1C, Code::L5I]);
    assert_eq!(epoch.satellites[0].signals.len(), 1);
}

#[test]
fn doppler_and_snr_of_zero_are_not_there() {
    // Lines 538-539 write 0.0 for them; this decoder maps 0.0 to None.
    let mut m = meas(GPS, 1);
    m.do_hz = 0.0;
    m.cno_dbhz = 0;
    let s = one(1, m).unwrap();
    assert_eq!((s.doppler, s.snr), (None, None));
    // The sign of the Doppler is kept, a value of 1 dB-Hz is a value.
    let mut m = meas(GPS, 1);
    m.do_hz = 0.5;
    m.cno_dbhz = 1;
    let s = one(1, m).unwrap();
    assert_eq!((s.doppler, s.snr), (Some(0.5), Some(1.0)));
}

#[test]
fn a_message_with_no_usable_measurement_gives_an_empty_epoch() {
    // Line 545: obs.n=0 and the return value is 1.
    let epoch = RawxDecoder::new()
        .decode(&rawx(1, vec![meas(4, 1)]))
        .unwrap();
    assert!(epoch.satellites.is_empty());
    let epoch = RawxDecoder::new().decode(&rawx(1, vec![])).unwrap();
    assert!(epoch.satellites.is_empty());
}

#[test]
fn message_has_its_class_and_id() {
    assert_eq!((Rawx::CLASS, Rawx::ID), (0x02, 0x15));
}

#[test]
fn sig_idx_gives_the_slot_of_c_for_each_listed_case() {
    // `sig_idx` with NFREQ=4 and NEXOBS=3: the extra slots are 4 and 5
    // (src/rcv/ublox.c:289-297); every other code has its frequency index of
    // src/rtkcmn.c:611-706 when it is below 4 (src/rcv/ublox.c:299). The expected
    // slot is written as a literal from these C lines, not from `frequency_index`.
    let cases: [(System, Code, Option<usize>); 24] = [
        (System::Gps, Code::L1C, Some(0)),     // src/rtkcmn.c:616
        (System::Gps, Code::L2L, Some(1)),     // src/rtkcmn.c:617
        (System::Gps, Code::L2S, Some(4)),     // src/rcv/ublox.c:289
        (System::Gps, Code::L5Q, Some(2)),     // src/rtkcmn.c:618
        (System::Gps, Code::L7Q, None),        // no GPS band 7, src/rtkcmn.c:620
        (System::Glonass, Code::L2C, Some(1)), // src/rtkcmn.c:632-635
        (System::Galileo, Code::L1B, Some(4)), // src/rcv/ublox.c:292
        (System::Galileo, Code::L7I, Some(5)), // src/rcv/ublox.c:293
        (System::Galileo, Code::L7Q, Some(1)), // src/rtkcmn.c:649
        (System::Galileo, Code::L6A, Some(3)), // src/rtkcmn.c:651
        (System::Qzss, Code::L1C, Some(0)),    // src/rtkcmn.c:662
        (System::Qzss, Code::L2S, Some(4)),    // src/rcv/ublox.c:296
        (System::Qzss, Code::L1Z, Some(5)),    // src/rcv/ublox.c:297
        (System::Qzss, Code::L5I, Some(2)),    // src/rtkcmn.c:664
        (System::BeiDou, Code::L2I, Some(0)),  // src/rtkcmn.c:686
        (System::BeiDou, Code::L7I, Some(1)),  // src/rtkcmn.c:687
        (System::BeiDou, Code::L5P, Some(2)),  // src/rtkcmn.c:688
        (System::BeiDou, Code::L5D, Some(2)),  // src/rtkcmn.c:688
        (System::BeiDou, Code::L6I, Some(3)),  // src/rtkcmn.c:689
        (System::BeiDou, Code::L1P, None),     // index 4: src/rtkcmn.c:690, src/rcv/ublox.c:299
        (System::BeiDou, Code::L1D, None),     // index 4: src/rtkcmn.c:690, src/rcv/ublox.c:299
        (System::Navic, Code::L5A, Some(0)),   // src/rtkcmn.c:701
        (System::Navic, Code::L1C, Some(2)),   // src/rtkcmn.c:703
        (System::Sbas, Code::L1C, Some(0)),    // src/rtkcmn.c:675
    ];
    for (system, code, expected) in cases {
        assert_eq!(
            sig_idx(system, code),
            expected,
            "{system:?} {}",
            code.rinex()
        );
    }
}

// ---- The choice of the code (C: `-MULTICODE`, src/rcv/ublox.c:433, 475-483) ----

/// The signal of one measurement that a decoder with the choice gives.
fn one_with(choice: CodeChoice, version: u8, m: RawxMeasurement) -> Option<SignalObs> {
    let mut decoder = RawxDecoder::with_code_choice(choice);
    let epoch = decoder.decode(&rawx(version, vec![m])).unwrap();
    epoch
        .satellites
        .into_iter()
        .next()?
        .signals
        .into_iter()
        .next()
}

#[test]
fn the_choice_follows_the_text_of_the_receiver_options() {
    // `strstr(raw->opt,"-MULTICODE")` (line 433): the text anywhere, in this case.
    assert_eq!(CodeChoice::from_options(""), CodeChoice::Combined);
    assert_eq!(CodeChoice::from_options("-TADJ=1"), CodeChoice::Combined);
    assert_eq!(
        CodeChoice::from_options("-MULTICODE"),
        CodeChoice::Multicode
    );
    assert_eq!(
        CodeChoice::from_options("-TADJ=1 -MULTICODE -RCVSTDS"),
        CodeChoice::Multicode
    );
    assert_eq!(CodeChoice::from_options("-multicode"), CodeChoice::Combined);
    assert_eq!(CodeChoice::default(), CodeChoice::Multicode);
}

#[test]
fn combined_choice_gives_the_combined_code_of_a_version_1_signal() {
    // Rows of `ubx_sig_combined` (src/rcv/ublox.c:231-282) as (gnssId, sigId, combined
    // code, code of `ubx_sig` at the same row: src/rcv/ublox.c:178-229).
    let rows = [
        (GPS, 0, "1C", "1C"),
        (GPS, 3, "2X", "2L"),
        (GPS, 4, "2X", "2S"),
        (GPS, 6, "5X", "5I"),
        (GPS, 7, "5X", "5Q"),
        (GLONASS, 2, "2C", "2C"),
        (GALILEO, 1, "1X", "1B"),
        (GALILEO, 3, "5X", "5I"),
        (GALILEO, 5, "7X", "7I"),
        (GALILEO, 8, "6X", "6B"),
        (QZSS, 1, "1C", "1Z"),
        (QZSS, 4, "2X", "2S"),
        (BEIDOU, 0, "2I", "2I"),
        (BEIDOU, 2, "7I", "7I"),
        (BEIDOU, 4, "6I", "6I"),
        (NAVIC, 0, "5A", "5A"),
        (SBAS, 0, "1C", "1C"),
    ];
    for (gnss, sig_id, combined, multicode) in rows {
        let mut m = meas(gnss, valid_sv(gnss));
        m.sig_id = sig_id;
        let found =
            |choice| one_with(choice, 1, m.clone()).map(|signal| signal.code.rinex().to_string());
        assert_eq!(
            found(CodeChoice::Combined).as_deref(),
            Some(combined),
            "{gnss} sig {sig_id} combined"
        );
        assert_eq!(
            found(CodeChoice::Multicode).as_deref(),
            Some(multicode),
            "{gnss} sig {sig_id} multicode"
        );
    }
}

#[test]
fn combined_choice_runs_sig_idx_on_the_combined_code() {
    // `sig_idx` gets chosen code (line 485); state uses satellite and actual slot
    // (lines 503-516). GPS 2L and 2S have one combined code and slot, so their
    // later measurement replaces the earlier one.
    let mut l2l = meas(GPS, 1);
    l2l.sig_id = 3;
    let mut l2s = meas(GPS, 1);
    l2s.sig_id = 4;
    l2s.pr_m = 22_000_000.5;
    let mut combined = RawxDecoder::with_code_choice(CodeChoice::Combined);
    let epoch = combined
        .decode(&rawx(1, vec![l2l.clone(), l2s.clone()]))
        .unwrap();
    let codes: Vec<Code> = epoch.satellites[0].signals.iter().map(|s| s.code).collect();
    assert_eq!(codes, [Code::L2X]);
    // The later measurement of the same code replaces the earlier one (line 534-541).
    assert_eq!(
        epoch.satellites[0].signals[0].pseudorange,
        Some(22_000_000.5)
    );
    let mut multicode = RawxDecoder::with_code_choice(CodeChoice::Multicode);
    let epoch = multicode.decode(&rawx(1, vec![l2l, l2s])).unwrap();
    let codes: Vec<Code> = epoch.satellites[0].signals.iter().map(|s| s.code).collect();
    assert_eq!(codes, [Code::L2L, Code::L2S]);
}

#[test]
fn version_0_has_one_fixed_code_with_both_choices() {
    // Line 482 sits outside the `if (multicode)`: the fixed code is not combined.
    // Galileo `1X` has no `ubx_sig_combined` row, so a combined map would drop it.
    for choice in [CodeChoice::Multicode, CodeChoice::Combined] {
        for (gnss, sv, code) in [
            (GPS, 1u8, Code::L1C),
            (GALILEO, 1, Code::L1X),
            (BEIDOU, 7, Code::L2I),
        ] {
            let mut m = meas(gnss, sv);
            m.sig_id = 3;
            assert_eq!(one_with(choice, 0, m).unwrap().code, code, "{gnss}");
        }
    }
}

#[test]
fn the_slot_rule_keeps_the_last_signal_of_each_slot_in_slot_order() {
    // Expected values by hand from `sig_idx` and `ubx_sig` (`src/rcv/ublox.c:181-185`,
    // `192-193`, `284-300`), the phase rule (`src/rcv/ublox.c:456-457`) and the one
    // record of each satellite (`src/rcv/ublox.c:518-541`); C reads the slots in order
    // (`src/convrnx.c:788`).
    let with = |gnss, sv, sig_id| RawxMeasurement {
        sig_id,
        ..meas(gnss, sv)
    };
    let measurements = vec![
        with(GPS, 5, 3),
        with(GPS, 5, 0),
        with(GPS, 5, 6),
        RawxMeasurement {
            cp_valid: false,
            ..with(GPS, 5, 7)
        },
        with(GALILEO, 11, 1),
        with(GALILEO, 11, 0),
        with(GPS, 7, 6),
        with(GPS, 7, 7),
        RawxMeasurement {
            pr_m: 22_000_000.5,
            ..with(GPS, 7, 6)
        },
    ];
    let mut decoder = RawxDecoder::with_slot_rule(CodeChoice::Multicode);
    let epoch = decoder.decode(&rawx(1, measurements)).unwrap();
    let found: Vec<(Satellite, Vec<Code>)> = epoch
        .satellites
        .iter()
        .map(|s| (s.satellite, s.signals.iter().map(|g| g.code).collect()))
        .collect();
    assert_eq!(
        found,
        [
            (sat(System::Gps, 5), vec![Code::L1C, Code::L2L, Code::L5Q]),
            (sat(System::Galileo, 11), vec![Code::L1C, Code::L1B]),
            (sat(System::Gps, 7), vec![Code::L5I]),
        ]
    );
    let l5q = &epoch.satellites[0].signals[2];
    assert_eq!(l5q.phase, None);
    assert_eq!(l5q.pseudorange, Some(21_000_000.5));
    assert_eq!(
        epoch.satellites[2].signals[0].pseudorange,
        Some(22_000_000.5)
    );
}

#[test]
fn the_slot_rule_keeps_one_lock_state_for_each_slot() {
    // GPS L5 I (sigId 6) and L5 Q (sigId 7) share slot 2 (`src/rcv/ublox.c:299`). C
    // reads and writes one `lockt` for the slot (`503-516`); the kept signal is the
    // later one (`534-541`). Epoch 1: 1000 ms, then 500 ms: 500 < 1000 is a slip.
    // Epoch 2: 2000 ms, then 1500 ms: 1500 < 2000 is a slip again.
    let at = |sig_id, locktime_ms| RawxMeasurement {
        sig_id,
        locktime_ms,
        ..meas(GPS, 7)
    };
    let epochs = [
        vec![at(6, 1000), at(7, 500)],
        vec![at(6, 2000), at(7, 1500)],
    ];
    let mut slot = RawxDecoder::with_slot_rule(CodeChoice::Multicode);
    let mut separate = RawxDecoder::new();
    for measurements in epochs {
        let kept = slot.decode(&rawx(1, measurements.clone())).unwrap();
        let signal = &kept.satellites[0].signals[0];
        assert_eq!((signal.code, signal.lli), (Code::L5Q, LLI_SLIP));
        // Default mode retains both raw codes, with the same shared-slot state.
        let both = separate.decode(&rawx(1, measurements)).unwrap();
        let signal = &both.satellites[0].signals[1];
        assert_eq!((signal.code, signal.lli), (Code::L5Q, LLI_SLIP));
        assert_eq!(both.satellites[0].signals.len(), 2);
        assert_eq!(both.satellites[0].signals[0].source_slot, None);
        assert_eq!(signal.source_slot, Some(2));
    }
}

/// K5: a pseudorange, phase or Doppler that is not finite is not there; the other
/// values stay (C `L=0.0` and `P=0.0` path, lines 456-457).
#[test]
fn values_that_are_not_finite_are_not_there() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut m = meas(GPS, 1);
        m.pr_m = bad;
        let s = one(1, m).unwrap();
        assert_eq!(s.pseudorange, None);
        assert_eq!(s.phase, Some(110_000_000.25));
        assert_eq!(s.doppler, Some(-1500.5));
        assert_eq!(s.snr, Some(42.0));
        let mut m = meas(GPS, 1);
        m.cp_cycles = bad;
        let s = one(1, m).unwrap();
        assert_eq!(s.phase, None);
        assert_eq!(s.pseudorange, Some(21_000_000.5));
        let mut m = meas(GPS, 1);
        m.do_hz = bad;
        assert_eq!(one(1, m).unwrap().doppler, None);
    }
}

/// K5: a phase that is not finite follows the rules of a missing phase: no
/// `LLI_HALFC` (line 509), and the pending slip waits for the next valid phase
/// (503-506, 516, 542).
#[test]
fn a_phase_that_is_not_finite_follows_the_rules_of_a_missing_phase() {
    let mut m = meas(GPS, 1);
    m.half_cycle_valid = false;
    assert_eq!(one(1, m.clone()).unwrap().lli, LLI_HALFC);
    m.cp_cycles = f64::NAN;
    assert_eq!(one(1, m).unwrap().lli, 0);
    let mut d = RawxDecoder::new();
    assert_eq!(next(&mut d, meas(GPS, 1)).lli, 0);
    let mut m = meas(GPS, 1);
    m.locktime_ms = 0;
    m.cp_cycles = f64::NAN;
    let s = next(&mut d, m);
    assert_eq!((s.phase, s.lli), (None, 0));
    let mut m = meas(GPS, 1);
    m.locktime_ms = 6000;
    let s = next(&mut d, m);
    assert_eq!((s.phase.is_some(), s.lli), (true, LLI_SLIP));
}

// Source-derived: mapping precedes sig_idx, then each accepted write claims its slot
// (ublox.c:475-488,534-541). Both raw modes share these slot and lock rules.
#[test]
fn source_slots_follow_special_combined_and_version_zero_mapping() {
    for (gnss, sig, slot, combined_slot) in [
        (GPS, 4, 4, 1),
        (GALILEO, 1, 4, 0),
        (GALILEO, 5, 5, 1),
        (QZSS, 4, 4, 1),
        (QZSS, 1, 5, 0),
    ] {
        let m = RawxMeasurement {
            sig_id: sig,
            ..meas(gnss, 2)
        };
        assert_eq!(
            one_with(CodeChoice::Multicode, 1, m.clone())
                .unwrap()
                .source_slot,
            Some(slot)
        );
        assert_eq!(
            one_with(CodeChoice::Combined, 1, m.clone())
                .unwrap()
                .source_slot,
            Some(combined_slot)
        );
        assert_eq!(
            one_with(CodeChoice::Multicode, 0, m).unwrap().source_slot,
            Some(0)
        );
    }
}

#[test]
fn source_slot_follows_a_b_a_arrival_order() {
    let a = RawxMeasurement {
        sig_id: 6,
        ..meas(GPS, 5)
    };
    let b = RawxMeasurement {
        sig_id: 7,
        pr_m: 22.0e6,
        ..a.clone()
    };
    let last = RawxMeasurement {
        pr_m: 23.0e6,
        ..a.clone()
    };
    for slot_rule in [false, true] {
        let mut decoder = RawxDecoder {
            slot_rule,
            ..RawxDecoder::new()
        };
        let epoch = decoder
            .decode(&rawx(1, vec![a.clone(), b.clone(), last.clone()]))
            .unwrap();
        let sat = &epoch.satellites[0];
        assert_eq!(sat.signals.len(), if slot_rule { 1 } else { 2 });
        assert_eq!(sat.source_signal(2).unwrap().code, Code::L5I);
        assert_eq!(
            sat.pseudorange(2, epoch.code_selection.as_ref()),
            Some((Code::L5I, 23.0e6))
        );
        if !slot_rule {
            assert_eq!(sat.signals[1].source_slot, None);
            assert_eq!(sat.signals[1].pseudorange, Some(22.0e6));
        }
    }
}

#[test]
fn shared_slot_carries_slip_until_first_valid_phase() {
    // lockflag is per slot and valid L consumes it (ublox.c:505-516,542).
    for slot_rule in [false, true] {
        let mut decoder = RawxDecoder {
            slot_rule,
            ..RawxDecoder::new()
        };
        let first = RawxMeasurement {
            sig_id: 6,
            locktime_ms: 0,
            cp_valid: false,
            ..meas(GPS, 5)
        };
        let second = RawxMeasurement {
            sig_id: 7,
            locktime_ms: 100,
            ..first.clone()
        };
        let blank = decoder
            .decode(&rawx(1, vec![first, second.clone()]))
            .unwrap();
        assert_eq!(blank.satellites[0].source_signal(2).unwrap().phase, None);
        let valid = RawxMeasurement {
            sig_id: 6,
            locktime_ms: 200,
            cp_valid: true,
            ..second
        };
        let epoch = decoder.decode(&rawx(1, vec![valid.clone()])).unwrap();
        assert_eq!(epoch.satellites[0].source_signal(2).unwrap().lli, LLI_SLIP);
        let next = RawxMeasurement {
            sig_id: 7,
            locktime_ms: 300,
            ..valid
        };
        let epoch = decoder.decode(&rawx(1, vec![next])).unwrap();
        assert_eq!(epoch.satellites[0].source_signal(2).unwrap().lli, 0);
    }
}
