//! The expected texts are made by hand from the C format strings of the status lines and
//! the `printf` rules of C11 (7.21.6.1).

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::rtk::RtkOptions;
use rtklib2_core::spp::SolutionStatus;

use super::*;

const STAMP: Stamp = Stamp {
    week: 2442,
    tow: 172_800.0,
    status: 5,
};

#[test]
fn a_time_at_the_end_of_a_week_is_that_of_the_next_week() {
    let printed = |tow| {
        let time = Time::from_gps_week(1316, tow).expect("a time");
        let mut text = String::new();
        position_line(&mut text, stamp_of(time, 5), [0.0; 3], [0.0; 3]);
        text.split(',')
            .skip(1)
            .take(2)
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(printed(604_799.999_6), "1317,0.000");
    assert_eq!(printed(604_799.999_4), "1316,604799.999");
}

#[test]
fn a_position_line_has_four_decimals() {
    let mut text = String::new();
    let float = [-3_978_242.34, 3_382_841.2, 0.000_05];
    position_line(&mut text, STAMP, float, [0.0; 3]);
    assert_eq!(
        text,
        "$POS,2442,172800.000,5,-3978242.3400,3382841.2000,0.0001,0.0000,0.0000,0.0000\n"
    );
}

#[test]
fn a_velocity_line_has_four_and_five_decimals() {
    let mut text = String::new();
    let motion = [
        [1.5, -0.00004, 2.0],
        [0.000_004, 0.25, -1.0],
        [0.0; 3],
        [3.0, 0.0, 0.0],
    ];
    velocity_line(&mut text, STAMP, motion);
    assert_eq!(
        text,
        "$VELACC,2442,172800.000,5,1.5000,-0.0000,2.0000,0.00000,0.25000,-1.00000,\
         0.0000,0.0000,0.0000,3.00000,0.00000,0.00000\n"
    );
}

#[test]
fn a_clock_line_prints_zero_for_a_system_without_an_offset() {
    let mut text = String::new();
    let offsets = clock_offsets(|system| match system {
        System::Glonass => Some(-2.25e-9),
        System::Qzss => Some(3.5e-9),
        _ => None,
    });
    clock_line(&mut text, STAMP, 1.5e-9, offsets);
    assert_eq!(
        text,
        "$CLK,2442,172800.000,5,1,1.500,-2.250,0.000,0.000,0.000,3.500\n"
    );
}

#[test]
fn the_atmosphere_lines_print_the_receiver_and_the_satellite() {
    let mut text = String::new();
    let satellite = "G01".parse().expect("a satellite");
    let look = [Some(0.1), Some(0.5)];
    delay_line(&mut text, STAMP, satellite, look, [Some(2.34567), None]);
    troposphere_line(&mut text, STAMP, 2, 0.123_456, 0.0);
    assert_eq!(
        text,
        "$ION,2442,172800.000,5,G01,5.7,28.6,2.3457,0.0000\n\
         $TROP,2442,172800.000,5,2,0.1235,0.0000\n"
    );
}

#[test]
fn the_receiver_bias_lines_are_those_of_the_two_biases() {
    let lines = |frequencies| {
        let mut text = String::new();
        let float = [Some(0.006_66), Some(-0.000_04)];
        receiver_bias_lines(&mut text, STAMP, frequencies, float, [Some(0.25), None]);
        text
    };
    let first = "$HWBIAS,2442,172800.000,5,1,0.0067,0.2500\n";
    let second = "$HWBIAS,2442,172800.000,5,2,-0.0000,0.0000\n";
    assert_eq!(lines(1), first);
    for frequencies in [2, 3, 4] {
        assert_eq!(lines(frequencies), format!("{first}{second}"));
    }
}

/// A row of satellite `name` with values that round to another digit when the rule is
/// other than that of C.
fn row(name: &str, frequency: usize) -> SatelliteRow {
    SatelliteRow {
        satellite: name.parse().expect("a satellite"),
        frequency,
        look: [Some(0.1), Some(0.5)],
        residuals: [Some(-0.123_44), Some(0.0021)],
        valid: true,
        snr: Some(44.5),
        ambiguity: 2,
        slip: 3,
        lock: -5,
        outage: 2,
        slips: 7,
        rejects: u32::MAX,
        bias: [Some(-12.346), Some(0.000_001_4)],
        channel_bias: Some(-0.123_456),
    }
}

fn line_of(row: &SatelliteRow) -> String {
    let mut text = String::new();
    satellite_line(&mut text, 2442, 172_800.0, row);
    text
}

#[test]
fn a_satellite_line_has_the_formats_of_c() {
    assert_eq!(
        line_of(&row("R14", 2)),
        "$SAT,2442,172800.000,R14,2,5.7,28.6,-0.1234,0.0021,1,44,2,3,-5,2,7,4294967295,\
         -12.35,0.000001,-0.12346\n"
    );
}

#[test]
fn a_satellite_line_without_values_prints_zeros() {
    let empty = SatelliteRow {
        look: [None; 2],
        residuals: [None; 2],
        valid: false,
        snr: None,
        ambiguity: 0,
        slip: 0,
        lock: 0,
        outage: 0,
        slips: 0,
        rejects: 0,
        bias: [None; 2],
        channel_bias: None,
        ..row("G05", 1)
    };
    assert_eq!(
        line_of(&empty),
        "$SAT,2442,172800.000,G05,1,0.0,0.0,0.0000,0.0000,0,0,0,0,0,0,0,0,0.00,0.000000,\
         0.00000\n"
    );
}

#[test]
fn satellite_ids_and_frequencies_are_printed() {
    let id = |name: &str, frequency| {
        let line = line_of(&row(name, frequency));
        line.split(',')
            .skip(3)
            .take(2)
            .collect::<Vec<_>>()
            .join(",")
    };
    assert_eq!(id("120", 1), "120,1");
    assert_eq!(id("J01", 2), "J01,2");
    assert_eq!(id("I05", 3), "I05,3");
    assert_eq!(id("E01", 4), "E01,4");
}

#[test]
fn an_epoch_above_32768_bytes_is_written_whole() {
    let mut text = String::new();
    for number in 0..100 {
        for frequency in 1..=4 {
            let name = format!("G{:02}", number % 32 + 1);
            satellite_line(&mut text, 2442, 172_800.0, &row(&name, frequency));
        }
    }
    assert_eq!(text.lines().count(), 400);
    assert!(text.len() > 32_768, "{}", text.len());
    assert!(text.ends_with("-0.12346\n"));
}

/// A sink that counts its `write_all` calls, keeps the text and fails the first call.
#[derive(Default)]
struct FailsOnce {
    calls: usize,
    text: Vec<u8>,
}

impl Write for FailsOnce {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }

    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.calls += 1;
        if self.calls == 1 {
            return Err(std::io::ErrorKind::StorageFull.into());
        }
        self.text.extend_from_slice(bytes);
        Ok(())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failed_write_is_an_error_and_the_next_epoch_is_whole() {
    let solution = Solution {
        time: Time::from_gps_week(2442, 0.0).expect("a time"),
        position: EcefPosition::from_raw([1.0, 2.0, 3.0]),
        covariance: [[0.0; 3]; 3],
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status: SolutionStatus::Float,
        satellites: 0,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: None,
    };
    let rtk = Rtk::new(RtkOptions::default()).expect("options");
    let mut writer = StatusWriter::new(FailsOnce::default(), StatusLevel::Residual);
    assert!(matches!(
        writer.write_rtk(&solution, &rtk),
        Err(Error::Io(_))
    ));
    writer.write_rtk(&solution, &rtk).expect("written");
    let sink = writer.into_inner();
    assert_eq!(sink.calls, 2);
    let text = String::from_utf8(sink.text).expect("text");
    assert!(text.starts_with("$POS,2442,0.000,2,"), "{text}");
    assert_eq!(text.matches("$POS").count(), 1);
}

#[test]
fn a_value_that_is_not_finite_is_printed() {
    let mut text = String::new();
    let float = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    position_line(&mut text, STAMP, float, [0.0; 3]);
    assert!(
        text.starts_with("$POS,2442,172800.000,5,NaN,inf,-inf,"),
        "{text}"
    );
}
