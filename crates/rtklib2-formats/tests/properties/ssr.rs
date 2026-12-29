//! Any payload of a message of state space corrections: no panic, finite values and at
//! most 63 satellites (the count field has 6 bits).

use super::runner::check;
use proptest::prelude::*;
use rtklib2_core::corrections::{CorrectionPart, Corrections};
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Output, SsrMessage};

const MAX_SATELLITES: usize = 63;

/// All values of a part.
fn values(part: &CorrectionPart) -> Vec<f64> {
    match part {
        CorrectionPart::Orbit(c) => [c.offset, c.rate].concat(),
        CorrectionPart::Clock(c) => c.polynomial.to_vec(),
        CorrectionPart::HighRateClock(c) => vec![c.offset],
        CorrectionPart::Accuracy(c) => vec![c.variance()],
        CorrectionPart::CodeBiases(c) => c.values.iter().map(|value| value.1).collect(),
        CorrectionPart::PhaseBiases(c) => c
            .values
            .iter()
            .map(|value| value.1)
            .chain([c.yaw_angle, c.yaw_rate])
            .collect(),
        _ => vec![f64::NAN],
    }
}

fn law(message: &SsrMessage) -> Result<(), TestCaseError> {
    let mut store = Corrections::default();
    message.apply(&mut store);
    prop_assert!(store.satellites().len() <= MAX_SATELLITES);
    prop_assert!(message.parts.len() <= 2 * MAX_SATELLITES);
    for (_, part) in &message.parts {
        prop_assert!(values(part).iter().all(|value| value.is_finite()));
    }
    for layer in message.ionosphere.iter().flat_map(|c| &c.layers) {
        prop_assert!(layer.degree <= 16 && layer.order <= 16);
        let tables = [&layer.cosine, &layer.sine];
        let finite = tables
            .iter()
            .all(|t| t.iter().flatten().all(|v| v.is_finite()));
        prop_assert!(finite && layer.height.is_finite());
    }
    Ok(())
}

#[test]
fn any_payload_of_a_correction_message() {
    let number = prop_oneof![1057_u16..=1068, 1240_u16..=1270, Just(4076_u16)];
    let body = prop_oneof![
        prop::collection::vec(any::<u8>(), 0..64),
        prop::collection::vec(any::<u8>(), 900..1022),
    ];
    check(4000, 0x0073_7372, (number, body), |(number, body)| {
        let mut payload = vec![(number >> 4) as u8, (number << 4) as u8];
        payload.extend(body);
        // the low half of the second byte is the first field of the message
        payload[1] |= payload.get(2).map_or(0, |byte| byte & 0x0F);
        let frame = Rtcm3Frame::from_payload(&payload)
            .map_err(|e| TestCaseError::fail(format!("frame: {e}")))?;
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2442, 0.0).unwrap());
        if let Ok(Rtcm3Output::Corrections(message)) = decoder.decode_frame(&frame) {
            law(&message)?;
        }
        Ok(())
    });
}
