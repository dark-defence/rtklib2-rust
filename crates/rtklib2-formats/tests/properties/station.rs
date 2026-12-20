//! RTCM 10403.3 station messages: DF003 ID, DF025-027 ECEF (0.0001 m),
//! antenna height (0.0001 m), short ASCII and GLONASS biases (0.02 m).

use super::{runner::check, transmitted};
use proptest::prelude::*;
use rtklib2_core::coord::EcefPosition;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Output, StationInfo};

const POSITION_STEP: f64 = 0.0001;
const BIAS_STEP: f64 = 0.02;
const NUMBERS: [u16; 6] = [1005, 1006, 1007, 1008, 1033, 1230];

#[test]
fn station_messages_keep_projected_fields() {
    let strategy = (
        0_u16..=4095,
        prop::array::uniform3(-60_000_000_000_i64..60_000_000_000),
        0_u16..=65534,
        any::<u8>(),
        prop::collection::vec(b'A'..=b'Z', 0..13),
        prop::array::uniform4(-1000_i16..=1000),
        any::<bool>(),
    );
    check(
        16,
        0x7374_6174,
        strategy,
        |(id, units, height, setup, text, bias, align)| {
            for height_offset in [0.25, 0.75] {
                let mut input = StationInfo::default();
                // Strict interior of each signed floor bin, well above f64 roundoff.
                input.position =
                    EcefPosition::from_raw(units.map(|u| (u as f64 + 0.75) * POSITION_STEP));
                input.antenna_height = (f64::from(height) + height_offset) * POSITION_STEP;
                input.antenna_setup = setup;
                input.antenna_descriptor = String::from_utf8(text.clone()).unwrap();
                input.antenna_serial = format!("A{}", input.antenna_descriptor);
                input.receiver_type = format!("R{}", input.antenna_descriptor);
                input.receiver_version = format!("V{}", input.antenna_descriptor);
                input.receiver_serial = format!("S{}", input.antenna_descriptor);
                input.glonass_code_phase_align = align;
                input.glonass_code_phase_bias = bias.map(|u| f64::from(u) * BIAS_STEP);
                for number in NUMBERS {
                    let mut encoder = Rtcm3Encoder::new();
                    encoder.set_station_id(id).unwrap();
                    encoder.set_station(input.clone());
                    let frame = transmitted(encoder.encode(number, false).unwrap());
                    assert_eq!(frame.number(), number);
                    let mut decoder = Rtcm3Decoder::new();
                    let Rtcm3Output::Station(output) = decoder.decode_frame(&frame).unwrap() else {
                        panic!("station output for {number}");
                    };
                    assert_eq!(decoder.station_id(), id);
                    // Bias messages update active ID, without writing station name.
                    assert_eq!(output.station_id, (number != 1230).then_some(id));
                    match number {
                        1005 | 1006 => {
                            assert_eq!(
                                output.position.into_array(),
                                units.map(|u| u as f64 * POSITION_STEP)
                            );
                            assert_eq!(output.itrf, 0);
                            assert_eq!(
                                output.antenna_height,
                                if number == 1006 {
                                    f64::from(height + u16::from(height_offset > 0.5))
                                        * POSITION_STEP
                                } else {
                                    0.0
                                }
                            );
                        }
                        1007 | 1008 | 1033 => {
                            assert_eq!(output.antenna_descriptor, input.antenna_descriptor);
                            assert_eq!(output.antenna_setup, setup);
                            if number != 1007 {
                                assert_eq!(output.antenna_serial, input.antenna_serial);
                            }
                            if number == 1033 {
                                assert_eq!(output.receiver_type, input.receiver_type);
                                assert_eq!(output.receiver_version, input.receiver_version);
                                assert_eq!(output.receiver_serial, input.receiver_serial);
                            }
                        }
                        1230 => {
                            assert_eq!(output.glonass_code_phase_align, align);
                            assert_eq!(
                                output.glonass_code_phase_bias,
                                bias.map(|u| f64::from(u) * BIAS_STEP)
                            );
                        }
                        _ => unreachable!(),
                    }
                }
            }
            Ok(())
        },
    );
}
