//! The messages of state space corrections against RTKLIB-EX.
//!
//! `testdata/reference/ssr_messages.txt` holds the values that RTKLIB-EX (commit 62d4677)
//! decoded from the made-up messages of `testdata/rtcm/ssr_kinds.rtcm3` and
//! `ssr_edges.rtcm3` (`testdata/reference/commands.txt`, section 74, which also says how
//! the values are made where RTKLIB-EX loses them). A line `head` starts a message; the
//! other lines are its corrections.

mod common;

use common::{read_bytes, read_reference_text, read_rtcm3_frames};
use rtklib2_core::corrections::{
    ClockCorrection, CodeBiases, CorrectionPart, Corrections, HighRateClock, IonosphereCorrection,
    IonosphereLayer, OrbitCorrection, PhaseBiases, RangeAccuracy, Validity,
};
use rtklib2_core::sat::Satellite;
use rtklib2_core::signal::Code;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::convert::scan::scan;
use rtklib2_formats::convert::write::{RinexOutputs, write_rinex};
use rtklib2_formats::raw::RawDecoder;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Output, SsrMessage};

/// Bound of a yaw angle and of its rate (rad, rad/s).
const YAW_BOUND: f64 = 1e-15;

/// One message of the reference.
struct Expected<'a> {
    line: &'a str,
    number: u16,
    subtype: Option<u8>,
    result: i32,
    time: Time,
    corrections: Corrections,
    /// Lines of corrections by their tag.
    lines: Vec<&'a str>,
}

fn number<T: std::str::FromStr>(word: &str) -> T {
    word.parse().unwrap_or_else(|_| panic!("number {word}"))
}

fn gps_time(week: &str, tow: &str) -> Time {
    Time::from_gps_week(number(week), number(tow)).unwrap()
}

fn biases(words: &[&str]) -> Vec<(Code, f64)> {
    words
        .iter()
        .map(|word| {
            let (code, value) = word.split_once('=').unwrap();
            (Code::from_rinex(code).unwrap(), number(value))
        })
        .collect()
}

/// The correction of a line of one satellite.
fn part(words: &[&str]) -> (Satellite, CorrectionPart) {
    let satellite: Satellite = number(words[1]);
    let validity = Validity::new(
        gps_time(words[2], words[3]),
        number(words[4]),
        number(words[5]),
    );
    let value = |i: usize| number::<f64>(words[i]);
    let part = match words[0] {
        "orbit" => {
            let mut orbit = OrbitCorrection::new(
                validity,
                number(words[6]),
                [value(9), value(10), value(11)],
                [value(12), value(13), value(14)],
            );
            orbit.ephemeris_crc = number(words[7]);
            orbit.regional_datum = words[8] == "1";
            CorrectionPart::Orbit(orbit)
        }
        "clock" => {
            let polynomial = [value(6), value(7), value(8)];
            CorrectionPart::Clock(ClockCorrection::new(validity, polynomial))
        }
        "hrclk" => CorrectionPart::HighRateClock(HighRateClock::new(validity, value(6))),
        "ura" => CorrectionPart::Accuracy(RangeAccuracy::new(validity, number(words[6]))),
        "cbias" => CorrectionPart::CodeBiases(CodeBiases::new(validity, biases(&words[6..]))),
        "pbias" => {
            let mut phase = PhaseBiases::new(validity, biases(&words[8..]));
            phase.yaw_angle = value(6).to_radians();
            phase.yaw_rate = value(7).to_radians();
            CorrectionPart::PhaseBiases(phase)
        }
        tag => panic!("tag {tag}"),
    };
    (satellite, part)
}

/// Fills the ionosphere correction of a message from its `vtec`, `layer`, `cos` and
/// `sin` lines.
fn vtec_line(words: &[&str], vtec: &mut Option<IonosphereCorrection>) {
    if words[0] == "vtec" {
        let validity = Validity::new(
            gps_time(words[1], words[2]),
            number(words[3]),
            number(words[4]),
        );
        *vtec = Some(IonosphereCorrection::new(
            validity,
            number(words[5]),
            Vec::new(),
        ));
        return;
    }
    let layers = &mut vtec.as_mut().unwrap().layers;
    if words[0] == "layer" {
        let height = number::<f64>(words[2]) * 1000.0;
        layers.push(IonosphereLayer::new(
            height,
            number(words[3]),
            number(words[4]),
        ));
        return;
    }
    let layer = &mut layers[number::<usize>(words[1])];
    let order: usize = number(words[2]);
    let table = if words[0] == "cos" {
        &mut layer.cosine
    } else {
        &mut layer.sine
    };
    for (word, row) in words[3..].iter().zip(&mut table[order..]) {
        row[order] = number(word);
    }
}

/// The messages of one file of the reference.
fn expected<'a>(text: &'a str, file: &str) -> Vec<Expected<'a>> {
    let mut messages: Vec<Expected<'a>> = Vec::new();
    let mut of_file = false;
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let words: Vec<&str> = line.split(' ').collect();
        if words[0] == "head" {
            of_file = words[1] == file;
            if of_file {
                assert_eq!(number::<usize>(words[2]), messages.len(), "{line}");
                messages.push(Expected {
                    line,
                    number: number(words[3]),
                    subtype: words[4].parse().ok(),
                    result: number(words[5]),
                    time: gps_time(words[6], words[7]),
                    corrections: Corrections::default(),
                    lines: Vec::new(),
                });
            }
        } else if of_file {
            let message = messages.last_mut().unwrap();
            message.lines.push(words[0]);
            if ["vtec", "layer", "cos", "sin"].contains(&words[0]) {
                vtec_line(&words, &mut message.corrections.ionosphere);
            } else {
                let (satellite, part) = part(&words);
                message.corrections.apply(satellite, part);
            }
        }
    }
    messages
}

/// Makes the values of the port comparable with those of RTKLIB-EX: a code bias has 32
/// bits there. The yaw values are compared with their bound and then replaced.
///
/// RTKLIB-EX cannot tell a bias of 0 from no bias, and the reference holds no line for
/// it. No stored message sends a bias of 0, so each bias of the port must be in the
/// reference: a bias of 0 more in the port fails the comparison.
fn comparable(message: &SsrMessage, expected: &Expected<'_>) -> Corrections {
    let mut store = Corrections::default();
    message.apply(&mut store);
    let mut result = store.clone();
    for (satellite, entry) in store.satellites() {
        let c = expected.corrections.satellite(*satellite);
        if let Some(mut code) = entry.code_biases.clone() {
            let c_values = c.and_then(|c| c.code_biases.as_ref());
            for (code, value) in &mut code.values {
                let c_value = c_values.and_then(|c| c.values.iter().find(|(c, _)| c == code));
                if let Some(&(_, c_value)) = c_value
                    && c_value as f32 == *value as f32
                {
                    *value = c_value;
                }
            }
            result.apply(*satellite, CorrectionPart::CodeBiases(code));
        }
        if let Some(mut phase) = entry.phase_biases.clone() {
            if let Some(c_phase) = c.and_then(|c| c.phase_biases.as_ref()) {
                assert!(
                    (phase.yaw_angle - c_phase.yaw_angle).abs() <= YAW_BOUND
                        && (phase.yaw_rate - c_phase.yaw_rate).abs() <= YAW_BOUND,
                    "{}: yaw",
                    expected.line
                );
                phase.yaw_angle = c_phase.yaw_angle;
                phase.yaw_rate = c_phase.yaw_rate;
            }
            result.apply(*satellite, CorrectionPart::PhaseBiases(phase));
        }
    }
    result
}

fn frames(name: &str) -> Vec<Rtcm3Frame> {
    read_rtcm3_frames(&read_bytes(&format!("rtcm/ssr_{name}.rtcm3")), 64).0
}

fn decoder() -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    let fields = CalendarFields::from_raw([2026.0, 10.0, 27.0, 0.0, 30.0, 0.0]);
    decoder.set_time(Time::from_calendar(fields).unwrap());
    decoder
}

/// Compares all messages of a file and gives the number of lines of each tag.
fn check(file: &str, count: usize) -> Vec<(&'static str, usize)> {
    let text = read_reference_text("ssr_messages.txt");
    let messages = expected(&text, file);
    let frames = frames(file);
    assert_eq!((frames.len(), messages.len()), (count, count));
    let mut decoder = decoder();
    let mut tags: Vec<(&str, usize)> = [
        "orbit", "clock", "hrclk", "ura", "cbias", "pbias", "vtec", "layer", "cos", "sin",
    ]
    .map(|tag| (tag, 0))
    .into();
    for (frame, c) in frames.iter().zip(&messages) {
        let line = c.line;
        assert_eq!(frame.number(), c.number, "{line}");
        let before = decoder.time();
        let output = decoder.decode_frame(frame);
        for tag in &mut tags {
            tag.1 += c.lines.iter().filter(|t| **t == tag.0).count();
        }
        let message = match output {
            Err(_) => {
                assert_eq!(c.result, -1, "{line}");
                assert_eq!(decoder.time(), before, "{line}");
                assert_eq!(decoder.time(), Some(c.time), "{line}");
                continue;
            }
            Ok(Rtcm3Output::NoData) => {
                assert!(c.result == 0 && c.lines.is_empty(), "{line}");
                assert_eq!(decoder.time(), before, "{line}");
                continue;
            }
            Ok(Rtcm3Output::Corrections(message)) => message,
            Ok(other) => panic!("{line}: {other:?}"),
        };
        assert_eq!(
            (message.number, message.igs_subtype),
            (c.number, c.subtype),
            "{line}"
        );
        assert_eq!(message.time, c.time, "{line}");
        assert_eq!(decoder.time(), Some(c.time), "{line}");
        // The result of a phase bias or VTEC message does not tell the sync flag.
        match c.result {
            0 => assert!(message.more_follows, "{line}"),
            10 if message.ionosphere.is_none() => assert!(!message.more_follows, "{line}"),
            10 => {}
            20 => assert!(c.lines.iter().all(|t| *t == "pbias"), "{line}"),
            other => panic!("{line}: result {other}"),
        }
        let got = comparable(&message, c);
        assert_eq!(got, c.corrections, "{line}");
    }
    tags
}

#[test]
fn messages_of_each_kind_and_system() {
    let tags = check("kinds", 84);
    // 6 satellites of each system in both forms; a combined message has two parts.
    let each = 6 * 6 * 2;
    let expected = [
        ("orbit", 2 * each),
        ("clock", 2 * each),
        ("hrclk", each),
        ("ura", each),
        ("cbias", each),
        ("pbias", each),
        ("vtec", 0),
        ("layer", 0),
        ("cos", 0),
        ("sin", 0),
    ];
    assert_eq!(tags, expected);
    let text = read_reference_text("ssr_messages.txt");
    let messages = messages_by_system(&text);
    assert_eq!(
        messages,
        [
            ('G', 14),
            ('R', 14),
            ('E', 14),
            ('J', 14),
            ('C', 14),
            ('S', 14)
        ]
    );
}

/// Messages of the kinds file by the system of their satellites.
fn messages_by_system(text: &str) -> [(char, usize); 6] {
    ['G', 'R', 'E', 'J', 'C', 'S'].map(|letter| {
        let count = expected(text, "kinds")
            .iter()
            .filter(|message| {
                let satellites = message.corrections.satellites();
                satellites.len() == 6 && satellites[0].0.system().letter() == letter
            })
            .count();
        (letter, count)
    })
}

#[test]
fn edge_cases() {
    let tags = check("edges", 201);
    let counted: Vec<usize> = tags.iter().map(|tag| tag.1).collect();
    assert_eq!(counted, EDGE_LINES);
}

/// Lines of each tag of the edge cases, in the order of the list of `check`.
const EDGE_LINES: [usize; 10] = [57, 83, 9, 9, 54, 54, 18, 23, 159, 136];

/// The stream of each file gives one event for each message that gives corrections.
#[test]
fn stream_gives_one_event_for_each_message() {
    let mut events = Vec::new();
    decoder().push_bytes(&read_bytes("rtcm/ssr_kinds.rtcm3"), &mut events);
    assert_eq!(events.len(), 84);
}

/// One input of a conversion.
struct Bytes(Vec<u8>);

impl ConvertInput for Bytes {
    fn name(&self) -> &str {
        "made-up"
    }

    fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>> {
        Ok(Box::new(self.0.as_slice()))
    }
}

/// A conversion of state space messages alone writes no record and reports no error.
#[test]
fn conversion_of_corrections_alone_writes_no_record() {
    let input = Bytes(read_bytes("rtcm/ssr_kinds.rtcm3"));
    let inputs: [&dyn ConvertInput; 1] = [&input];
    let mut options = ConvertOptions::default();
    options.rtcm_time = Some(gps_time("2442", "0"));
    let result = scan(&inputs, InputFormat::Rtcm3, &options).expect("scan");
    let mut observation = Vec::new();
    let mut outputs = RinexOutputs::new();
    outputs.observation = Some(&mut observation);
    let counts = write_rinex(&inputs, &result, &mut outputs).expect("write");
    assert_eq!((counts.observation, counts.sbas_log), (0, 0));
}
