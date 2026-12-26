use rtklib2_core::time::CalendarFields;

use rtklib2_core::coord::{EcefPosition, Geodetic};
use rtklib2_formats::timetag::ENCODED_HEADER_LEN;

use super::*;

// Some tests check a rule of rtklib2: the queues and the count `dropped` follow the
// rule of rtklib2 (KD-SV3 of the module documentation of `crate::server`), as do
// those of the stop with a write-out time and of the serial stop reads (KD-SV4)
// and of the separate control counts of a command batch and of a GGA request
// (KD-NR1).

fn status(message: Option<&str>) -> StreamStatus {
    StreamStatus {
        state: StreamState::Connected,
        bytes_read: 0,
        bytes_written: 0,
        rate_bps: 0,
        dropped: 0,
        command_bytes_written: 0,
        command_bytes_dropped: 0,
        command_error: None,
        conversion: None,
        message: message.map(str::to_owned),
    }
}

fn server_status(messages: &[Option<&str>]) -> ServerStatus {
    ServerStatus {
        streams: messages.iter().map(|m| status(*m)).collect(),
        logs: vec![None; messages.len()],
    }
}

fn conversion_settings(messages: &str) -> Rtcm3ConvertConfig {
    Rtcm3ConvertConfig::new(
        rtklib2_formats::convert::options::InputFormat::Ubx,
        messages,
        None,
        "",
        rtklib2_formats::rtcm3::StationInfo::default(),
    )
    .unwrap()
}

fn conversion_route(input: &mut Worker, queue: &Queue, messages: &str) {
    input.clock = nmea_clock(0);
    input.conversions = vec![Some(Rtcm3Converter::new(conversion_settings(messages), 0))];
    lock(&queue.status).conversion = Some(ConversionStatus::default());
}

fn conversion_data(receiver: &Receiver<Work>) -> Vec<Vec<u8>> {
    receiver
        .try_iter()
        .map(|item| match item {
            Work::Data(bytes) => bytes.to_vec(),
            Work::Commands(..) => panic!("data only"),
        })
        .collect()
}

const CONVERSION_INPUT: &[u8] = include_bytes!("../../../../testdata/raw/ubx_20080526.ubx");
// Output of the RTKLIB-EX program `str2str` for the same input (stored file).
const CONVERSION_EXPECTED: &[u8] =
    include_bytes!("../../../../testdata/reference/str2str_convert_ubx.rtcm3");

#[test]
fn conversion_outputs_keep_raw_logs() {
    let (converted, received, mut input) = command_queue(512);
    let (raw, raw_received, _) = command_queue(512);
    let (log, logged, _) = command_queue(512);
    conversion_route(&mut input, &converted, "1004,1019");
    input.conversions.push(None);
    let outputs = [converted, raw];
    let log = Some(log);
    // Both whole-frame and split-frame source boundaries use same route owner.
    for block in CONVERSION_INPUT.chunks(32768) {
        let split = block.len().min(7);
        input.forward(&outputs, &log, &block[..split], true);
        input.forward(&outputs, &log, &block[split..], true);
    }
    assert_eq!(conversion_data(&received).concat(), CONVERSION_EXPECTED);
    assert_eq!(conversion_data(&raw_received).concat(), CONVERSION_INPUT);
    assert_eq!(conversion_data(&logged).concat(), CONVERSION_INPUT);
    let status = lock(&outputs[0].status);
    let stats = &status.conversion.as_ref().unwrap().stats;
    assert_eq!(stats.generated_bytes, CONVERSION_EXPECTED.len() as u64);
    assert_eq!(stats.input_bytes, CONVERSION_INPUT.len() as u64);
    assert_eq!(status.dropped, 0);
    assert!(lock(&outputs[1].status).conversion.is_none());
}

#[test]
fn conversion_queue_drops_preserve_decoder_and_history() {
    let (queue, receiver, mut input) = command_queue(1);
    conversion_route(&mut input, &queue, "1004,1019");
    let mut complete = Vec::new();
    let mut reader = rtklib2_formats::rtcm3::Rtcm3Reader::new();
    reader.push(CONVERSION_EXPECTED);
    let mut expected = Vec::new();
    while let Some(frame) = reader.next_frame() {
        expected.push(frame.to_bytes());
    }
    let mut previous_drop = false;
    let mut after_drop = 0;
    for block in CONVERSION_INPUT.chunks(97) {
        let before = lock(&queue.status)
            .conversion
            .as_ref()
            .unwrap()
            .stats
            .generated_frames as usize;
        input.forward(std::slice::from_ref(&queue), &None, block, true);
        let kept = conversion_data(&receiver);
        if !kept.is_empty() {
            assert_eq!(
                kept[0], expected[before],
                "exact stored C history after queue refusal"
            );
            if previous_drop {
                after_drop += 1;
            }
        }
        previous_drop |= lock(&queue.status).dropped > 0;
        complete.extend(kept);
    }
    assert!(
        after_drop > 0,
        "later exact C frames survive after pressure"
    );
    let status = lock(&queue.status);
    let stats = status.conversion.as_ref().unwrap().stats;
    // Full C sequence is generated even when same-block frames lose queue room.
    assert_eq!(stats.generated_bytes, CONVERSION_EXPECTED.len() as u64);
    assert_eq!(stats.generated_frames, 314);
    assert!(status.dropped > 0);
    let written: usize = complete.iter().map(Vec::len).sum();
    assert_eq!(written as u64 + status.dropped, stats.generated_bytes);
    drop(status);
    drop(receiver);
    input.forward(std::slice::from_ref(&queue), &None, CONVERSION_INPUT, true);
    let status = lock(&queue.status);
    assert_eq!(
        status.conversion.as_ref().unwrap().stats.input_bytes,
        (2 * CONVERSION_INPUT.len()) as u64
    );
    assert_eq!(
        status.conversion.as_ref().unwrap().stats.generated_bytes,
        written as u64 + status.dropped
    );
}

// The part that a stream does not take is added to `dropped` (the doc of
// `StreamStatus::dropped`); RTKLIB-EX has no such count.
#[test]
fn conversion_worker_short_zero_error_and_panic_accounting() {
    for outcome in 0..4 {
        let (queue, receiver, mut input) = command_queue(512);
        conversion_route(&mut input, &queue, "1004,1019");
        input.forward(std::slice::from_ref(&queue), &None, CONVERSION_INPUT, true);
        let (mut stream, probe) = test_stream();
        match outcome {
            0 => stream.take = Take::Half,
            1 => stream.take = Take::Nothing,
            2 => stream.fail_write = true,
            _ => stream.panic_from = Some(1),
        }
        let mut worker = Worker::new(boxed(stream), WINDOW, input.stop.clone(), false);
        worker.status = queue.status.clone();
        drop(queue);
        if outcome == 3 {
            run_sink(worker, receiver, DEFAULT_CYCLE, None);
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
        } else {
            write_out(&mut worker, &receiver);
            let status = lock(&worker.status);
            assert_eq!(
                status.bytes_written + status.dropped,
                CONVERSION_EXPECTED.len() as u64
            );
            assert_eq!(status.bytes_written, probe.written_len() as u64);
            assert_eq!(
                probe.write_calls.load(Ordering::SeqCst),
                if outcome == 2 { 1 } else { 314 }
            );
        }
    }
}

#[test]
fn conversion_failure_keeps_prefix_suffix_and_other_outputs() {
    let (queue, receiver, mut input) = command_queue(512);
    let (raw, raw_receiver, _) = command_queue(512);
    conversion_route(&mut input, &queue, "1004,1019");
    input.conversions.push(None);
    // Defined RXM-RAW interface fields: valid record with legacy ambiguity
    // outside signed encoder range. Damaged input would be nonfatal instead.
    let bad = conversion_test_data::legacy_ambiguity_overflow_ubx();
    let mut block = CONVERSION_INPUT.to_vec();
    block.extend(&bad);
    block.extend([0; 17]);
    let outputs = [queue, raw];
    input.forward(&outputs, &None, &block, true);
    input.forward(&outputs, &None, &[0; 19], true);
    assert_eq!(conversion_data(&receiver).concat(), CONVERSION_EXPECTED);
    let mut expected_raw = block;
    expected_raw.extend([0; 19]);
    assert_eq!(conversion_data(&raw_receiver).concat(), expected_raw);
    let status = lock(&outputs[0].status);
    let conversion = status.conversion.as_ref().unwrap();
    assert_eq!(
        conversion.stats.input_bytes,
        (CONVERSION_INPUT.len() + bad.len()) as u64
    );
    assert_eq!(conversion.discarded_input_bytes, 36);
    assert_eq!(conversion.stats.encoding_failures, 1);
    assert_eq!(
        conversion.stats.generated_bytes,
        CONVERSION_EXPECTED.len() as u64
    );
    assert!(
        conversion
            .error
            .as_ref()
            .unwrap()
            .contains("output 1 conversion failed")
    );
    assert!(conversion.error.as_ref().unwrap().contains("1004"));
    drop(status);
    let (stream, _) = test_stream();
    let mut worker = Worker::new(boxed(stream), WINDOW, input.stop.clone(), false);
    worker.status = outputs[0].status.clone();
    worker.publish();
    assert_eq!(lock(&worker.status).state, StreamState::Error);
    assert!(
        lock(&worker.status)
            .conversion
            .as_ref()
            .unwrap()
            .error
            .is_some()
    );
}

#[test]
fn conversion_idle_input_does_not_emit_cycles() {
    let (stream, probe) = test_stream();
    let (output, out_probe) = test_stream();
    let clock = nmea_clock(100);
    let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    settings.options.clock = clock.clone();
    settings.conversions = vec![Some(conversion_settings("1005(1)"))];
    let server = start_plain(settings, stream, vec![output]);
    clock.advance(5000);
    let polls = probe.empty_reads.load(Ordering::SeqCst);
    wait_until("idle polls", || {
        probe.empty_reads.load(Ordering::SeqCst) > polls + 2
    });
    assert!(out_probe.written().is_empty());
    probe.give(&[0]);
    wait_until("positive padding triggers cycle", || {
        out_probe.written_len() == 25
    });
    clock.advance(5000);
    let polls = probe.empty_reads.load(Ordering::SeqCst);
    wait_until("EOF remains silent", || {
        probe.empty_reads.load(Ordering::SeqCst) > polls + 2
    });
    let status = server.stop();
    assert_eq!(out_probe.written_len(), 25);
    assert_eq!(
        status.streams[1]
            .conversion
            .as_ref()
            .unwrap()
            .stats
            .generated_frames,
        1
    );
}

#[test]
fn conversion_initial_tick_precedes_startup_and_restart_is_fresh() {
    for _ in 0..2 {
        let (mut input, probe) = test_stream();
        let (output, out_probe) = test_stream();
        let clock = nmea_clock(500);
        let advancing = clock.clone();
        input.write_hook = Some(Box::new(move |_| advancing.advance(5000)));
        probe.give(&[0]);
        let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        settings.options.clock = clock;
        settings.commands = vec![
            Some(CommandFile {
                start: vec![Command::Hex(vec![7])],
                ..Default::default()
            }),
            None,
        ];
        settings.conversions = vec![Some(conversion_settings("1005(1)"))];
        let server = start_plain(settings, input, vec![output]);
        wait_until("startup tick already due", || out_probe.written_len() == 25);
        let status = server.stop();
        assert_eq!(
            status.streams[1]
                .conversion
                .as_ref()
                .unwrap()
                .stats
                .generated_frames,
            1
        );
        assert_eq!(status.streams[0].command_bytes_written, 1);
    }
}

#[test]
fn conversion_command_stop_reads_keep_original_deadline() {
    let (mut input, _, clock) =
        stop_read_input([vec![0], vec![0], vec![0]], [Duration::from_millis(6); 3]);
    let (queue, receiver, _) = command_queue(8);
    conversion_route(&mut input, &queue, "1005(0.0001)");
    let mut buffer = [0; 16];
    finish_stop_commands(
        &mut input,
        std::slice::from_ref(&queue),
        &None,
        &mut buffer,
        &clock,
    );
    let stats = lock(&queue.status).conversion.as_ref().unwrap().stats;
    assert_eq!(stats.input_bytes, 2, "nonrenewing 10 ms serial read budget");
    assert_eq!(stats.generated_frames, 2);
    let old_deadline = input.stop.end.get().unwrap().unwrap();
    assert_eq!(
        old_deadline,
        clock.now() - Duration::from_millis(12) + WRITE_OUT_ROOM
    );
    let (output, probe) = collect_stop_data(&queue, &receiver, &input.stop);
    assert_eq!(probe.written_len(), 50);
    assert_eq!(lock(&output.status).bytes_written, 50);
    input.forward(std::slice::from_ref(&queue), &None, &[0; 3], false);
    let status = lock(&queue.status);
    assert_eq!(status.conversion.as_ref().unwrap().discarded_input_bytes, 3);
    assert_eq!(
        status.conversion.as_ref().unwrap().stats.generated_frames,
        2
    );
    assert_eq!(status.dropped, 0);
}

#[test]
fn conversion_invalid_caller_count_makes_no_stream_calls() {
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    settings.conversions = vec![None, Some(conversion_settings("1004"))];
    assert!(matches!(
        StreamServer::start_streams(
            settings,
            boxed(input),
            vec![boxed(output)],
            vec![None, None]
        ),
        Err(Error::ConversionCount { .. })
    ));
    for probe in [input_probe, output_probe] {
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        assert!(probe.dropped.load(Ordering::SeqCst));
    }
}

#[test]
fn conversion_reverse_logs_and_controls_bypass_forward_route() {
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let (raw, raw_probe) = test_stream();
    let (in_log, in_log_probe) = test_stream();
    let (out_log, out_log_probe) = test_stream();
    output_probe.give(b"RETURN");
    input_probe.give(CONVERSION_INPUT);
    let mut settings = config("file://in", &[OUTPUT_TEXT, OUTPUT_TEXT]);
    // Bound read blocks below log FIFO capacity, independent of thread progress.
    assert!(
        CONVERSION_INPUT
            .len()
            .div_ceil(settings.options.buffer_size)
            < QUEUE_BLOCKS
    );
    settings.relay_back = Some(1);
    settings.commands = vec![
        Some(CommandFile {
            start: vec![Command::Hex(vec![7])],
            stop: vec![Command::Hex(vec![8])],
            ..Default::default()
        }),
        None,
        None,
    ];
    settings.conversions = vec![Some(conversion_settings("1004,1019")), None];
    let server = StreamServer::start_streams(
        settings,
        boxed(input),
        vec![boxed(output), boxed(raw)],
        vec![Some(boxed(in_log)), Some(boxed(out_log)), None],
    )
    .unwrap();
    wait_until("converted raw logs and feedback", || {
        output_probe.written_len() == CONVERSION_EXPECTED.len()
            && raw_probe.written_len() == CONVERSION_INPUT.len()
            && in_log_probe.written_len() == CONVERSION_INPUT.len()
            && out_log_probe.written() == b"RETURN"
            && input_probe.written() == b"\x07RETURN"
    });
    let status = server.stop();
    assert_eq!(output_probe.written(), CONVERSION_EXPECTED);
    assert_eq!(raw_probe.written(), CONVERSION_INPUT);
    assert_eq!(in_log_probe.written(), CONVERSION_INPUT);
    assert_eq!(out_log_probe.written(), b"RETURN");
    assert_eq!(input_probe.written(), b"\x07RETURN\x08");
    assert_eq!(status.streams[0].bytes_written, 6);
    assert_eq!(status.streams[0].command_bytes_written, 2);
    assert_eq!(
        status.streams[1]
            .conversion
            .as_ref()
            .unwrap()
            .stats
            .input_bytes,
        CONVERSION_INPUT.len() as u64
    );
}

#[test]
fn conversion_ordinary_inflight_read_after_stop_is_discarded() {
    let (mut input, probe) = test_stream();
    let (output, out_probe) = test_stream();
    let gate = Gate::closed();
    input.read_gate = Some(gate.clone());
    probe.give(&[0]);
    let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    settings.conversions = vec![Some(conversion_settings("1005(0.0001)"))];
    let server = start_plain(settings, input, vec![output]);
    wait_until("ordinary read in flight", || {
        probe.read_calls.load(Ordering::SeqCst) > 0
    });
    let stop = server.stop.clone();
    let joining = std::thread::spawn(move || server.stop());
    wait_until("stop requested", || stop.is_set());
    gate.open();
    let status = joining.join().unwrap();
    let conversion = status.streams[1].conversion.as_ref().unwrap();
    assert_eq!(conversion.stats.input_bytes, 0);
    assert_eq!(conversion.discarded_input_bytes, 1);
    assert_eq!(conversion.stats.generated_bytes, 0);
    assert_eq!(status.streams[1].dropped, 0);
    assert_eq!(out_probe.written_len(), 0);
    assert_eq!(status.streams[0].bytes_read, 1);
}

#[test]
fn conversion_expired_drain_counts_generated_size_once() {
    let (queue, receiver, mut input) = command_queue(8);
    conversion_route(&mut input, &queue, "1005(0.0001)");
    input.stop.set(
        Instant::now() - Duration::from_secs(2),
        Duration::from_secs(1),
    );
    input.forward(std::slice::from_ref(&queue), &None, &[0], true);
    let (output, probe) = collect_stop_data(&queue, &receiver, &input.stop);
    let status = lock(&output.status);
    assert_eq!(probe.written_len(), 0);
    assert_eq!(status.dropped, 25);
    assert_eq!(status.conversion.as_ref().unwrap().stats.input_bytes, 1);
    assert_eq!(
        status.conversion.as_ref().unwrap().stats.generated_bytes,
        25
    );
}

#[test]
fn message_text_numbers_streams_from_zero_and_skips_empty() {
    // RTKLIB-EX prints "(<index>) <text> " for each stream with a non-empty message,
    // the index counted from 0 (source, read).
    let text = server_status(&[Some("a"), None, Some("b")]).message_text();
    assert_eq!(text, "(0) a (2) b ");
    let text = server_status(&[Some(""), Some("x")]).message_text();
    assert_eq!(text, "(1) x ");
}

const WINDOW: Duration = Duration::from_millis(2_000);

fn ms(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

#[test]
fn read_rate_updates_at_the_window_and_cuts() {
    // RTKLIB-EX reads use `>=` (source, read): 1000 bytes at 2000 ms are
    // 8000 bit / 2 s.
    let start = Instant::now();
    let mut counter = StreamCounter::new(start, WINDOW);
    counter.read(1000, ms(start, 1_999));
    assert_eq!(counter.read_rate, 0);
    counter.read(0, ms(start, 2_000));
    assert_eq!(counter.read_rate, 4_000);
    assert_eq!(counter.read_bytes, 1000);
    // 1 byte in the next 3000 ms: 8 / 3 = 2.67, cut to 2 (RTKLIB-EX source, read).
    counter.read(1, ms(start, 5_000));
    assert_eq!(counter.read_rate, 2);
}

#[test]
fn write_rate_updates_above_the_window() {
    // RTKLIB-EX writes use `>` (source, read): no update at 2000 ms, one at
    // 2001 ms: 8000 / 2.001 = 3998.0.
    let start = Instant::now();
    let mut counter = StreamCounter::new(start, WINDOW);
    counter.write(1000, ms(start, 2_000));
    assert_eq!(counter.write_rate, 0);
    counter.write(0, ms(start, 2_001));
    assert_eq!(counter.write_rate, 3_998);
    assert_eq!(counter.write_bytes, 1000);
}

use crate::path::{Direction, parse_stream};

fn path(text: &str) -> StreamPath {
    parse_stream(text, Direction::Input).expect("stream text").0
}

fn spec(text: &str) -> StreamSpec {
    StreamSpec::new(path(text))
}

fn config(input: &str, outputs: &[&str]) -> ServerConfig {
    ServerConfig::new(spec(input), outputs.iter().map(|o| spec(o)).collect())
}

// Known difference KD-NR1 of the module documentation of `crate::server`: a cycle
// that is not whole milliseconds or is above the signed 32-bit range, and a position
// that is not finite, are errors; RTKLIB-EX takes such values unchecked. A cycle
// above 0 and under 1 s becomes 1000 ms, as in RTKLIB-EX (source, read).
#[test]
fn nmea_config_cycle_and_finite_rules() {
    let mut config = config("tcpcli://127.0.0.1:2101", &["file://a"]);
    assert_eq!(config.nmea, None);
    for (cycle, expected) in [
        (Duration::ZERO, None),
        (Duration::from_nanos(1), Some(1000)),
        (Duration::from_millis(1), Some(1000)),
        (Duration::from_millis(500), Some(1000)),
        (Duration::from_millis(999), Some(1000)),
        (Duration::from_millis(1000), Some(1000)),
        (Duration::from_millis(10000), Some(10000)),
        (Duration::from_millis(i32::MAX as u64), Some(i32::MAX)),
    ] {
        let request = NmeaRequest {
            position_ecef: EcefPosition::from_raw([0.0; 3]),
            cycle,
        };
        assert_eq!(request.checked().unwrap().map(|(ms, _)| ms), expected);
        config.nmea = Some(request);
        config.check().unwrap();
    }
    for cycle in [
        Duration::from_secs(1) + Duration::from_nanos(1),
        Duration::from_millis(i32::MAX as u64 + 1),
        Duration::MAX,
    ] {
        config.nmea.as_mut().unwrap().cycle = cycle;
        assert!(matches!(
            config.check(),
            Err(Error::InvalidNmeaRequest { field: "cycle", .. })
        ));
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
        for slot in 0..3 {
            let mut position_ecef = [0.0; 3];
            position_ecef[slot] = value;
            config.nmea = Some(NmeaRequest {
                position_ecef: EcefPosition::from_raw(position_ecef),
                cycle: NMEA_MIN_CYCLE,
            });
            let error = config.check().unwrap_err();
            assert!(matches!(
                error,
                Error::InvalidNmeaRequest {
                    field: "position",
                    ..
                }
            ));
            assert_eq!(
                error.to_string(),
                "NMEA request position: ECEF and geodetic values must be finite"
            );
            config.nmea.as_mut().unwrap().cycle = Duration::ZERO;
            config.check().unwrap();
        }
    }
}

// Known difference KD-SV2 of the module documentation of `crate::server` for the
// log cases (`LogNotAllowed`, `LogPath`): RTKLIB-EX gives no error there, so those
// expected values follow the rule of rtklib2. The other cases follow the
// documentation of `check`.
#[test]
fn check_gives_each_variant() {
    let tcp = "tcpcli://127.0.0.1:2101";
    assert!(config(tcp, &["file://a"]).check().is_ok());
    assert!(matches!(
        config(tcp, &[]).check(),
        Err(Error::OutputCount(0))
    ));
    let five = ["file://a"; 5];
    assert!(matches!(
        config(tcp, &five).check(),
        Err(Error::OutputCount(5))
    ));
    for (number, expected) in [(0, 0), (3, 3)] {
        let mut two = config(tcp, &["file://a", "file://b"]);
        two.relay_back = Some(number);
        assert!(matches!(two.check(), Err(Error::RelayBack(n)) if n == expected));
    }
    let mut with_log = config("file://in", &["file://a"]);
    with_log.input.log = Some(path("file://log"));
    assert!(matches!(with_log.check(), Err(Error::LogNotAllowed(0))));
    let mut stdio = config(tcp, &[""]);
    stdio.outputs[0].log = Some(path("file://log"));
    assert!(matches!(stdio.check(), Err(Error::LogNotAllowed(1))));
    let mut not_file = config(tcp, &["file://a"]);
    not_file.input.log = Some(path("tcpsvr://:2101"));
    assert!(matches!(not_file.check(), Err(Error::LogPath(0))));
}

#[test]
fn output_path_check_follows_the_input_kind() {
    // Two files clash on the path alone, whatever the `::` options.
    assert!(output_is_input(&path("file://a"), &path("file://a::S=1")));
    assert!(!output_is_input(&path("file://a"), &path("file://b")));
    // Standard input: no check, also for standard output.
    assert!(!output_is_input(&path(""), &path("")));
    // Other kinds: the whole typed path.
    let tcp = path("tcpcli://127.0.0.1:2101");
    assert!(output_is_input(&tcp, &tcp.clone()));
    assert!(!output_is_input(&tcp, &path("tcpcli://127.0.0.1:2102")));
}

use crate::stream::test_support::{Temp, copy_replay_files, manual_start, stream_testdata};

/// The text of `name` in the folder of `dir`.
fn text(dir: &Temp, name: &str) -> String {
    dir.0.join(name).to_str().expect("path text").to_owned()
}

fn start_error(config: ServerConfig) -> Error {
    match StreamServer::start(config) {
        Ok(_) => panic!("start must fail"),
        Err(error) => error,
    }
}

// Known difference KD-SV2 of the module documentation of `crate::server`: the
// error for a log that is no file follows the rule of rtklib2; RTKLIB-EX gives
// none.
#[test]
fn check_makes_no_file() {
    let dir = Temp::new("check");
    std::fs::create_dir_all(&dir.0).expect("make the test folder");
    let mut config = config("tcpcli://127.0.0.1:2101", &["tcpcli://127.0.0.1:2102"]);
    config.outputs[0].log = Some(path(&text(&dir, "log")));
    config.check().expect("a valid configuration");
    config.input.log = Some(path("tcpsvr://:2101"));
    assert!(matches!(config.check(), Err(Error::LogPath(0))));
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn output_that_is_the_input_is_an_error_before_its_open() {
    let dir = Temp::new("same");
    std::fs::create_dir_all(&dir.0).expect("make the test folder");
    let input = text(&dir, "a");
    std::fs::write(&input, b"x").expect("make the input");
    let same = format!("{input}::S=1");
    assert!(matches!(
        start_error(config(&input, &[&same])),
        Error::OutputPath(1)
    ));
}

// RTKLIB-EX compares the text of each output with the input text (source, read),
// also for paths that the file compare leaves out.
#[test]
fn output_with_the_input_text_is_refused_for_any_kind() {
    let tcp = "tcpcli://127.0.0.1:2101";
    assert!(matches!(
        start_error(config(tcp, &[tcp])),
        Error::OutputPath(1)
    ));
    #[cfg(unix)]
    assert!(matches!(
        start_error(config("/dev/null", &["/dev/null"])),
        Error::OutputPath(1)
    ));
}

// The input opens first (as in RTKLIB-EX, source read), so a missing input is an
// open error and no output is made.
#[test]
fn missing_input_is_an_open_error_before_any_output_open() {
    let dir = Temp::new("missing");
    std::fs::create_dir_all(&dir.0).expect("make the test folder");
    let input = text(&dir, "missing");
    let output = text(&dir, "out");
    assert!(matches!(
        start_error(config(&input, &[&output])),
        Error::Open { .. }
    ));
    assert!(!dir.0.join("out").exists());
}

// Known difference KD-SV2 of the module documentation of `crate::server`: a log that
// cannot open is a start error here; RTKLIB-EX does not check that open.
#[test]
fn log_that_cannot_open_is_an_open_error() {
    let dir = Temp::new("log");
    std::fs::create_dir_all(&dir.0).expect("make the test folder");
    let folder = text(&dir, "folder");
    std::fs::create_dir(&folder).expect("make the folder");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
    let port = listener.local_addr().expect("address").port();
    let mut config = config(&format!("tcpcli://127.0.0.1:{port}"), &[&text(&dir, "out")]);
    config.input.log = Some(path(&folder));
    assert!(matches!(start_error(config), Error::Open { .. }));
}

use crate::clock::Clock;

const TCP_INPUT: &str = "tcpcli://127.0.0.1:2101";

/// A test folder that exists and is empty.
fn fresh(name: &str) -> Temp {
    let dir = Temp::new(name);
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir_all(&dir.0).expect("make the test folder");
    dir
}

fn file_count(dir: &Temp) -> usize {
    std::fs::read_dir(&dir.0).expect("read the folder").count()
}

/// `config` with a manual clock at the UTC time `utc`.
fn with_clock(mut config: ServerConfig, utc: Time) -> ServerConfig {
    config.options.clock = Clock::manual(utc, 0);
    config
}

/// Asserts that `error` is `SameFile` with these roles and, when given, this name.
fn assert_same_file(error: Error, roles: (FileRole, FileRole), name: Option<&str>) {
    match error {
        Error::SameFile {
            first,
            second,
            path,
        } => {
            assert_eq!((first, second), roles);
            if let Some(name) = name {
                assert_eq!(path, name);
            }
        }
        other => panic!("wrong error: {other}"),
    }
}

// RTKLIB-EX replaces the time keywords of each name at its open (source, read). The
// names come out equal here: `%Y` is 2008 at GPS 2008-05-26 06:30. The refusals of
// two outputs that name one file and of an output that names the input file by
// another text are known difference KD-SV1 of the module documentation of
// `crate::server`: RTKLIB-EX opens them. Rule of rtklib2.
#[test]
fn keyword_names_that_meet_are_refused() {
    let gps = Time::from_calendar(CalendarFields::from_raw([
        2008.0, 5.0, 26.0, 6.0, 30.0, 0.0,
    ]))
    .expect("time");
    let dir = fresh("keyword-names");
    let (first, second) = (text(&dir, "o_%Y.ubx"), text(&dir, "o_2008.ubx"));
    let two = with_clock(config(TCP_INPUT, &[&first, &second]), gps.gps_to_utc());
    assert_same_file(
        start_error(two),
        (FileRole::Stream(1), FileRole::Stream(2)),
        Some(&second),
    );
    assert_eq!(file_count(&dir), 0);
    let input = text(&dir, "i_2008.ubx");
    std::fs::write(&input, [1, 2, 3]).expect("make the input");
    let replay = config(&text(&dir, "i_%Y.ubx"), &[&input]);
    let replay = with_clock(replay, gps.gps_to_utc());
    assert!(matches!(start_error(replay), Error::OutputPath(1)));
    assert_eq!(std::fs::read(&input).expect("input"), [1, 2, 3]);
}

// RTKLIB-EX takes the start time of the tag header of an input with `::T` for the
// outputs (source, read): the header of the stored file starts at GPST
// 2008/05/26 05:59:24.599 (`testdata/reference/commands.txt`, section 21: the header
// start, and run f2, whose first output is `swap_055924.ubx`). The clock time gives
// other names. The refusal of two outputs that name one file is known difference
// KD-SV1 of `crate::server`: RTKLIB-EX opens both. Rule of rtklib2.
#[test]
fn replay_header_time_names_the_outputs() {
    let utc = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 12.0, 16.0, 0.0, 0.0, 0.0,
    ]))
    .expect("time");
    let dir = fresh("header-time");
    let data = stream_testdata("ubx_20080526.ubx");
    let input = format!("{}::T", data.to_str().expect("path text"));
    let (first, second) = (text(&dir, "s_%h%M%S.ubx"), text(&dir, "s_055924.ubx"));
    let two = with_clock(config(&input, &[&first, &second]), utc);
    assert_same_file(
        start_error(two),
        (FileRole::Stream(1), FileRole::Stream(2)),
        None,
    );
    assert_eq!(file_count(&dir), 0);
}

// RTKLIB-EX makes `<name>.tag` of an output or log with `::T` and removes it without
// (source, read). The refusal of a stream or log whose file or `.tag` file is the
// file of another is known difference KD-SV1 of `crate::server`: RTKLIB-EX opens
// them. Rule of rtklib2.
#[test]
fn tag_file_names_are_checked() {
    let dir = fresh("tag-names");
    let tag = |name: &str| text(&dir, name);
    let streams = (FileRole::StreamTag(1), FileRole::Stream(2));
    let error = start_error(config(
        TCP_INPUT,
        &[&format!("{}::T", tag("a.ubx")), &tag("a.ubx.tag")],
    ));
    assert_eq!(
        error.to_string(),
        format!(
            "same file for time tag file of output 1 and output 2: {}",
            tag("a.ubx.tag")
        )
    );
    assert_same_file(error, streams, Some(&tag("a.ubx.tag")));
    let error = start_error(config(
        TCP_INPUT,
        &[&tag("e.ubx.tag"), &format!("{}::T", tag("e.ubx"))],
    ));
    assert_same_file(error, (FileRole::Stream(1), FileRole::StreamTag(2)), None);
    assert_eq!(file_count(&dir), 0);
    copy_replay_files(&dir, "ubx_20080526.ubx", "in.ubx");
    let before = std::fs::read(tag("in.ubx.tag")).expect("tag file");
    let replay = format!("{}::T", tag("in.ubx"));
    let error = start_error(config(&replay, &[&tag("in.ubx.tag")]));
    assert_same_file(error, (FileRole::StreamTag(0), FileRole::Stream(1)), None);
    assert_eq!(std::fs::read(tag("in.ubx.tag")).expect("tag file"), before);
    let mut logged = config(TCP_INPUT, &[&tag("l.log.tag"), "tcpcli://127.0.0.1:2102"]);
    logged.outputs[1].log = Some(path(&tag("l.log")));
    let error = start_error(logged);
    assert_eq!(
        error.to_string(),
        format!(
            "same file for output 1 and time tag file of output 2 log: {}",
            tag("l.log.tag")
        )
    );
    assert_same_file(error, (FileRole::Stream(1), FileRole::LogTag(2)), None);
}

// The old `.tag` file of an output without `::T` is removed at its open, so it
// clashes only with files opened before it (RTKLIB-EX source, read). The two
// refusals are known difference KD-SV1 of `crate::server`: RTKLIB-EX opens the later
// output and removes the file of the earlier stream. Rule of rtklib2.
#[test]
fn removal_clashes_only_with_files_opened_before() {
    let dir = fresh("removal");
    let name = |name: &str| text(&dir, name);
    std::fs::write(name("in.bin"), [1, 2, 3]).expect("make the input");
    let ok = config(&name("in.bin"), &[&name("b.ubx"), &name("b.ubx.tag")]);
    let server = StreamServer::start(ok).expect("start");
    let held = |file: &str| std::fs::read(name(file)).is_ok_and(|bytes| bytes.len() == 3);
    wait_until("both outputs hold the input", || {
        held("b.ubx") && held("b.ubx.tag")
    });
    let _ = server.stop();
    for file in ["b.ubx", "b.ubx.tag"] {
        assert_eq!(std::fs::read(name(file)).expect("output"), [1, 2, 3]);
    }
    let reverse = config(&name("in.bin"), &[&name("d.ubx.tag"), &name("d.ubx")]);
    let error = start_error(reverse);
    assert_same_file(error, (FileRole::Stream(1), FileRole::StreamTag(2)), None);
    assert!(!dir.0.join("d.ubx").exists() && !dir.0.join("d.ubx.tag").exists());
    std::fs::write(name("c.ubx.tag"), [1, 2, 3]).expect("make the input");
    let input_case = config(&name("c.ubx.tag"), &[&name("c.ubx")]);
    let error = start_error(input_case);
    assert_same_file(error, (FileRole::Stream(0), FileRole::StreamTag(1)), None);
    assert_eq!(std::fs::read(name("c.ubx.tag")).expect("input"), [1, 2, 3]);
    assert!(!dir.0.join("c.ubx").exists());
}

// Known difference KD-SV1 of the module documentation of `crate::server`: an output
// that names the input file by another text, and an output and a log that name one
// file, are refused before any open, and no file changes; RTKLIB-EX opens them. Rule
// of rtklib2. The input takes the clock time for its own name (RTKLIB-EX source,
// read), also with `::T`; a log takes the header time of an input with `::T` as the
// outputs do. Names as in the replay test above.
#[test]
fn each_role_takes_its_time() {
    let utc = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 12.0, 16.0, 0.0, 0.0, 0.0,
    ]))
    .expect("time");
    let dir = fresh("role-times");
    copy_replay_files(&dir, "ubx_20080526.ubx", "r_2026.ubx");
    let before = std::fs::read(text(&dir, "r_2026.ubx")).expect("log");
    let input = format!("{}::T", text(&dir, "r_%Y.ubx"));
    let own = with_clock(config(&input, &[&text(&dir, "r_2026.ubx")]), utc);
    assert!(matches!(start_error(own), Error::OutputPath(1)));
    assert_eq!(
        std::fs::read(text(&dir, "r_2026.ubx")).expect("log"),
        before
    );
    let empty = fresh("role-times-log");
    let data = stream_testdata("ubx_20080526.ubx");
    let input = format!("{}::T", data.to_str().expect("path text"));
    let mut logged = config(
        &input,
        &["tcpcli://127.0.0.1:2102", &text(&empty, "l_055924.log")],
    );
    logged.outputs[0].log = Some(path(&text(&empty, "l_%h%M%S.log")));
    let error = start_error(with_clock(logged, utc));
    assert_same_file(error, (FileRole::Stream(2), FileRole::Log(1)), None);
    assert_eq!(file_count(&empty), 0);
}

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Longest time a test waits for a state (start value, untested).
const TIMEOUT: Duration = Duration::from_secs(10);

/// Longest wait of a call at a closed gate: above every wait of a test before it
/// opens the gate, also on a loaded runner that stops a test for seconds.
const GATE_LIMIT: Duration = Duration::from_secs(30);

/// Write-out time of a test that wants every queued block written: far above the
/// time the test streams need, also on a loaded runner that stops a test for
/// seconds.
const WRITE_OUT_ROOM: Duration = Duration::from_secs(60);

/// Waits until `condition` holds; fails after `TIMEOUT`.
fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < TIMEOUT, "timeout: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// What a test stream saw and what it gives; shared with the test.
#[derive(Default)]
struct Probe {
    to_read: Mutex<VecDeque<Vec<u8>>>,
    written: Mutex<Vec<u8>>,
    write_calls: AtomicUsize,
    read_calls: AtomicUsize,
    read_sizes: Mutex<Vec<usize>>,
    dropped: AtomicBool,
    /// Reads that gave data, and reads that gave 0 bytes; both change under the
    /// lock of `to_read`.
    blocks_read: AtomicUsize,
    empty_reads: AtomicUsize,
    /// One letter for each call, in order: `w` at the entry of `write`, `r` at the
    /// entry of `read`.
    events: Mutex<String>,
    /// State that `state()` gives when it is set.
    state: Mutex<Option<StreamState>>,
    /// `message()` waits while this is set, and counts each wait in
    /// `message_waits`.
    message_hold: AtomicBool,
    message_waits: AtomicUsize,
    /// `state()` panics while this is set.
    panic_state: AtomicBool,
}

impl Probe {
    fn give(&self, bytes: &[u8]) {
        self.to_read.lock().unwrap().push_back(bytes.to_vec());
    }

    /// Gives all `blocks` under one lock, and gives the count of empty reads at
    /// that moment. The reading thread has taken them all when `empty_reads` is
    /// above it: it reads until 0 and gives each block on first.
    fn give_all(&self, blocks: impl IntoIterator<Item = Vec<u8>>) -> usize {
        let mut queue = self.to_read.lock().unwrap();
        queue.extend(blocks);
        self.empty_reads.load(Ordering::SeqCst)
    }

    fn events(&self) -> String {
        self.events.lock().unwrap().clone()
    }

    fn written(&self) -> Vec<u8> {
        self.written.lock().unwrap().clone()
    }

    fn written_len(&self) -> usize {
        self.written.lock().unwrap().len()
    }
}

/// How much of a block a test stream takes in `write`.
#[derive(Clone, Copy)]
enum Take {
    All,
    Nothing,
    Half,
}

type WriteHook = Box<dyn FnMut(&[u8]) + Send>;

struct TestStream {
    probe: Arc<Probe>,
    state: StreamState,
    message: Option<String>,
    take: Take,
    takes: VecDeque<Take>,
    write_hook: Option<WriteHook>,
    fail_write: bool,
    /// `write` call number `k` and later panic.
    panic_from: Option<usize>,
    /// `write` call number `k` and later wait until the gate is open.
    gate: Option<(usize, Arc<Gate>)>,
    /// Each `read` waits until the gate is open.
    read_gate: Option<Arc<Gate>>,
    serial_stop_read: bool,
    read_clock: Option<(StopReadClock, VecDeque<Duration>)>,
    fail_read_from: Option<usize>,
    close_after_read: Option<usize>,
}

/// A gate that a test holds closed to make `write` wait.
struct Gate {
    open: Mutex<bool>,
    changed: std::sync::Condvar,
}

impl Gate {
    fn closed() -> Arc<Gate> {
        Arc::new(Gate {
            open: Mutex::new(false),
            changed: std::sync::Condvar::new(),
        })
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.changed.notify_all();
    }

    /// Waits until the gate is open, at most `GATE_LIMIT`.
    fn pass(&self) {
        let mut open = self.open.lock().unwrap();
        let start = Instant::now();
        while !*open && start.elapsed() < GATE_LIMIT {
            open = self.changed.wait_timeout(open, GATE_LIMIT).unwrap().0;
        }
    }
}

impl Drop for TestStream {
    fn drop(&mut self) {
        self.probe.dropped.store(true, Ordering::SeqCst);
    }
}

impl ByteStream for TestStream {
    fn supports_serial_stop_read(&self) -> bool {
        self.serial_stop_read
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let call = self.probe.read_calls.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some((clock, steps)) = &mut self.read_clock {
            clock.advance(steps.pop_front().unwrap_or_default());
        }
        if self.fail_read_from.is_some_and(|first| call >= first) {
            return Err(std::io::Error::other("test read failure").into());
        }
        if self.close_after_read.is_some_and(|last| call >= last) {
            *self.probe.state.lock().unwrap() = Some(StreamState::Closed);
        }
        self.probe.events.lock().unwrap().push('r');
        self.probe.read_sizes.lock().unwrap().push(buffer.len());
        if let Some(gate) = &self.read_gate {
            gate.pass();
        }
        let mut queue = self.probe.to_read.lock().unwrap();
        let Some(mut block) = queue.pop_front() else {
            self.probe.empty_reads.fetch_add(1, Ordering::SeqCst);
            return Ok(0);
        };
        self.probe.blocks_read.fetch_add(1, Ordering::SeqCst);
        let count = block.len().min(buffer.len());
        buffer[..count].copy_from_slice(&block[..count]);
        if count < block.len() {
            queue.push_front(block.split_off(count));
        }
        Ok(count)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let call = self.probe.write_calls.fetch_add(1, Ordering::SeqCst) + 1;
        self.probe.events.lock().unwrap().push('w');
        if let Some(hook) = &mut self.write_hook {
            hook(bytes);
        }
        if let Some((first, gate)) = &self.gate
            && call >= *first
        {
            gate.pass();
        }
        assert!(
            self.panic_from.is_none_or(|first| call < first),
            "test panic in write"
        );
        if self.fail_write {
            return Err(Error::Io(std::io::Error::other("test failure")));
        }
        let count = match self.takes.pop_front().unwrap_or(self.take) {
            Take::All => bytes.len(),
            Take::Nothing => 0,
            Take::Half => bytes.len() / 2,
        };
        self.probe.written.lock().unwrap().extend(&bytes[..count]);
        Ok(count)
    }

    fn state(&self) -> StreamState {
        assert!(
            !self.probe.panic_state.load(Ordering::SeqCst),
            "test panic in state"
        );
        (*self.probe.state.lock().unwrap()).unwrap_or(self.state)
    }

    fn message(&self) -> Option<String> {
        let probe = &self.probe;
        if probe.message_hold.load(Ordering::SeqCst) {
            probe.message_waits.fetch_add(1, Ordering::SeqCst);
            let start = Instant::now();
            while probe.message_hold.load(Ordering::SeqCst) && start.elapsed() < GATE_LIMIT {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        self.message.clone()
    }
}

/// A test stream that takes all bytes, in state `Connected`, and its probe.
fn test_stream() -> (TestStream, Arc<Probe>) {
    let probe = Arc::new(Probe::default());
    let stream = TestStream {
        probe: Arc::clone(&probe),
        state: StreamState::Connected,
        message: None,
        take: Take::All,
        takes: VecDeque::new(),
        write_hook: None,
        fail_write: false,
        panic_from: None,
        gate: None,
        read_gate: None,
        serial_stop_read: false,
        read_clock: None,
        fail_read_from: None,
        close_after_read: None,
    };
    (stream, probe)
}

fn boxed(stream: TestStream) -> Box<dyn ByteStream> {
    Box::new(stream)
}

fn nmea_settings(cycle: Duration) -> NmeaRequest {
    NmeaRequest {
        position_ecef: EcefPosition::from_raw([rtklib2_core::consts::RE_WGS84, 0.0, 0.0]),
        cycle,
    }
}

fn nmea_clock(tick: u32) -> Clock {
    Clock::manual(
        Time::from_calendar(CalendarFields::from_raw([
            2026.0, 12.0, 18.0, 12.0, 34.0, 56.0,
        ]))
        .unwrap(),
        tick,
    )
}

fn set_nmea(worker: &mut Worker, clock: Clock, cycle: Duration) {
    worker.nmea = NmeaState::new(&nmea_settings(cycle), clock).unwrap();
    worker.nmea.as_mut().unwrap().start();
}

#[test]
fn nmea_control_counts_short_zero_and_error() {
    // Made-up writer faults: each request owns one attempt, never a tail retry.
    for take in [Take::All, Take::Nothing, Take::Half] {
        let (mut stream, probe) = test_stream();
        stream.takes = [take, Take::All].into();
        let mut worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
        let clock = nmea_clock(0);
        set_nmea(&mut worker, clock.clone(), NMEA_MIN_CYCLE);
        worker.request(Some(0));
        let length = gga(&GgaFix::new(
            clock.now().to_calendar(),
            0.0,
            0.0,
            0.0,
            1,
            10,
        ))
        .len() as u64;
        let written = probe.written_len() as u64;
        let status = lock(&worker.status).clone();
        assert_eq!(status.command_bytes_written, written);
        assert_eq!(
            status.command_bytes_written + status.command_bytes_dropped,
            length
        );
        assert_eq!(
            (status.bytes_written, status.dropped, status.rate_bps),
            (0, 0, 0)
        );
        assert!(worker.failed.is_none() && status.command_error.is_none());
        let text = ServerStatus {
            streams: vec![status],
            logs: vec![None],
        }
        .message_text();
        assert_eq!(text.contains("control bytes dropped:"), written != length);
        worker.request(Some(1));
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
        clock.advance(1000);
        worker.request(Some(1000));
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
        let status = lock(&worker.status);
        assert_eq!(status.command_bytes_written, written + length);
        assert_eq!(
            status.command_bytes_written + status.command_bytes_dropped,
            2 * length
        );
    }
    for panic in [false, true] {
        let (mut stream, probe) = test_stream();
        stream.fail_write = !panic;
        stream.panic_from = panic.then_some(1);
        let mut worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
        let clock = nmea_clock(0);
        set_nmea(&mut worker, clock.clone(), NMEA_MIN_CYCLE);
        worker.request(Some(0));
        let first = worker.failed.clone();
        assert!(first.is_some());
        let length = lock(&worker.status).command_bytes_dropped;
        assert!(length > 0);
        worker.request(Some(1000));
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
        assert_eq!(worker.failed, first);
        assert_eq!(lock(&worker.status).command_bytes_dropped, 2 * length);
        assert!(lock(&worker.status).command_error.is_some());
    }
}

#[test]
fn nmea_stops_without_an_extra_request() {
    let (input, probe) = test_stream();
    let stop = Arc::new(StopSignal::default());
    let mut worker = Worker::new(boxed(input), WINDOW, stop.clone(), true);
    set_nmea(&mut worker, nmea_clock(0), NMEA_MIN_CYCLE);
    stop.set(Instant::now(), WRITE_OUT_ROOM);
    let end = *stop.end.get().unwrap();
    worker.request(Some(0));
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
    assert_eq!(lock(&worker.status).command_bytes_dropped, 0);
    assert_eq!(
        worker.nmea.as_ref().unwrap().last_tick,
        0u32.wrapping_sub(1000)
    );
    assert_eq!(*stop.end.get().unwrap(), end);
}

#[test]
fn nmea_follows_periodic_and_uses_send_time() {
    let clock = nmea_clock(0);
    let order = Arc::new(Mutex::new(Vec::new()));
    let (mut input, _) = test_stream();
    let (mut output, _) = test_stream();
    for (stream, advance) in [(&mut input, 0), (&mut output, 2500)] {
        let order = Arc::clone(&order);
        let clock = clock.clone();
        stream.write_hook = Some(Box::new(move |bytes| {
            order.lock().unwrap().push(bytes.to_vec());
            clock.advance(advance);
        }));
    }
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.nmea = Some(nmea_settings(NMEA_MIN_CYCLE));
    config.options.clock = clock;
    config.commands = ["I", "O"]
        .map(|text| {
            Some(CommandFile {
                periodic: vec![(Command::Text(text.into()), NMEA_MIN_CYCLE)],
                ..CommandFile::default()
            })
        })
        .into();
    let server =
        StreamServer::start_streams(config, boxed(input), vec![boxed(output)], vec![None, None])
            .unwrap();
    wait_until("ordered request", || order.lock().unwrap().len() >= 3);
    let _ = server.stop();
    let order = order.lock().unwrap();
    assert_eq!(&order[..2], &[b"I\r\n".to_vec(), b"O\r\n".to_vec()]);
    assert!(order[2].starts_with(b"$GPGGA,123458.50,"));

    // Fake WAIT moves UTC during a batch, after phase tick capture.
    let (stream, probe) = test_stream();
    let mut worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
    let clock = nmea_clock(0);
    set_nmea(&mut worker, clock.clone(), NMEA_MIN_CYCLE);
    let tick = clock.tick();
    assert!(worker.command(
        &[Command::Wait(Duration::from_secs(2)), Command::Hex(vec![7])],
        |wait| {
            clock.advance(wait.as_millis() as u64);
            Ok(())
        }
    ));
    worker.request(Some(tick));
    assert!(probe.written()[1..].starts_with(b"$GPGGA,123458.00,"));
    assert_eq!(worker.nmea.as_ref().unwrap().last_tick, tick);
}

#[test]
fn nmea_schedule_follows_c_ticks() {
    // Made-up ticks; initial bias and signed predicate as in RTKLIB-EX (source,
    // read).
    for (start, cycle, phases) in [
        (
            0,
            1000,
            vec![
                (0, true),
                (999, false),
                (1000, true),
                (1010, false),
                (2033, true),
                (7000, true),
                (7001, false),
            ],
        ),
        (
            2000,
            10000,
            vec![
                (2000, false),
                (10999, false),
                (11000, true),
                (20999, false),
                (21000, true),
            ],
        ),
        (
            u32::MAX - 499,
            1000,
            vec![
                (u32::MAX - 499, true),
                (499, false),
                (500, true),
                (499, false),
                (500u32.wrapping_add(1 << 31), false),
                (1500, true),
            ],
        ),
    ] {
        let mut request = NmeaState::new(
            &nmea_settings(Duration::from_millis(cycle)),
            nmea_clock(start),
        )
        .unwrap()
        .unwrap();
        request.start();
        for (tick, expected) in phases {
            assert_eq!(
                request.sentence(tick).is_some(),
                expected,
                "start {start}, cycle {cycle}, tick {tick}"
            );
            if expected {
                assert_eq!(request.last_tick, tick);
            }
        }
    }
    let clock = nmea_clock(0);
    let mut request = NmeaState::new(&nmea_settings(NMEA_MIN_CYCLE), clock.clone())
        .unwrap()
        .unwrap();
    request.start();
    assert!(request.sentence(0).is_some());
    clock.set(clock.now() + 3600.0);
    assert_eq!(clock.tick(), 0);
    assert!(request.sentence(clock.tick()).is_none());
    clock.advance(1000);
    let line = request.sentence(clock.tick()).unwrap();
    assert!(line.starts_with("$GPGGA,133457.00,"), "{line}");
}

#[test]
fn nmea_request_has_c_fields_through_start_streams() {
    // Line 4 of the stored run of `str2str -p -35.27 -70.37 100` of RTKLIB-EX
    // (`testdata/reference/commands.txt`, section 66), sent at UTC 18:53:39.69.
    const C_LINES: &str = include_str!("../../../../testdata/reference/str2str_gga_points.txt");
    let expected = C_LINES.split_inclusive("\r\n").nth(3).expect("line 4");
    let start = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 12.0, 26.0, 18.0, 53.0, 39.69,
    ]))
    .unwrap();
    let clock = Clock::manual(start, 42);
    let position = [-35.27f64.to_radians(), -70.37f64.to_radians(), 100.0];
    let ecef = rtklib2_core::coord::geodetic_to_ecef(&Geodetic::from_raw(position));
    let (input, probe) = test_stream();
    let (output, out_probe) = test_stream();
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.clock = clock.clone();
    config.nmea = Some(NmeaRequest {
        position_ecef: ecef,
        cycle: NMEA_MIN_CYCLE,
    });
    let server =
        StreamServer::start_streams(config, boxed(input), vec![boxed(output)], vec![None, None])
            .unwrap();
    // No panic at the time limit: the comparison with the C line reports a lost
    // sentence.
    let waiting = Instant::now();
    while probe.written_len() < expected.len() && waiting.elapsed() < TIMEOUT {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(probe.written(), expected.as_bytes());
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
    clock.advance(1000);
    wait_until("second GGA", || probe.written_len() > expected.len());
    let status = server.stop();
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
    assert!(
        probe
            .written()
            .windows(17)
            .any(|s| s == b"$GPGGA,185340.69,")
    );
    assert_eq!(
        status.streams[0].command_bytes_written,
        probe.written_len() as u64
    );
    assert_eq!(status.streams[0].bytes_written, 0);
    assert_eq!(status.streams[1].bytes_written, 0);
    assert!(out_probe.written().is_empty());
}

#[test]
fn nmea_startup_bias_begins_after_start_actions() {
    let clock = nmea_clock(0);
    let (mut input, probe) = test_stream();
    let advanced = clock.clone();
    input.write_hook = Some(Box::new(move |bytes| {
        if bytes == b"START\r\n" {
            advanced.advance(5000);
        }
    }));
    let (output, _) = test_stream();
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.clock = clock.clone();
    config.nmea = Some(nmea_settings(Duration::from_secs(10)));
    config.commands = vec![
        Some(CommandFile {
            start: vec![Command::Text("START".into())],
            ..CommandFile::default()
        }),
        None,
    ];
    let server =
        StreamServer::start_streams(config, boxed(input), vec![boxed(output)], vec![None, None])
            .unwrap();
    wait_until("first input phase", || {
        probe.empty_reads.load(Ordering::SeqCst) > 0
    });
    assert_eq!(clock.tick(), 5000);
    clock.advance(8999);
    let before = probe.empty_reads.load(Ordering::SeqCst);
    wait_until("phase before request boundary", || {
        probe.empty_reads.load(Ordering::SeqCst) > before
    });
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
    clock.advance(1);
    wait_until("biased request boundary", || {
        probe.write_calls.load(Ordering::SeqCst) == 3
    });
    let _ = server.stop();
    assert!(probe.written().starts_with(b"START\r\n$GPGGA,123510.00,"));
}

#[test]
fn nmea_invalid_caller_config_makes_no_stream_calls() {
    let (input, probe) = test_stream();
    let (output, out_probe) = test_stream();
    probe.panic_state.store(true, Ordering::SeqCst);
    out_probe.panic_state.store(true, Ordering::SeqCst);
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.nmea = Some(NmeaRequest {
        position_ecef: EcefPosition::from_raw([f64::NAN; 3]),
        cycle: NMEA_MIN_CYCLE,
    });
    assert!(matches!(
        StreamServer::start_streams(config, boxed(input), vec![boxed(output)], vec![None, None]),
        Err(Error::InvalidNmeaRequest { .. })
    ));
    for probe in [probe, out_probe] {
        assert!(probe.dropped.load(Ordering::SeqCst));
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn nmea_inflight_stop_keeps_deadline_and_sends_only_stop_afterward() {
    let (mut input, probe) = test_stream();
    let gate = Gate::closed();
    input.gate = Some((1, gate.clone()));
    let (output, _) = test_stream();
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.nmea = Some(nmea_settings(NMEA_MIN_CYCLE));
    config.options.clock = nmea_clock(0);
    config.commands = vec![
        Some(CommandFile {
            stop: vec![Command::Hex(vec![7])],
            ..CommandFile::default()
        }),
        None,
    ];
    let server =
        StreamServer::start_streams(config, boxed(input), vec![boxed(output)], vec![None, None])
            .unwrap();
    wait_until("in-flight GGA", || {
        probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let stop = server.stop.clone();
    let stopped = std::thread::spawn(move || server.stop());
    wait_until("stop during GGA write", || stop.is_set());
    let end = *stop.end.get().unwrap();
    gate.open();
    let status = stopped.join().unwrap();
    assert_eq!(*stop.end.get().unwrap(), end);
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
    let written = probe.written();
    assert!(written.starts_with(b"$GPGGA,123456.00,") && written.ends_with(b"\r\n\x07"));
    assert_eq!(
        status.streams[0].command_bytes_written,
        written.len() as u64
    );
    assert_eq!(status.streams[0].command_bytes_dropped, 0);
}

const INPUT_TEXT: &str = "tcpcli://127.0.0.1:2101";
const OUTPUT_TEXT: &str = "tcpcli://127.0.0.1:2102";

#[test]
fn logs_and_relay_back_follow_the_c_loop() {
    // RTKLIB-EX (source, read): input bytes go to the input log; bytes read back
    // from output 2 go to the log of output 2 and, for relay back 2, to the input.
    let input_bytes: Vec<u8> = (0..3000u32).map(|i| i as u8).collect();
    let back_bytes = vec![7u8; 1500];
    for relay_back in [Some(2), Some(1)] {
        let (input, input_probe) = test_stream();
        let (input_log, input_log_probe) = test_stream();
        let (out1, _) = test_stream();
        let (out2, out2_probe) = test_stream();
        let (out2_log, out2_log_probe) = test_stream();
        input_probe.give(&input_bytes);
        out2_probe.give(&back_bytes);
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        config.relay_back = relay_back;
        let logs = vec![Some(boxed(input_log)), None, Some(boxed(out2_log))];
        let server =
            StreamServer::start_streams(config, boxed(input), vec![boxed(out1), boxed(out2)], logs)
                .expect("start");
        wait_until("input log", || input_log_probe.written() == input_bytes);
        wait_until("output 2 log", || out2_log_probe.written() == back_bytes);
        if relay_back == Some(2) {
            wait_until("relay back", || input_probe.written() == back_bytes);
        } else {
            // Two more input cycles: a relay block would have been written.
            let calls = input_probe.read_calls.load(Ordering::SeqCst);
            wait_until("input cycles", || {
                input_probe.read_calls.load(Ordering::SeqCst) >= calls + 2
            });
            assert!(input_probe.written().is_empty());
        }
        let status = server.stop();
        assert_sums(&status, relay_back);
    }
}

#[test]
fn only_file_and_standard_input_wait_for_outputs() {
    for (text, waits) in [
        ("file://a", true),
        ("", true),
        ("serial://ttyUSB0:9600", false),
        ("tcpsvr://:2101", false),
        ("tcpcli://127.0.0.1:2101", false),
    ] {
        assert_eq!(waits_for_outputs(&path(text)), waits, "{text}");
    }
}

// Checks known difference KD-SV6 of `rtklib2_stream::server`: a cycle under 1 ms is
// raised to 1 ms. This is the rule of rtklib2; RTKLIB-EX takes any cycle.
#[test]
fn cycle_floor_is_one_millisecond() {
    let one = Duration::from_millis(1);
    assert_eq!(thread_cycle(Duration::ZERO), one);
    assert_eq!(thread_cycle(Duration::from_micros(999)), one);
    assert_eq!(
        thread_cycle(Duration::from_millis(10)),
        Duration::from_millis(10)
    );
}

// The rule of the write-out time of `stop`; RTKLIB-EX has no such time (KD-SV4 of
// `crate::server`). The instants are handed in, so the result does not depend on
// the clock.
#[test]
fn stop_signal_ends_the_write_out_at_its_time() {
    let now = Instant::now();
    let limit = Duration::from_secs(10);
    let signal = StopSignal::default();
    assert!(!signal.is_set());
    assert!(!signal.expired(now + limit));
    signal.set(now, limit);
    assert!(signal.is_set());
    assert!(!signal.expired(now));
    assert!(!signal.expired(now + limit - Duration::from_nanos(1)));
    assert!(signal.expired(now + limit));
    signal.set(now, Duration::ZERO);
    assert!(!signal.expired(now));
    let endless = StopSignal::default();
    endless.set(now, Duration::MAX);
    assert!(endless.is_set());
    assert!(!endless.expired(now + Duration::from_secs(1_000_000_000)));
}

// The write-out time of the stop is the timeout of the checked options: 10 s for
// `None` and 0, at least 1 s otherwise. The floor of 1 s is the timeout rule of
// RTKLIB-EX (source, read); RTKLIB-EX has no timeout for 0. The write-out time
// itself is the rule of rtklib2 (KD-SV4 of the module documentation of
// `rtklib2_stream::server`).
#[test]
fn write_out_time_is_the_timeout_of_the_options() {
    let second = Duration::from_secs(1);
    for (timeout, expected) in [
        (None, 10 * second),
        (Some(Duration::ZERO), 10 * second),
        (Some(second / 2), second),
        (Some(3 * second), 3 * second),
    ] {
        let (input, _) = test_stream();
        let (output, _) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.timeout = timeout;
        let server = start_plain(config, input, vec![output]);
        assert_eq!(server.write_out_time, expected, "{timeout:?}");
        let _ = server.stop();
    }
}

#[test]
fn log_count_must_match_the_configuration() {
    let (input, _) = test_stream();
    let (out1, _) = test_stream();
    let (out2, _) = test_stream();
    let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    let outputs = vec![boxed(out1), boxed(out2)];
    let error = match StreamServer::start_streams(config, boxed(input), outputs, vec![None, None]) {
        Ok(_) => panic!("start must fail"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        Error::StreamCount {
            expected: 3,
            given: 2
        }
    ));
}

#[test]
fn stream_counts_must_match_the_configuration() {
    let (input, _) = test_stream();
    let (output, _) = test_stream();
    let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    let error = match StreamServer::start_streams(
        config,
        boxed(input),
        vec![boxed(output)],
        vec![None, None, None],
    ) {
        Ok(_) => panic!("start must fail"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        Error::StreamCount {
            expected: 2,
            given: 1
        }
    ));
}

/// Starts a server with no logs on test streams.
fn start_plain(config: ServerConfig, input: TestStream, outputs: Vec<TestStream>) -> StreamServer {
    let logs = (0..=outputs.len()).map(|_| None).collect();
    let outputs = outputs.into_iter().map(boxed).collect();
    StreamServer::start_streams(config, boxed(input), outputs, logs).expect("start")
}

// The part that a stream does not take is added to `dropped` (the doc of
// `StreamStatus::dropped`); RTKLIB-EX has no such count.
#[test]
fn bytes_that_a_stream_does_not_take_are_dropped() {
    // Three blocks of 1000 bytes. A stream that takes none drops 3000; one that
    // takes half of each block drops 1500. The other output gets every byte.
    for (take, dropped) in [(Take::Nothing, 3000), (Take::Half, 1500)] {
        let (input, input_probe) = test_stream();
        let (mut slow, _) = test_stream();
        slow.take = take;
        let (full, full_probe) = test_stream();
        for _ in 0..3 {
            input_probe.give(&[1u8; 1000]);
        }
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        let server = start_plain(config, input, vec![slow, full]);
        wait_until("every byte", || full_probe.written_len() == 3000);
        wait_until("dropped", || server.status().streams[1].dropped == dropped);
        let status = server.stop();
        assert_eq!(status.streams[1].bytes_written, 3000 - dropped);
        assert_eq!(status.streams[2].dropped, 0);
        assert_eq!(status.streams[2].bytes_written, 3000);
        assert_sums(&status, None);
    }
}

// Known difference KD-S7 of `crate::stream`: after `Err` the worker makes no more
// calls to the stream (a test stream stands for a failed serial port); RTKLIB-EX
// uses the serial device again in each cycle.
#[test]
fn failed_stream_is_not_called_again() {
    let (input, input_probe) = test_stream();
    let (mut failing, failing_probe) = test_stream();
    failing.fail_write = true;
    input_probe.give(&[1u8; 1000]);
    let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![failing]);
    wait_until("state Error", || {
        server.status().streams[1].state == StreamState::Error
    });
    input_probe.give(&[2u8; 1000]);
    wait_until("dropped", || server.status().streams[1].dropped == 2000);
    let status = server.stop();
    let message = status.streams[1].message.clone().unwrap_or_default();
    assert!(message.contains("test failure"), "message: {message}");
    assert_eq!(failing_probe.write_calls.load(Ordering::SeqCst), 1);
    assert_sums(&status, None);
}

// With empty queues `stop` does not wait for the write-out time. The bound is a
// third of that time: wide for a loaded runner, and a stop that waits fails it.
#[test]
fn stop_returns_and_drops_every_stream() {
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let (log, log_probe) = test_stream();
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    let logs = vec![Some(boxed(log)), None];
    let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
        .expect("start");
    let start = Instant::now();
    let _ = server.stop();
    assert!(start.elapsed() < WRITE_OUT_ROOM / 3);
    for probe in [input_probe, output_probe, log_probe] {
        assert!(probe.dropped.load(Ordering::SeqCst));
    }
}

#[test]
fn read_back_only_when_connected_and_in_blocks_of_1024() {
    // RTKLIB-EX reads an output back only when its state is 2 or more, into a
    // buffer of 1024 bytes (source, read).
    let (input, input_probe) = test_stream();
    let (mut waiting, waiting_probe) = test_stream();
    waiting.state = StreamState::Waiting;
    let (connected, connected_probe) = test_stream();
    let (waiting_log, waiting_log_probe) = test_stream();
    let (connected_log, connected_log_probe) = test_stream();
    waiting_probe.give(&[1u8; 500]);
    connected_probe.give(&[2u8; 3000]);
    let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    let logs = vec![None, Some(boxed(waiting_log)), Some(boxed(connected_log))];
    let outputs = vec![boxed(waiting), boxed(connected)];
    let server = StreamServer::start_streams(config, boxed(input), outputs, logs).expect("start");
    // The second block is written after the first read back check of the worker.
    input_probe.give(&[3u8; 10]);
    wait_until("first block", || waiting_probe.written_len() == 10);
    input_probe.give(&[3u8; 10]);
    wait_until("second block", || waiting_probe.written_len() == 20);
    wait_until("read back", || connected_log_probe.written_len() == 3000);
    let status = server.stop();
    assert_sums(&status, None);
    assert_eq!(waiting_probe.read_calls.load(Ordering::SeqCst), 0);
    assert!(waiting_log_probe.written().is_empty());
    let sizes = connected_probe.read_sizes.lock().unwrap().clone();
    assert!(!sizes.is_empty() && sizes.iter().all(|size| *size == 1024));
}

#[test]
fn input_buffer_is_at_least_4096_bytes() {
    // RTKLIB-EX source, read: the start of the server and the option setter.
    for (buffer_size, expected) in [(Some(100), 4096), (None, 32_768)] {
        let (input, input_probe) = test_stream();
        let (output, _) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        if let Some(size) = buffer_size {
            config.options.buffer_size = size;
        }
        let server = start_plain(config, input, vec![output]);
        wait_until("reads", || {
            input_probe.read_calls.load(Ordering::SeqCst) >= 2
        });
        let _ = server.stop();
        let sizes = input_probe.read_sizes.lock().unwrap().clone();
        assert!(sizes.iter().all(|size| *size == expected), "{sizes:?}");
    }
}

#[test]
fn slow_output_stops_no_other_stream_but_delays_stop() {
    // Output 1 waits in `write` on a gate. Output 2 still gets every byte of 200
    // blocks, and output 1 drops the blocks that find its queue full. `stop` waits
    // for the call of output 1 and then writes the blocks of its queue.
    const BLOCKS: usize = 200;
    const BLOCK: usize = 100;
    const BATCH: usize = 32;
    let (input, input_probe) = test_stream();
    let (mut slow, slow_probe) = test_stream();
    let gate = Gate::closed();
    slow.gate = Some((1, Arc::clone(&gate)));
    let (fast, fast_probe) = test_stream();
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    let server = start_plain(config, input, vec![slow, fast]);
    // Batches that fit in a queue, so that output 2 never drops a block.
    for sent in (0..BLOCKS).step_by(BATCH) {
        let batch = BATCH.min(BLOCKS - sent);
        for _ in 0..batch {
            input_probe.give(&[9u8; BLOCK]);
        }
        wait_until("output 2", || {
            fast_probe.written_len() == (sent + batch) * BLOCK
        });
        // Output 1 holds the first block in its write, so its queue takes 64 more.
        wait_until("write 1 of output 1", || {
            slow_probe.write_calls.load(Ordering::SeqCst) == 1
        });
    }
    wait_until("drops of output 1", || {
        server.status().streams[1].dropped > 0
    });
    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || {
        let status = server.stop();
        flag.store(true, Ordering::SeqCst);
        status
    });
    // `stop` waits for the write of output 1: wait for the flag, then open.
    wait_until("stop flag", || stop_flag.is_set());
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !done.load(Ordering::SeqCst),
        "stop returned during the write"
    );
    gate.open();
    let status = stopper.join().expect("stop thread");
    for probe in [&input_probe, &slow_probe, &fast_probe] {
        assert!(probe.dropped.load(Ordering::SeqCst));
    }
    // Output 1 wrote the block of its first write and the blocks that its queue
    // held; every other block of it is counted as dropped, so the counts of each
    // output add up to the input.
    let read = status.streams[0].bytes_read;
    assert_eq!(read, (BLOCKS * BLOCK) as u64);
    let kept = (QUEUE_BLOCKS + 1) * BLOCK;
    assert_eq!(status.streams[1].bytes_written, kept as u64);
    assert_eq!(slow_probe.written(), vec![9u8; kept]);
    assert_sums(&status, None);
    assert_eq!(status.streams[2].dropped, 0);
}

/// Bytes in a test block.
const TEST_BLOCK: usize = 10;

/// The sums of the status that `stop` gives: `bytes_written + dropped` of each
/// output and of the log of the input is `bytes_read` of the input, of the log of
/// an output `bytes_read` of that output, of the input `bytes_read` of the relay
/// back output (0 with no relay back).
fn assert_sums(status: &ServerStatus, relay_back: Option<usize>) {
    let sum = |stream: &StreamStatus| stream.bytes_written + stream.dropped;
    let input = &status.streams[0];
    for (index, output) in status.streams.iter().enumerate().skip(1) {
        assert_eq!(sum(output), input.bytes_read, "output {index}");
    }
    for (index, log) in status.logs.iter().enumerate() {
        let Some(log) = log else { continue };
        assert_eq!(sum(log), status.streams[index].bytes_read, "log {index}");
    }
    let relayed = relay_back.map_or(0, |number| status.streams[number].bytes_read);
    assert_eq!(sum(input), relayed, "input");
}

/// A block of `TEST_BLOCK` bytes, each byte the index, so that the order shows.
fn block(index: usize) -> Vec<u8> {
    vec![index as u8; TEST_BLOCK]
}

/// The blocks `first` to `last` (included) and the bytes of all of them.
fn blocks(first: usize, last: usize) -> (Vec<Vec<u8>>, Vec<u8>) {
    let list: Vec<Vec<u8>> = (first..=last).map(block).collect();
    let bytes = list.concat();
    (list, bytes)
}

/// Waits until the thread that reads `probe` (the input, or the read back of an
/// output) has taken every block given at `mark` (see `give_all`).
fn wait_took_all(probe: &Probe, mark: usize) {
    wait_until("the thread took all blocks", || {
        probe.empty_reads.load(Ordering::SeqCst) > mark
    });
}

#[test]
fn write_pass_comes_before_read_back_and_is_bounded() {
    // RTKLIB-EX writes every block before the read back (source, read).
    // The first read back call waits on the read gate, the second write waits on
    // the write gate; so one write pass holds `QUEUE_BLOCKS` blocks.
    let (input, input_probe) = test_stream();
    let (mut output, probe) = test_stream();
    let read_gate = Gate::closed();
    let write_gate = Gate::closed();
    output.read_gate = Some(Arc::clone(&read_gate));
    output.gate = Some((2, Arc::clone(&write_gate)));
    *probe.state.lock().unwrap() = Some(StreamState::Waiting);
    let config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    let server = start_plain(config, input, vec![output]);
    input_probe.give(&block(1));
    wait_until("write 1", || probe.write_calls.load(Ordering::SeqCst) == 1);
    *probe.state.lock().unwrap() = Some(StreamState::Connected);
    wait_until("read 1", || probe.read_calls.load(Ordering::SeqCst) == 1);
    let (list, _) = blocks(2, QUEUE_BLOCKS + 1);
    let mark = input_probe.give_all(list);
    wait_took_all(&input_probe, mark);
    read_gate.open();
    wait_until("write 2", || probe.write_calls.load(Ordering::SeqCst) == 2);
    let mark = input_probe.give_all([block(QUEUE_BLOCKS + 2)]);
    wait_took_all(&input_probe, mark);
    write_gate.open();
    let total = (QUEUE_BLOCKS + 2) * TEST_BLOCK;
    let events_len = QUEUE_BLOCKS + 5;
    wait_until("all blocks and reads", || {
        probe.written_len() == total && probe.events().len() >= events_len
    });
    let status = server.stop();
    let expected = format!("wr{}rwr", "w".repeat(QUEUE_BLOCKS));
    assert_eq!(&probe.events()[..events_len], expected);
    let (_, bytes) = blocks(1, QUEUE_BLOCKS + 2);
    assert_eq!(probe.written(), bytes);
    assert_eq!(status.streams[1].dropped, 0);
    assert_sums(&status, None);
}

#[test]
fn file_input_waits_for_a_full_output_queue() {
    // Output 1 waits in its first write. The input fills its queue and then waits
    // for room: no block is dropped (RTKLIB-EX writes each block before the next
    // read; source, read).
    let count = QUEUE_BLOCKS + 8;
    let (input, input_probe) = test_stream();
    let (mut slow, slow_probe) = test_stream();
    let (fast, fast_probe) = test_stream();
    let gate = Gate::closed();
    slow.gate = Some((1, Arc::clone(&gate)));
    let config = config("file://in", &[OUTPUT_TEXT, OUTPUT_TEXT]);
    let server = start_plain(config, input, vec![slow, fast]);
    input_probe.give(&block(1));
    wait_until("write 1", || {
        slow_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let (list, _) = blocks(2, count + 1);
    input_probe.give_all(list);
    let read_before_wait = QUEUE_BLOCKS + 2;
    wait_until("the queue is full", || {
        input_probe.blocks_read.load(Ordering::SeqCst) >= read_before_wait
    });
    assert_eq!(
        input_probe.blocks_read.load(Ordering::SeqCst),
        read_before_wait
    );
    assert_eq!(
        input_probe.to_read.lock().unwrap().len(),
        count - QUEUE_BLOCKS - 1
    );
    gate.open();
    let (_, bytes) = blocks(1, count + 1);
    wait_until("both outputs", || {
        slow_probe.written_len() == bytes.len() && fast_probe.written_len() == bytes.len()
    });
    let status = server.stop();
    assert_eq!(slow_probe.written(), bytes);
    assert_eq!(fast_probe.written(), bytes);
    assert_eq!(status.streams[1].dropped + status.streams[2].dropped, 0);
    assert_eq!(status.streams[0].bytes_read, bytes.len() as u64);
    assert_sums(&status, None);
}

#[test]
fn live_input_drops_for_a_full_output_queue() {
    // A live input does not wait: the blocks after the full queue are dropped for
    // that output only, and the count is exact.
    let count = QUEUE_BLOCKS + 8;
    let (input, input_probe) = test_stream();
    let (mut slow, slow_probe) = test_stream();
    let gate = Gate::closed();
    slow.gate = Some((1, Arc::clone(&gate)));
    let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![slow]);
    input_probe.give(&block(1));
    wait_until("write 1", || {
        slow_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let (list, _) = blocks(2, count + 1);
    let mark = input_probe.give_all(list);
    wait_took_all(&input_probe, mark);
    let dropped = (count - QUEUE_BLOCKS) * TEST_BLOCK;
    assert_eq!(server.status().streams[1].dropped, dropped as u64);
    gate.open();
    let (_, kept) = blocks(1, QUEUE_BLOCKS + 1);
    wait_until("the queued blocks", || {
        slow_probe.written_len() == kept.len()
    });
    let status = server.stop();
    assert_eq!(slow_probe.written(), kept);
    let all = ((count + 1) * TEST_BLOCK) as u64;
    assert_eq!(status.streams[0].bytes_read, all);
    assert_sums(&status, None);
}

/// Gives `blocks` of 1000 bytes, each filled with its index, to the probe.
fn give_big(probe: &Probe, first: usize, last: usize) -> usize {
    probe.give_all((first..=last).map(|index| vec![index as u8; 1000]))
}

#[test]
fn relay_back_blocks_left_at_stop_are_written() {
    // The input waits in its first relay write. The stop flag is set, then the
    // gate opens: the two other relay blocks are written in the write-out of the
    // stop (RTKLIB-EX writes read back bytes to the input at once; source, read).
    let (mut input, input_probe) = test_stream();
    let gate = Gate::closed();
    input.gate = Some((1, Arc::clone(&gate)));
    let (output1, _) = test_stream();
    let (output2, output2_probe) = test_stream();
    give_big(&output2_probe, 1, 3);
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    config.relay_back = Some(2);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    let server = start_plain(config, input, vec![output1, output2]);
    wait_until("read back", || {
        output2_probe.empty_reads.load(Ordering::SeqCst) >= 1
    });
    wait_until("relay write", || {
        input_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || stop_flag.is_set());
    gate.open();
    let status = stopper.join().expect("stop thread");
    assert_eq!(input_probe.write_calls.load(Ordering::SeqCst), 3);
    let relayed: Vec<u8> = (1..=3u8).flat_map(|index| vec![index; 1000]).collect();
    assert_eq!(input_probe.written(), relayed);
    assert_eq!(status.streams[0].bytes_written, 3000);
    assert_eq!(status.streams[0].dropped, 0);
    assert_eq!(status.streams[2].bytes_read, 3000);
    assert_sums(&status, Some(2));
}

#[test]
fn log_state_follows_the_stream_with_no_data() {
    // A log thread that gets no block publishes its state at each cycle.
    let (input, _) = test_stream();
    let (output, _) = test_stream();
    let (log, log_probe) = test_stream();
    *log_probe.state.lock().unwrap() = Some(StreamState::Active);
    let logs = vec![Some(boxed(log)), None];
    let config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
        .expect("start");
    let log_state = || server.status().logs[0].as_ref().map(|log| log.state);
    wait_until("Active", || log_state() == Some(StreamState::Active));
    *log_probe.state.lock().unwrap() = Some(StreamState::Connected);
    wait_until("Connected", || log_state() == Some(StreamState::Connected));
    let _ = server.stop();
}

#[test]
fn panic_in_write_ends_the_calls_of_that_stream_only() {
    let (input, input_probe) = test_stream();
    let (mut panicking, panicking_probe) = test_stream();
    panicking.panic_from = Some(1);
    let (fine, fine_probe) = test_stream();
    give_big(&input_probe, 1, 1);
    let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    let server = start_plain(config, input, vec![panicking, fine]);
    wait_until("panic status", || {
        let status = server.status();
        status.streams[1].state == StreamState::Error
            && status.streams[1].message.as_deref() == Some("thread panicked")
    });
    give_big(&input_probe, 2, 3);
    wait_until("later blocks", || {
        server.status().streams[1].dropped == 2000 && fine_probe.written_len() == 3000
    });
    let status = server.stop();
    for probe in [&input_probe, &panicking_probe, &fine_probe] {
        assert!(probe.dropped.load(Ordering::SeqCst));
    }
    // The block of the write that panicked is in no count.
    assert_eq!(status.streams[0].bytes_read, 3000);
    assert_eq!(
        status.streams[1].bytes_written + status.streams[1].dropped,
        2000
    );
    assert_eq!(
        status.streams[2].bytes_written + status.streams[2].dropped,
        3000
    );
}

// The write-out time ends while output 1 waits in its first write: the blocks that
// still wait in its queue are not written, and their length is in `dropped`
// (KD-SV4 of `crate::server`; RTKLIB-EX has no queue). The least write-out time is
// 1 s (RTKLIB-EX rule, source read).
#[test]
fn blocks_left_when_the_write_out_time_ends_are_dropped() {
    let (input, input_probe) = test_stream();
    let (mut slow, slow_probe) = test_stream();
    let gate = Gate::closed();
    slow.gate = Some((1, Arc::clone(&gate)));
    let limit = Duration::from_secs(1);
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.timeout = Some(limit);
    let server = start_plain(config, input, vec![slow]);
    input_probe.give(&block(1));
    wait_until("write 1", || {
        slow_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let (list, _) = blocks(2, 9);
    let mark = input_probe.give_all(list);
    wait_took_all(&input_probe, mark);
    let signal = Arc::clone(&server.stop);
    let before = Instant::now();
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || signal.is_set());
    let seen = Instant::now();
    let end = signal.end.get().copied().flatten().expect("an end");
    // `stop` sets its end between `before` and `seen`, one write-out time on.
    assert!(before + limit <= end && end <= seen + limit);
    // Sleep to the end: a sleep is never shorter, so the end has passed after it.
    while Instant::now() < end {
        std::thread::sleep(end.saturating_duration_since(Instant::now()));
    }
    gate.open();
    let status = stopper.join().expect("stop thread");
    assert_eq!(slow_probe.write_calls.load(Ordering::SeqCst), 1);
    assert_eq!(slow_probe.written(), block(1));
    assert_eq!(status.streams[1].bytes_written, TEST_BLOCK as u64);
    assert_eq!(status.streams[1].dropped, (8 * TEST_BLOCK) as u64);
    assert_sums(&status, None);
}

// RTKLIB-EX writes each block to the log at once (source, read), so
// no block of a log waits at its stop: the write-out gives each log every block.
#[test]
fn logs_are_written_out_at_the_stop() {
    let gate = Gate::closed();
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let (mut input_log, input_log_probe) = test_stream();
    input_log.gate = Some((1, Arc::clone(&gate)));
    let (mut output_log, output_log_probe) = test_stream();
    output_log.gate = Some((1, Arc::clone(&gate)));
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    let logs = vec![Some(boxed(input_log)), Some(boxed(output_log))];
    let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
        .expect("start");
    input_probe.give(&block(1));
    output_probe.give(&block(11));
    wait_until("first log writes", || {
        input_log_probe.write_calls.load(Ordering::SeqCst) == 1
            && output_log_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let (list, _) = blocks(2, 5);
    let mark = input_probe.give_all(list);
    wait_took_all(&input_probe, mark);
    let (list, _) = blocks(12, 15);
    let mark = output_probe.give_all(list);
    wait_took_all(&output_probe, mark);
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || stop_flag.is_set());
    gate.open();
    let status = stopper.join().expect("stop thread");
    assert_eq!(input_log_probe.written(), blocks(1, 5).1);
    assert_eq!(output_log_probe.written(), blocks(11, 15).1);
    for log in status.logs.iter().flatten() {
        assert_eq!(log.dropped, 0);
    }
    assert_sums(&status, None);
}

// A panic of a stream in the write-out sets the state `Error` and the message
// `thread panicked`; the block of the write that panicked is in no count.
#[test]
fn panic_in_the_write_out_gives_the_panic_status() {
    let (input, input_probe) = test_stream();
    let (mut panicking, panicking_probe) = test_stream();
    let gate = Gate::closed();
    panicking.gate = Some((1, Arc::clone(&gate)));
    panicking.panic_from = Some(QUEUE_BLOCKS + 1);
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    let server = start_plain(config, input, vec![panicking]);
    input_probe.give(&block(1));
    wait_until("write 1", || {
        panicking_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let (list, _) = blocks(2, QUEUE_BLOCKS + 1);
    let mark = input_probe.give_all(list);
    wait_took_all(&input_probe, mark);
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || stop_flag.is_set());
    gate.open();
    let status = stopper.join().expect("stop thread");
    // The pass writes 64 blocks (calls 1 to 64); call 65 is in the write-out.
    let output = &status.streams[1];
    assert_eq!(output.state, StreamState::Error);
    assert_eq!(output.message.as_deref(), Some("thread panicked"));
    assert_eq!(output.bytes_written, (QUEUE_BLOCKS * TEST_BLOCK) as u64);
    assert_eq!(output.dropped, 0);
    assert_eq!(
        status.streams[0].bytes_read,
        ((QUEUE_BLOCKS + 1) * TEST_BLOCK) as u64
    );
    assert!(panicking_probe.dropped.load(Ordering::SeqCst));
}

#[test]
fn status_does_not_wait_for_a_stream_that_waits_in_message() {
    let (input, _) = test_stream();
    let (output, probe) = test_stream();
    let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![output]);
    probe.message_hold.store(true, Ordering::SeqCst);
    wait_until("a wait in message", || {
        probe.message_waits.load(Ordering::SeqCst) >= 1
    });
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _ = server.status();
            done.store(true, Ordering::SeqCst);
        });
        wait_until("status", || done.load(Ordering::SeqCst));
    });
    probe.message_hold.store(false, Ordering::SeqCst);
    let _ = server.stop();
}

#[test]
fn panic_in_state_after_the_stop_gives_the_panic_status() {
    // The input and output 1 wait in `message` while the stop flag is set. Then
    // `state` panics: in each thread the next `state` call is the last status call
    // after its loop, and the status still gets the state `Error` and the message
    // `thread panicked`.
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![output]);
    for probe in [&input_probe, &output_probe] {
        probe.message_hold.store(true, Ordering::SeqCst);
    }
    wait_until("waits in message", || {
        input_probe.message_waits.load(Ordering::SeqCst) >= 1
            && output_probe.message_waits.load(Ordering::SeqCst) >= 1
    });
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || stop_flag.is_set());
    for probe in [&input_probe, &output_probe] {
        probe.panic_state.store(true, Ordering::SeqCst);
        probe.message_hold.store(false, Ordering::SeqCst);
    }
    let status = stopper.join().expect("stop thread");
    for stream in &status.streams {
        assert_eq!(stream.state, StreamState::Error);
        assert_eq!(stream.message.as_deref(), Some("thread panicked"));
    }
}

#[test]
fn blocks_read_at_the_stop_are_counted() {
    // The input and the read back of output 1 wait in `read` on one gate, each
    // with two blocks to give. The stop flag is set, then the gate opens: each
    // read gives a block after the stop, and no thread reads again. A block that a
    // thread reads after the stop is not written (KD-SV4 of `crate::server`), and
    // it is in the counts of every stream that it goes to. RTKLIB-EX does not
    // write an input block that it reads after the stop either (source, read).
    let gate = Gate::closed();
    let (mut input, input_probe) = test_stream();
    input.read_gate = Some(Arc::clone(&gate));
    let (mut output, output_probe) = test_stream();
    output.read_gate = Some(Arc::clone(&gate));
    let (input_log, input_log_probe) = test_stream();
    let (output_log, output_log_probe) = test_stream();
    input_probe.give(&block(1));
    input_probe.give(&block(3));
    output_probe.give(&block(2));
    output_probe.give(&block(4));
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.relay_back = Some(1);
    let logs = vec![Some(boxed(input_log)), Some(boxed(output_log))];
    let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
        .expect("start");
    wait_until("reads at the gate", || {
        input_probe.read_calls.load(Ordering::SeqCst) == 1
            && output_probe.read_calls.load(Ordering::SeqCst) == 1
    });
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || stop_flag.is_set());
    gate.open();
    let status = stopper.join().expect("stop thread");
    assert_eq!(status.streams[0].bytes_read, TEST_BLOCK as u64);
    assert_eq!(status.streams[1].bytes_read, TEST_BLOCK as u64);
    assert_eq!(input_probe.to_read.lock().unwrap().len(), 1);
    assert_eq!(output_probe.to_read.lock().unwrap().len(), 1);
    for probe in [
        &input_probe,
        &output_probe,
        &input_log_probe,
        &output_log_probe,
    ] {
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
    }
    assert_sums(&status, Some(1));
}

#[test]
fn blocks_read_before_the_stop_are_written() {
    // The input and the read back of output 1 wait in `read` on one gate, each with
    // one block to give. The gate opens while `message` waits: each thread has read
    // its block and waits there, before its status shows the count. The stop flag is
    // set in that wait; a stop after the count is shown comes later still. Every
    // stream that the blocks go to writes them, and the converted output takes the
    // block of the input (KD-SV4 of `crate::server`).
    let gate = Gate::closed();
    let (mut input, input_probe) = test_stream();
    input.read_gate = Some(Arc::clone(&gate));
    let (mut output, output_probe) = test_stream();
    output.read_gate = Some(Arc::clone(&gate));
    let (converted, _) = test_stream();
    let (input_log, input_log_probe) = test_stream();
    let (output_log, output_log_probe) = test_stream();
    input_probe.give(&block(1));
    output_probe.give(&block(2));
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    config.relay_back = Some(1);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    config.conversions = vec![None, Some(conversion_settings("1004"))];
    let outputs = vec![boxed(output), boxed(converted)];
    let logs = vec![Some(boxed(input_log)), Some(boxed(output_log)), None];
    let server = StreamServer::start_streams(config, boxed(input), outputs, logs).expect("start");
    let readers = [&input_probe, &output_probe];
    wait_until("reads at the gate", || {
        readers
            .iter()
            .all(|probe| probe.read_calls.load(Ordering::SeqCst) == 1)
    });
    for probe in readers {
        probe.message_hold.store(true, Ordering::SeqCst);
    }
    gate.open();
    wait_until("waits in message", || {
        readers
            .iter()
            .all(|probe| probe.message_waits.load(Ordering::SeqCst) == 1)
    });
    for probe in readers {
        assert_eq!(probe.blocks_read.load(Ordering::SeqCst), 1);
    }
    for stream in &server.status().streams[..2] {
        assert_eq!(stream.bytes_read, 0, "the count is not shown yet");
    }
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || server.stop());
    wait_until("stop flag", || stop_flag.is_set());
    for probe in readers {
        probe.message_hold.store(false, Ordering::SeqCst);
    }
    let status = stopper.join().expect("stop thread");
    let read = TEST_BLOCK as u64;
    assert_eq!(status.streams[0].bytes_read, read);
    assert_eq!(status.streams[1].bytes_read, read);
    // Written and dropped of the input (relay back), output 1 and the two logs.
    let logs = status.logs.iter().flatten();
    let counts: Vec<_> = status.streams[..2]
        .iter()
        .chain(logs)
        .map(|stream| (stream.bytes_written, stream.dropped))
        .collect();
    assert_eq!(counts, [(read, 0); 4]);
    assert_eq!(output_probe.written(), block(1));
    assert_eq!(input_log_probe.written(), block(1));
    assert_eq!(input_probe.written(), block(2));
    assert_eq!(output_log_probe.written(), block(2));
    let conversion = status.streams[2].conversion.as_ref().expect("conversion");
    assert_eq!(conversion.stats.input_bytes, read);
    assert_eq!(conversion.discarded_input_bytes, 0);
}

#[test]
fn file_input_waiting_at_the_stop_writes_every_block() {
    // A file input waits for room in the full queue of output 1, whose first write
    // waits on the gate. The stop flag is set, then the gate opens: the input
    // gives the block that it holds and reads no more. Output 1 writes every block
    // that the input read, as RTKLIB-EX does: it writes each block before it reads
    // the next (source, read).
    let (input, input_probe) = test_stream();
    let (mut slow, slow_probe) = test_stream();
    let gate = Gate::closed();
    slow.gate = Some((1, Arc::clone(&gate)));
    let mut config = config("file://in", &[OUTPUT_TEXT]);
    config.options.timeout = Some(WRITE_OUT_ROOM);
    let server = start_plain(config, input, vec![slow]);
    input_probe.give(&block(1));
    wait_until("write 1", || {
        slow_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let (list, _) = blocks(2, QUEUE_BLOCKS + 3);
    input_probe.give_all(list);
    let read_before_wait = QUEUE_BLOCKS + 2;
    let read = (read_before_wait * TEST_BLOCK) as u64;
    // The count is shown while the input waits; a block that it shows is accepted.
    wait_until("the queue is full", || {
        server.status().streams[0].bytes_read >= read
    });
    let done = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&done);
    let stop_flag = Arc::clone(&server.stop);
    let stopper = std::thread::spawn(move || {
        let status = server.stop();
        flag.store(true, Ordering::SeqCst);
        status
    });
    wait_until("stop flag", || stop_flag.is_set());
    gate.open();
    wait_until("stop returned", || done.load(Ordering::SeqCst));
    let status = stopper.join().expect("stop thread");
    assert_eq!(
        input_probe.blocks_read.load(Ordering::SeqCst),
        read_before_wait
    );
    assert_eq!(input_probe.to_read.lock().unwrap().len(), 1);
    assert_eq!(
        slow_probe.write_calls.load(Ordering::SeqCst),
        read_before_wait
    );
    assert_eq!(slow_probe.written(), blocks(1, read_before_wait).1);
    assert_eq!(status.streams[0].bytes_read, read);
    assert_eq!(status.streams[1].bytes_written, read);
    assert_sums(&status, None);
}

#[test]
fn read_back_drops_for_full_queues_whatever_the_input() {
    // A file input. The log of output 1 and the relay back write of the input wait
    // on gates in their first write. Output 1 then reads back 8 blocks more than a
    // queue holds: the queue of the log and the relay back queue each drop those 8
    // blocks, and the output thread does not wait. RTKLIB-EX writes read back
    // bytes at once (source, read).
    let (mut input, input_probe) = test_stream();
    let relay_gate = Gate::closed();
    input.gate = Some((1, Arc::clone(&relay_gate)));
    let (output, output_probe) = test_stream();
    let (mut log, log_probe) = test_stream();
    let log_gate = Gate::closed();
    log.gate = Some((1, Arc::clone(&log_gate)));
    let mut config = config("file://in", &[OUTPUT_TEXT]);
    config.relay_back = Some(1);
    let logs = vec![None, Some(boxed(log))];
    let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
        .expect("start");
    output_probe.give(&block(1));
    wait_until("first writes", || {
        log_probe.write_calls.load(Ordering::SeqCst) == 1
            && input_probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let extra = 8;
    let (list, _) = blocks(2, QUEUE_BLOCKS + extra + 1);
    let mark = output_probe.give_all(list);
    wait_took_all(&output_probe, mark);
    let dropped = (extra * TEST_BLOCK) as u64;
    let status = server.status();
    assert_eq!(
        status.logs[1].as_ref().map(|log| log.dropped),
        Some(dropped)
    );
    assert_eq!(status.streams[0].dropped, dropped);
    log_gate.open();
    relay_gate.open();
    let status = server.stop();
    assert_sums(&status, Some(1));
}

// C run f1 (`commands.txt` section 21): the write of 0 bytes at the start is the
// first record of a time tag file, at position 0. Then come the 8 reads of 32768
// bytes of the log (the buffer of `str2str`): 9 records.
#[test]
fn start_write_gives_the_tag_records_of_c_run_f1() {
    use rtklib2_formats::timetag::{PositionSize, decode_record};
    let dir = fresh("start-write-f1");
    let log_path = stream_testdata("ubx_20080526.ubx");
    let log = std::fs::read(&log_path).expect("log");
    let input = log_path.to_str().expect("path text");
    let (out4, out8) = (text(&dir, "out4.ubx::T"), text(&dir, "out8.ubx::T::P=8"));
    let server = StreamServer::start(config(input, &[&out4, &out8])).expect("start");
    wait_until("the log is read and written", || {
        let status = server.status();
        status.streams[0].message.as_deref() == Some("end of file")
            && status.streams[1..]
                .iter()
                .all(|s| s.bytes_written == 262_144)
    });
    let _ = server.stop();
    let positions = [
        0, 32768, 65536, 98304, 131072, 163840, 196608, 229376, 262144,
    ];
    for (name, size, len) in [
        ("out4.ubx", PositionSize::Four, 148),
        ("out8.ubx", PositionSize::Eight, 184),
    ] {
        assert_eq!(std::fs::read(dir.0.join(name)).unwrap(), log, "{name}");
        let tag = std::fs::read(dir.0.join(format!("{name}.tag"))).unwrap();
        assert_eq!(tag.len(), len, "{name}");
        let found: Vec<u64> = tag[ENCODED_HEADER_LEN..]
            .chunks(size.record_len())
            .map(|bytes| decode_record(bytes, size).expect("record").position)
            .collect();
        assert_eq!(found, positions, "{name}");
    }
}

/// The public log with the option `::T`: the input of the replay tests.
fn replay_input() -> String {
    let log = stream_testdata("ubx_20080526.ubx");
    format!("{}::T", log.to_str().expect("path text"))
}

// RTKLIB-EX takes the start time of the header of the time tag file for the names of
// the outputs (source, read): the run f2 opens `swap_055924.ubx`.
// The clock time of the start gives another name.
#[test]
fn replay_start_names_the_output_by_the_header_time() {
    let utc = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 12.0, 16.0, 0.0, 0.0, 0.0,
    ]))
    .expect("time");
    let dir = fresh("replay-name");
    let output = text(&dir, "o_%h%M%S.ubx");
    let server =
        StreamServer::start(with_clock(config(&replay_input(), &[&output]), utc)).expect("start");
    assert!(dir.0.join("o_055924.ubx").exists());
    assert_eq!(file_count(&dir), 1);
    let _ = server.stop();
}

// The file replay of RTKLIB-EX through the server (source, read): the first read of
// the replay at the tick 0 gives the 992 bytes up to the first record. The wait
// of the start does not move a manual tick. After 250 s the replay is at the end
// of its time tag file and has given the whole log. The message `end of file` is
// known difference KD-S4 of the module documentation of `crate::stream`: RTKLIB-EX
// sets `end`.
#[test]
fn replay_run_relays_the_log() {
    let dir = fresh("replay-run");
    let log = std::fs::read(stream_testdata("ubx_20080526.ubx")).expect("log");
    let clock = Clock::manual(manual_start(), 0);
    let mut config = config(&replay_input(), &[&text(&dir, "out.ubx")]);
    config.options.clock = clock.clone();
    let server = StreamServer::start(config).expect("start");
    let written = || server.status().streams[1].bytes_written;
    wait_until("the first 992 bytes are written", || written() >= 992);
    assert_eq!(written(), 992);
    clock.advance(250_000);
    wait_until("the log is written", || written() == 262_144);
    assert_eq!(
        server.status().streams[0].message.as_deref(),
        Some("end of file")
    );
    let _ = server.stop();
    assert_eq!(std::fs::read(dir.0.join("out.ubx")).expect("output"), log);
}

// A replay with a short or a bad header opens no output (KD-S11 of
// `crate::stream`): the open of the input fails first, with the name of the time
// tag file.
#[test]
fn bad_replay_header_opens_no_output() {
    let dir = fresh("replay-bad");
    copy_replay_files(&dir, "ubx_20080526.ubx", "r.ubx");
    let tag_path = dir.0.join("r.ubx.tag");
    let tag = std::fs::read(&tag_path).expect("tag file");
    let mut changed = tag.clone();
    changed[0] = b'X';
    for bad in [tag[..60].to_vec(), changed] {
        std::fs::write(&tag_path, bad).expect("write the tag file");
        let input = format!("{}::T", text(&dir, "r.ubx"));
        let error = start_error(config(&input, &[&text(&dir, "o_%Y.ubx")]));
        match error {
            Error::Open { path, .. } => assert_eq!(path, text(&dir, "r.ubx.tag")),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(file_count(&dir), 2, "only the input and its tag file");
    }
}

// RTKLIB-EX waits 100 ms after each stream before its first read: `str2str` has
// outputs + 2 streams (source, read). With 2 outputs these are 4 waits of at least
// 100 ms, so at the speed 10 the target tick of the first read is at least 4000,
// and the first record above it is (4650, 4961). In run f3 of C the first read
// came 365 to 465 ms after the open. The bounds are lower only: a sleep is never
// shorter than asked.
#[test]
fn replay_first_read_comes_after_the_start_waits() {
    use rtklib2_formats::timetag::{PositionSize, decode_record};
    let dir = fresh("replay-waits");
    let input = format!("{}::x10", replay_input());
    let (tagged, plain) = (text(&dir, "a.ubx::T"), text(&dir, "b.ubx"));
    let before = Instant::now();
    let server = StreamServer::start(config(&input, &[&tagged, &plain])).expect("start");
    assert!(before.elapsed() >= 4 * START_WAIT);
    let tag_path = dir.0.join("a.ubx.tag");
    let records = ENCODED_HEADER_LEN + 2 * PositionSize::Four.record_len();
    wait_until("two records", || {
        std::fs::metadata(&tag_path).is_ok_and(|meta| meta.len() >= records as u64)
    });
    let _ = server.stop();
    let tag = std::fs::read(&tag_path).expect("tag file");
    let position = |index: usize| {
        let start = ENCODED_HEADER_LEN + index * PositionSize::Four.record_len();
        decode_record(&tag[start..], PositionSize::Four)
            .expect("record")
            .position
    };
    assert_eq!(position(0), 0);
    assert!(position(1) >= 4961, "{}", position(1));
}

// RTKLIB-EX source, read: the start write is the first write of the file, so the
// first data, 5 s later and in the next step of 3.6 s, makes the swap:
// `s_0000.ubx` stays empty and `s_0005.ubx` has the data.
#[test]
fn start_write_starts_the_swap_check() {
    let dir = fresh("start-write-swap");
    let start = Time::from_parts(1_211_781_600, 0.0).expect("time");
    let clock = Clock::manual(start.gps_to_utc(), 0);
    let options = StreamOptions {
        clock: clock.clone(),
        swap_margin: Duration::ZERO,
        ..StreamOptions::default()
    };
    let output_text = text(&dir, "s_%M%S.ubx::S=0.001");
    let (output_path, _) = parse_stream(&output_text, Direction::Output).expect("path");
    let output =
        crate::stream::open_stream(&output_path, Direction::Output, &options).expect("open");
    let (input, input_probe) = test_stream();
    let config = config(INPUT_TEXT, &[&output_text]);
    let server = StreamServer::start_streams(config, boxed(input), vec![output], vec![None, None])
        .expect("start");
    clock.advance(5000);
    input_probe.give(&[1, 2, 3]);
    wait_until("the data is written", || {
        server.status().streams[1].bytes_written == 3
    });
    let _ = server.stop();
    assert_eq!(std::fs::read(dir.0.join("s_0000.ubx")).unwrap(), b"");
    assert_eq!(std::fs::read(dir.0.join("s_0005.ubx")).unwrap(), [1, 2, 3]);
    assert_eq!(file_count(&dir), 2);
}

// RTKLIB-EX writes the start bytes to the output streams, not to a log (source,
// read). Port writes to file and UDP client outputs; TCP input/output and logs get
// none (the log time tag file has no record).
#[test]
fn start_write_skips_logs_and_other_kinds() {
    let dir = fresh("start-write-skip");
    let log_text = text(&dir, "l.ubx::T");
    let (log_path, _) = parse_stream(&log_text, Direction::Output).expect("path");
    let log = crate::stream::open_stream(&log_path, Direction::Output, &StreamOptions::default())
        .expect("open the log");
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.outputs[0].log = Some(path(&log_text));
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let logs = vec![None, Some(log)];
    let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
        .expect("start");
    let _ = server.stop();
    assert_eq!(output_probe.write_calls.load(Ordering::SeqCst), 0);
    assert_eq!(input_probe.write_calls.load(Ordering::SeqCst), 0);
    let tag = std::fs::read(dir.0.join("l.ubx.tag")).unwrap();
    assert_eq!(tag.len(), ENCODED_HEADER_LEN);
}

#[derive(Default)]
struct UdpProbe {
    accepted: Mutex<Vec<Vec<u8>>>,
    attempts: AtomicUsize,
    budgets: AtomicUsize,
}

/// Scripted socket uses production UDP transaction; only clock and I/O differ.
struct ScriptedUdp {
    output: crate::udp::test_support::Output,
    probe: Arc<UdpProbe>,
    expire: VecDeque<bool>,
    transient_error: fn() -> std::io::Error,
    stop_on_send: Option<Arc<StopSignal>>,
}

impl ByteStream for ScriptedUdp {
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        let expire = self.expire.pop_front().expect("extra UDP packet budget");
        self.probe.budgets.fetch_add(1, Ordering::SeqCst);
        let now = std::cell::Cell::new(Instant::now());
        let deadline = now.get() + Duration::from_millis(25);
        self.output.write_before(
            bytes,
            deadline,
            |payload| {
                assert!(now.get() < deadline, "UDP attempt after original deadline");
                assert_eq!(payload, bytes);
                self.probe.attempts.fetch_add(1, Ordering::SeqCst);
                if let Some(stop) = &self.stop_on_send {
                    stop.set(Instant::now(), Duration::ZERO);
                }
                if expire {
                    Err((self.transient_error)())
                } else {
                    self.probe.accepted.lock().unwrap().push(payload.to_vec());
                    Ok(payload.len())
                }
            },
            || now.get(),
            |pause| {
                assert!(pause <= deadline.saturating_duration_since(now.get()));
                now.set(now.get() + pause);
            },
        )
    }

    fn state(&self) -> StreamState {
        self.output.state()
    }
    fn message(&self) -> Option<String> {
        self.output.message()
    }
}

fn scripted_udp(expire: impl IntoIterator<Item = bool>) -> (ScriptedUdp, Arc<UdpProbe>) {
    let probe = Arc::new(UdpProbe::default());
    (
        ScriptedUdp {
            output: crate::udp::test_support::Output::default(),
            probe: Arc::clone(&probe),
            expire: expire.into_iter().collect(),
            transient_error: || std::io::ErrorKind::WouldBlock.into(),
            stop_on_send: None,
        },
        probe,
    )
}

// Packet expiry loses one whole block, including with a file-input queue.
// Checks known difference KD-UDP3 of `rtklib2_stream::udp`: rule of rtklib2.
#[test]
fn udp_timeout_worker_counts_once_and_continues() {
    check_udp_timeout_worker(|| std::io::ErrorKind::WouldBlock.into());
}

// Checks known difference KD-UDP3 of `rtklib2_stream::udp`: rule of rtklib2.
#[cfg(target_vendor = "apple")]
#[test]
fn udp_apple_enobufs_worker_counts_once_and_continues() {
    check_udp_timeout_worker(|| {
        std::io::Error::from_raw_os_error(rustix::io::Errno::NOBUFS.raw_os_error())
    });
}

fn check_udp_timeout_worker(transient_error: fn() -> std::io::Error) {
    let a = b"lost A";
    let b = b"accepted second B";
    let (input, input_probe) = test_stream();
    let (mut output, probe) = scripted_udp([false, true, false]);
    output.transient_error = transient_error;
    let output_path = parse_stream("udpcli://127.0.0.1:9", Direction::Output)
        .unwrap()
        .0;
    let mut config = ServerConfig::new(spec("file://input"), vec![StreamSpec::new(output_path)]);
    config.options.timeout = Some(Duration::from_secs(1));
    let server = StreamServer::start_streams(
        config,
        boxed(input),
        vec![Box::new(output)],
        vec![None, None],
    )
    .unwrap();
    input_probe.give(a);
    wait_until("A accounted", || {
        let status = server.status();
        status.streams[1].bytes_written + status.streams[1].dropped == a.len() as u64
    });
    let after_a = server.status();
    assert_eq!(after_a.streams[1].bytes_written, 0);
    assert_eq!(after_a.streams[1].dropped, a.len() as u64);
    input_probe.give(b);
    wait_until("both blocks accounted", || {
        let status = server.status();
        status.streams[1].bytes_written + status.streams[1].dropped == (a.len() + b.len()) as u64
    });
    let status = server.stop();
    assert_eq!(status.streams[0].bytes_read, (a.len() + b.len()) as u64);
    assert_eq!(status.streams[1].bytes_written, b.len() as u64);
    assert_eq!(status.streams[1].dropped, a.len() as u64);
    assert_ne!(after_a.streams[1].state, StreamState::Error);
    assert_eq!(after_a.streams[1].message.as_deref(), Some("write timeout"));
    assert_ne!(status.streams[1].state, StreamState::Error);
    assert_eq!(status.streams[1].message, None);
    assert_eq!(*probe.accepted.lock().unwrap(), [Vec::new(), b.to_vec()]);
    assert_eq!(probe.budgets.load(Ordering::SeqCst), 3);
    assert_sums(&status, None);
}

#[test]
fn udp_timeout_stop_transfer_counts_once() {
    let stop = Arc::new(StopSignal::default());
    let (mut output, probe) = scripted_udp([true]);
    output.stop_on_send = Some(Arc::clone(&stop));
    let mut worker = Worker::new(
        Box::new(output),
        Duration::from_secs(1),
        Arc::clone(&stop),
        false,
    );
    let a: Block = Arc::from(b"in flight".as_slice());
    let b: Block = Arc::from(b"queued later".as_slice());
    worker.deliver(&a);
    assert!(stop.is_set());
    assert!(worker.failed.is_none());
    assert_eq!(probe.attempts.load(Ordering::SeqCst), 3);
    assert_eq!(lock(&worker.status).dropped, a.len() as u64);
    worker.deliver(&b);
    assert_eq!(probe.budgets.load(Ordering::SeqCst), 1);
    assert_eq!(probe.attempts.load(Ordering::SeqCst), 3);
    assert_eq!(lock(&worker.status).bytes_written, 0);
    assert_eq!(lock(&worker.status).dropped, (a.len() + b.len()) as u64);
    assert!(probe.accepted.lock().unwrap().is_empty());
}
struct FakeControlClock {
    time: Instant,
    sleeps: Vec<Duration>,
    stop_after_sleep: Option<Arc<StopSignal>>,
}
impl FakeControlClock {
    fn new(time: Instant) -> Self {
        Self {
            time,
            sleeps: Vec::new(),
            stop_after_sleep: None,
        }
    }
}
impl ControlClock for FakeControlClock {
    fn now(&self) -> Instant {
        self.time
    }
    fn sleep(&mut self, duration: Duration) {
        self.time += duration;
        self.sleeps.push(duration);
        if let Some(stop) = &self.stop_after_sleep {
            stop.set(self.time, Duration::from_secs(10));
        }
    }
}

#[test]
fn command_control_deadlines_and_poll_with_fake_time() {
    let now = Instant::now();
    for (timeout, limit) in [
        (None, 10000),
        (Some(Duration::ZERO), 10000),
        (Some(Duration::from_millis(500)), 1000),
        (Some(Duration::from_secs(3)), 3000),
    ] {
        let options = StreamOptions {
            timeout,
            ..StreamOptions::default()
        }
        .checked();
        let actions = [
            Command::Wait(Duration::MAX),
            Command::Baudrate(9600),
            Command::Text("X".into()),
        ];
        let end = command_deadline(now, options.wait_limit(), &actions).unwrap();
        assert_eq!(end.duration_since(now), Duration::from_millis(limit + 3500));
    }
    assert!(command_deadline(now, Duration::MAX, &[]).is_err());
    let mut clock = FakeControlClock::new(now);
    control_wait(&mut clock, Duration::from_millis(25), ms(now, 30), || false).unwrap();
    assert_eq!(
        clock.sleeps,
        [
            Duration::from_millis(10),
            Duration::from_millis(10),
            Duration::from_millis(5)
        ]
    );
    assert!(control_wait(&mut clock, Duration::from_millis(20), ms(now, 30), || false).is_err());
    assert_eq!(clock.now(), ms(now, 30));
    assert!(control_remaining(now, ms(now, 30), true).is_err());
    assert!(control_remaining(ms(now, 30), ms(now, 30), false).is_err());
    let stop = Arc::new(StopSignal::default());
    let mut clock = FakeControlClock::new(now);
    clock.stop_after_sleep = Some(Arc::clone(&stop));
    assert!(
        control_wait(&mut clock, Duration::from_secs(3), ms(now, 4000), || stop
            .is_set())
        .is_err()
    );
    assert_eq!(clock.now(), ms(now, 10));
    assert!(!stop.expired(ms(now, 9999)));
    assert!(stop.expired(ms(now, 10010)));
}

fn command_queue(capacity: usize) -> (Queue, Receiver<Work>, Worker) {
    let (stream, _) = test_stream();
    let worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
    let (sender, receiver) = sync_channel(capacity);
    let queue = Queue {
        sender,
        status: Arc::new(Mutex::new(status(None))),
        wait: false,
        plan: CommandFile::default(),
    };
    (queue, receiver, worker)
}

#[test]
fn command_enqueue_expiry_and_disconnection_count_once() {
    for disconnected in [false, true] {
        let (queue, receiver, mut input) = command_queue(1);
        input.command_limit = Duration::from_millis(25);
        let receiver = if disconnected {
            drop(receiver);
            None
        } else {
            queue
                .sender
                .send(Work::Data(Arc::from(&b"DATA"[..])))
                .unwrap_or_else(|_| panic!("queue"));
            Some(receiver)
        };
        let now = Instant::now();
        let mut clock = FakeControlClock::new(now);
        queue.commands_with(
            vec![Command::Text("STOP".into())],
            &mut input,
            true,
            &mut |_| {},
            &mut clock,
        );
        let status = lock(&queue.status);
        assert_eq!(status.command_bytes_dropped, 6);
        assert_eq!(status.dropped, 0);
        assert!(status.command_error.is_some());
        if !disconnected {
            assert_eq!(clock.now(), ms(now, 25));
        }
        drop(receiver);
    }
}

#[test]
fn command_expired_queued_batch_never_runs_later() {
    let (queue, receiver, mut input) = command_queue(1);
    input.command_limit = Duration::from_millis(20);
    let now = Instant::now();
    queue.commands_with(
        vec![Command::Text("EXPIRED".into())],
        &mut input,
        true,
        &mut |_| {},
        &mut FakeControlClock::new(now),
    );
    let (output, probe) = test_stream();
    let mut output = Worker::new(
        boxed(output),
        WINDOW,
        Arc::new(StopSignal::default()),
        false,
    );
    output.status = Arc::clone(&queue.status);
    output.work(receiver.try_recv().unwrap());
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
    assert_eq!(lock(&queue.status).command_bytes_dropped, 9);
    assert_eq!(lock(&queue.status).command_bytes_written, 0);
}

#[test]
fn command_pending_completion_cancelled_by_stop_without_new_budget() {
    let (queue, receiver, mut input) = command_queue(1);
    let now = Instant::now();
    let mut clock = FakeControlClock::new(now);
    clock.stop_after_sleep = Some(Arc::clone(&input.stop));
    queue.commands_with(
        vec![Command::Wait(Duration::from_secs(3)), Command::Hex(vec![7])],
        &mut input,
        false,
        &mut |_| {},
        &mut clock,
    );
    assert_eq!(clock.now(), ms(now, 10));
    let (output, probe) = test_stream();
    let mut output = Worker::new(boxed(output), WINDOW, Arc::clone(&input.stop), false);
    output.status = Arc::clone(&queue.status);
    output.work(receiver.try_recv().unwrap());
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
    assert_eq!(lock(&queue.status).command_bytes_dropped, 1);
}

#[test]
fn command_failed_panicked_and_short_workers_complete_control() {
    for kind in ["failed", "panic", "short"] {
        let (queue, receiver, mut input) = command_queue(1);
        let (mut output, probe) = test_stream();
        output.fail_write = kind == "failed";
        output.panic_from = (kind == "panic").then_some(1);
        if kind == "short" {
            output.take = Take::Half;
        }
        let mut output = Worker::new(boxed(output), WINDOW, Arc::clone(&input.stop), false);
        output.status = Arc::clone(&queue.status);
        let mut service = |_: &mut Worker| {
            if let Ok(work) = receiver.try_recv() {
                output.work(work);
            }
        };
        queue.commands_with(
            vec![Command::Text("AB".into()), Command::Text("CD".into())],
            &mut input,
            true,
            &mut service,
            &mut FakeControlClock::new(Instant::now()),
        );
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
        let status = lock(&queue.status);
        assert_eq!(
            status.command_bytes_written + status.command_bytes_dropped,
            8
        );
        assert!(status.command_error.is_some());
        assert_eq!(status.bytes_written, 0);
        assert_eq!(status.dropped, 0);
    }
}

#[test]
fn command_configuration_preserves_no_command_extremes() {
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.options.timeout = Some(Duration::MAX);
    assert!(config.check().is_ok());
    config.commands = vec![None];
    assert!(matches!(config.check(), Err(Error::CommandCount { .. })));
    config.options.timeout = None;
    config.commands = vec![
        None,
        Some(command::parse_command_file("START\n@\nSTOP").unwrap()),
    ];
    config.cycle = Duration::from_micros(1);
    assert!(config.check().is_ok());
    config.commands[1]
        .as_mut()
        .unwrap()
        .periodic
        .push((Command::Hex(vec![1]), Duration::from_millis(15)));
    assert!(matches!(config.check(), Err(Error::CommandConfig(_))));
    config.cycle = Duration::from_millis(10);
    assert!(config.check().is_ok());
    assert_eq!(
        due_commands(config.commands[1].as_ref().unwrap(), 0, config.cycle),
        [Command::Hex(vec![1])]
    );
    assert!(due_commands(config.commands[1].as_ref().unwrap(), 1, config.cycle).is_empty());
}

#[test]
fn command_start_stop_preserves_data_and_log_sums() {
    let (input, input_probe) = test_stream();
    let (output, output_probe) = test_stream();
    let (log, log_probe) = test_stream();
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.input.log = Some(path("file://log"));
    config.commands = vec![
        Some(command::parse_command_file("IN\n@\nENDIN").unwrap()),
        Some(command::parse_command_file("OUT\n@\nENDOUT").unwrap()),
    ];
    input_probe.give(b"DATA");
    let server = StreamServer::start_streams(
        config,
        boxed(input),
        vec![boxed(output)],
        vec![Some(boxed(log)), None],
    )
    .unwrap();
    wait_until("data and log", || {
        output_probe.written() == b"OUT\r\nDATA" && log_probe.written() == b"DATA"
    });
    let status = server.stop();
    assert_eq!(input_probe.written(), b"IN\r\nENDIN\r\n");
    assert_eq!(output_probe.written(), b"OUT\r\nDATAENDOUT\r\n");
    assert_eq!(log_probe.written(), b"DATA");
    assert_eq!(status.streams[0].command_bytes_written, 11);
    assert_eq!(status.streams[1].command_bytes_written, 13);
    assert_sums(&status, None);
    for probe in [&input_probe, &output_probe] {
        let events = probe.events.lock().unwrap();
        assert_eq!(&events[..2], "ww");
    }
}

#[test]
fn command_full_fifo_preserves_data_before_stop_and_feedback() {
    let (input, input_probe) = test_stream();
    let (mut output, output_probe) = test_stream();
    let gate = Gate::closed();
    output.gate = Some((1, Arc::clone(&gate)));
    let mut config = config("file://in", &[OUTPUT_TEXT]);
    config.commands = vec![
        None,
        Some(command::parse_command_file("#\n@\nSTOP").unwrap()),
    ];
    let server = start_plain(config, input, vec![output]);
    input_probe.give_all(blocks(1, QUEUE_BLOCKS + 2).0);
    let read = ((QUEUE_BLOCKS + 2) * TEST_BLOCK) as u64;
    wait_until("full output", || {
        server.status().streams[0].bytes_read == read
    });
    let stop = Arc::clone(&server.stop);
    let handle = std::thread::spawn(move || server.stop());
    wait_until("stop requested", || stop.is_set());
    gate.open();
    let status = handle.join().unwrap();
    let mut expected = blocks(1, QUEUE_BLOCKS + 2).1;
    expected.extend_from_slice(b"STOP\r\n");
    assert_eq!(output_probe.written(), expected);
    assert_eq!(status.streams[1].command_bytes_written, 6);
    assert_sums(&status, None);
}
#[test]
fn command_udp_expiry_counts_once_and_later_action_stays_usable() {
    let (output, probe) = scripted_udp([true, false]);
    let mut worker = Worker::new(
        Box::new(output),
        WINDOW,
        Arc::new(StopSignal::default()),
        false,
    );
    execute_local(&mut worker, &[Command::Hex(vec![1, 2, 3])], true);
    assert_eq!(lock(&worker.status).command_bytes_written, 0);
    assert_eq!(lock(&worker.status).command_bytes_dropped, 3);
    assert!(lock(&worker.status).command_error.is_some());
    assert!(worker.failed.is_none());
    execute_local(&mut worker, &[Command::Hex(vec![4, 5])], true);
    assert_eq!(probe.budgets.load(Ordering::SeqCst), 2);
    assert_eq!(*probe.accepted.lock().unwrap(), [vec![4, 5]]);
    let status = lock(&worker.status);
    assert_eq!(status.command_bytes_written, 2);
    assert_eq!(status.command_bytes_dropped, 3);
    assert_eq!(status.bytes_written, 0);
    assert_eq!(status.dropped, 0);
}

#[test]
fn command_data_deadline_stays_at_stop_entry() {
    let (output, probe) = test_stream();
    let stop = Arc::new(StopSignal::default());
    let mut worker = Worker::new(boxed(output), WINDOW, Arc::clone(&stop), false);
    let now = Instant::now();
    stop.set(now, Duration::ZERO);
    execute_local(&mut worker, &[Command::Hex(vec![1])], true);
    worker.deliver(&Arc::from(&b"DATA"[..]));
    assert_eq!(probe.written(), [1]);
    assert_eq!(lock(&worker.status).dropped, 4);
    assert!(stop.expired(now));
}
#[test]
fn command_service_preserves_file_backpressure_and_live_accounting() {
    for file in [true, false] {
        let (mut queue, receiver, mut input) = command_queue(1);
        queue.wait = file;
        queue
            .sender
            .send(Work::Data(Arc::from(&b"QUEUED"[..])))
            .unwrap_or_else(|_| panic!("queue"));
        let (stream, probe) = test_stream();
        probe.give(b"NEW");
        input.stream = boxed(stream);
        let mut buffer = [0; 16];
        command_read(&mut input, std::slice::from_ref(&queue), &None, &mut buffer);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), usize::from(!file));
        assert_eq!(input.counter.read_bytes, if file { 0 } else { 3 });
        assert_eq!(lock(&queue.status).dropped, if file { 0 } else { 3 });
        assert!(matches!(receiver.try_recv(),Ok(Work::Data(bytes)) if &*bytes==b"QUEUED"));
        if file {
            assert_eq!(probe.to_read.lock().unwrap().len(), 1);
        }
    }
}

#[test]
fn command_late_completion_is_error_at_original_budget() {
    let (queue, receiver, mut input) = command_queue(1);
    input.command_limit = Duration::from_millis(20);
    let now = Instant::now();
    let mut service = |_: &mut Worker| {
        if let Ok(Work::Commands(batch, done)) = receiver.try_recv() {
            let end = *batch.end.lock().unwrap();
            done.try_send(end).unwrap();
        }
    };
    queue.commands_with(
        vec![Command::Hex(vec![7])],
        &mut input,
        true,
        &mut service,
        &mut FakeControlClock::new(now),
    );
    assert_eq!(
        lock(&queue.status).command_error.as_deref(),
        Some("command failed: command completed after deadline")
    );
    assert_eq!(lock(&queue.status).dropped, 0);
}
#[test]
fn command_stop_cancels_periodic_wait_before_stop_batch() {
    let (input, _) = test_stream();
    let (output, probe) = test_stream();
    let mut plan = CommandFile::default();
    let period = Duration::from_secs(60);
    plan.periodic = vec![
        (Command::Text("BEFORE".into()), period),
        (Command::Wait(Duration::from_secs(3)), period),
        (Command::Text("LATE".into()), period),
    ];
    plan.stop = vec![Command::Text("STOP".into())];
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.commands = vec![None, Some(plan)];
    let server = start_plain(config, input, vec![output]);
    wait_until("periodic write before wait", || {
        probe.written() == b"BEFORE\r\n"
    });
    let status = server.stop();
    assert_eq!(probe.written(), b"BEFORE\r\nSTOP\r\n");
    assert_eq!(status.streams[1].command_bytes_written, 14);
    assert_eq!(status.streams[1].command_bytes_dropped, 6);
    assert_sums(&status, None);
}

#[test]
fn command_stop_during_native_write_cancels_later_periodic_actions() {
    let (input, _) = test_stream();
    let (mut output, probe) = test_stream();
    let gate = Gate::closed();
    output.gate = Some((1, Arc::clone(&gate)));
    let mut plan = CommandFile::default();
    let period = Duration::from_secs(60);
    plan.periodic = vec![
        (Command::Text("INFLIGHT".into()), period),
        (Command::Text("LATE".into()), period),
    ];
    plan.stop = vec![Command::Text("STOP".into())];
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
    config.commands = vec![None, Some(plan)];
    let server = start_plain(config, input, vec![output]);
    wait_until("periodic native write", || {
        probe.write_calls.load(Ordering::SeqCst) == 1
    });
    let stop = Arc::clone(&server.stop);
    let handle = std::thread::spawn(move || server.stop());
    wait_until("stop requested", || stop.is_set());
    gate.open();
    let status = handle.join().unwrap();
    assert_eq!(probe.written(), b"INFLIGHT\r\nSTOP\r\n");
    assert_eq!(status.streams[1].command_bytes_dropped, 6);
    assert_sums(&status, None);
}

#[test]
fn command_stop_full_fifo_with_feedback_and_logs_keeps_data_sums() {
    let (input, input_probe) = test_stream();
    let (mut slow, slow_probe) = test_stream();
    let (fast, fast_probe) = test_stream();
    let (log, log_probe) = test_stream();
    let gate = Gate::closed();
    slow.gate = Some((1, Arc::clone(&gate)));
    let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
    config.relay_back = Some(2);
    config.outputs[1].log = Some(path("file://return-log"));
    let mut plan = CommandFile::default();
    plan.stop.push(Command::Hex(vec![7]));
    config.commands = vec![None, Some(plan.clone()), Some(plan)];
    let server = StreamServer::start_streams(
        config,
        boxed(input),
        vec![boxed(slow), boxed(fast)],
        vec![None, None, Some(boxed(log))],
    )
    .unwrap();
    fast_probe.give(b"RETURN");
    wait_until("feedback and log", || {
        input_probe.written() == b"RETURN" && log_probe.written() == b"RETURN"
    });
    input_probe.give_all(blocks(1, QUEUE_BLOCKS + 2).0);
    wait_until("full slow FIFO", || {
        input_probe.blocks_read.load(Ordering::SeqCst) == QUEUE_BLOCKS + 2
    });
    let stop = Arc::clone(&server.stop);
    let handle = std::thread::spawn(move || server.stop());
    wait_until("stop requested", || stop.is_set());
    gate.open();
    let status = handle.join().unwrap();
    assert!(slow_probe.written().ends_with(&[7]));
    assert!(fast_probe.written().ends_with(&[7]));
    assert_eq!(log_probe.written(), b"RETURN");
    assert_sums(&status, Some(2));
}
#[test]
fn command_panic_keeps_completed_actions_and_stops_native_calls() {
    let (mut output, probe) = test_stream();
    output.panic_from = Some(2);
    let mut worker = Worker::new(
        boxed(output),
        WINDOW,
        Arc::new(StopSignal::default()),
        false,
    );
    execute_local(
        &mut worker,
        &[Command::Text("A".into()), Command::Text("B".into())],
        true,
    );
    assert_eq!(lock(&worker.status).command_bytes_written, 3);
    assert_eq!(lock(&worker.status).command_bytes_dropped, 3);
    execute_local(&mut worker, &[Command::Text("C".into())], true);
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
    assert_eq!(lock(&worker.status).command_bytes_dropped, 6);
}
#[derive(Clone)]
struct StopReadClock(Arc<Mutex<Instant>>);
impl StopReadClock {
    fn new(time: Instant) -> Self {
        Self(Arc::new(Mutex::new(time)))
    }
    fn advance(&self, duration: Duration) {
        *self.0.lock().unwrap() += duration;
    }
}
impl ControlClock for StopReadClock {
    fn now(&self) -> Instant {
        *self.0.lock().unwrap()
    }
    fn sleep(&mut self, _: Duration) {
        panic!("stop receive does not sleep");
    }
}

fn stop_read_input(
    chunks: impl IntoIterator<Item = Vec<u8>>,
    steps: impl IntoIterator<Item = Duration>,
) -> (Worker, Arc<Probe>, StopReadClock) {
    let (mut stream, probe) = test_stream();
    let clock = StopReadClock::new(Instant::now());
    stream.serial_stop_read = true;
    stream.read_clock = Some((clock.clone(), steps.into_iter().collect()));
    probe.give_all(chunks);
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![vec![Command::Hex(vec![7])]])
        .unwrap();
    stop.set(clock.now(), WRITE_OUT_ROOM);
    (Worker::new(boxed(stream), WINDOW, stop, true), probe, clock)
}

fn collect_stop_data(
    queue: &Queue,
    receiver: &Receiver<Work>,
    stop: &Arc<StopSignal>,
) -> (Worker, Arc<Probe>) {
    let (stream, probe) = test_stream();
    let mut worker = Worker::new(boxed(stream), WINDOW, Arc::clone(stop), false);
    worker.status = Arc::clone(&queue.status);
    for item in receiver.try_iter() {
        worker.work(item);
    }
    (worker, probe)
}

#[test]
fn serial_stop_read_captures_split_input_until_no_data() {
    // Opt-in policy: made-up ordinary chunks, split bytes, then no data.
    let (mut input, probe, clock) = stop_read_input(
        [b"other".to_vec(), b"la".to_vec(), b"ter".to_vec()],
        [Duration::from_millis(1); 4],
    );
    let (output, received, _) = command_queue(QUEUE_BLOCKS);
    let (log, logged, _) = command_queue(QUEUE_BLOCKS);
    let log = Some(log);
    let mut buffer = [0; 32];
    finish_stop_commands(
        &mut input,
        std::slice::from_ref(&output),
        &log,
        &mut buffer,
        &clock,
    );
    let (out, out_probe) = collect_stop_data(&output, &received, &input.stop);
    let (log_worker, log_probe) = collect_stop_data(log.as_ref().unwrap(), &logged, &input.stop);
    assert_eq!(out_probe.written(), b"otherlater");
    assert_eq!(log_probe.written(), b"otherlater");
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 4);
    assert_eq!(input.counter.read_bytes, 10);
    assert_eq!(lock(&out.status).bytes_written, 10);
    assert_eq!(lock(&log_worker.status).bytes_written, 10);
    assert_eq!(lock(&log_worker.status).command_bytes_written, 0);
    assert_eq!(lock(&input.status).command_bytes_written, 1);
    assert_eq!(lock(&input.status).command_bytes_dropped, 0);
    assert!(input.stop.draining());
    drop(out);
    drop(log_worker);
    drop(input);
    assert!(probe.dropped.load(Ordering::SeqCst));
    assert!(out_probe.dropped.load(Ordering::SeqCst));
    assert!(log_probe.dropped.load(Ordering::SeqCst));
}

#[test]
fn serial_stop_read_budget_never_renews_and_zero_ends_it() {
    for (step, available, expected_reads) in [(POLL_TIME / 4, 32, 4), (Duration::ZERO, 0, 1)] {
        let (mut input, probe, clock) =
            stop_read_input(vec![vec![1]; available], vec![step; available + 1]);
        let start = clock.now();
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
        assert_eq!(
            clock.now().duration_since(start),
            if available == 0 {
                Duration::ZERO
            } else {
                POLL_TIME
            }
        );
    }
    // Two legal short reads cross the window; a third may not begin.
    let (mut input, probe, clock) = stop_read_input(vec![vec![1]; 8], [POLL_TIME * 3 / 4; 8]);
    finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
}

#[test]
fn serial_stop_read_uses_original_deadline_without_grace() {
    for (limit, expected_reads) in [(Duration::ZERO, 0), (POLL_TIME / 4, 3)] {
        let (mut input, probe, clock) =
            stop_read_input(vec![vec![1]; 32], [Duration::from_millis(1); 32]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        stop.set(clock.now(), limit);
        input.stop = stop;
        let end = *input.stop.end.get().unwrap();
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
        assert_eq!(*input.stop.end.get().unwrap(), end);
    }
    let (mut input, probe, clock) = stop_read_input(vec![vec![1]; 4], [POLL_TIME; 4]);
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![vec![Command::Hex(vec![7])]])
        .unwrap();
    stop.set(clock.now(), POLL_TIME / 2);
    input.stop = stop;
    finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn serial_stop_read_no_commands_no_wire_and_default_policy() {
    for (commands, expected_reads) in [
        (Vec::new(), 0),
        (vec![Command::Hex(Vec::new())], 1),
        (vec![Command::Wait(Duration::ZERO)], 1),
    ] {
        let (mut input, probe, clock) =
            stop_read_input(vec![vec![1]; 8], [Duration::from_millis(1); 8]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands.set(vec![commands]).unwrap();
        stop.set(clock.now(), WRITE_OUT_ROOM);
        input.stop = stop;
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
    }
    let (mut stream, probe) = test_stream();
    stream.serial_stop_read = false;
    probe.give_all(vec![vec![1]; 8]);
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![vec![Command::Hex(vec![7])]])
        .unwrap();
    stop.set(Instant::now(), WRITE_OUT_ROOM);
    let mut input = Worker::new(boxed(stream), WINDOW, stop, true);
    finish_stop_commands(
        &mut input,
        &[],
        &None,
        &mut [0; 16],
        &StopReadClock::new(Instant::now()),
    );
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn serial_stop_read_fresh_success_ignores_latched_error() {
    let (mut input, probe, clock) =
        stop_read_input(vec![vec![1]; 3], [Duration::from_millis(1); 4]);
    assert!(
        !input.command(&[Command::Hex(vec![8])], |_| Err(Error::CommandExecution(
            "cancelled"
        )))
    );
    assert!(lock(&input.status).command_error.is_some());
    finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 4);
    assert_eq!(lock(&input.status).command_bytes_written, 1);
    assert_eq!(lock(&input.status).command_bytes_dropped, 1);
}

#[test]
fn nmea_success_cannot_enable_serial_read_without_own_stop_success() {
    for (actions, expected_reads) in [
        (Vec::new(), 0),
        (vec![Command::Wait(Duration::ZERO)], 1),
        (vec![Command::Hex(vec![7])], 1),
    ] {
        let (mut stream, probe) = test_stream();
        stream.serial_stop_read = true;
        stream.takes = [Take::All, Take::Nothing].into();
        probe.give_all(vec![vec![1]; 4]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands.set(vec![actions]).unwrap();
        let mut input = Worker::new(boxed(stream), WINDOW, stop.clone(), true);
        set_nmea(&mut input, nmea_clock(0), NMEA_MIN_CYCLE);
        input.request(Some(0));
        assert!(lock(&input.status).command_bytes_written > 0);
        stop.set(Instant::now(), WRITE_OUT_ROOM);
        finish_stop_commands(
            &mut input,
            &[],
            &None,
            &mut [0; 16],
            &StopReadClock::new(Instant::now()),
        );
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
    }
}

#[test]
fn nmea_loss_does_not_suppress_fresh_serial_stop_success() {
    let (mut stream, probe) = test_stream();
    stream.serial_stop_read = true;
    stream.takes = [Take::Nothing, Take::All].into();
    probe.give_all(vec![vec![1]; 3]);
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![vec![Command::Hex(vec![7])]])
        .unwrap();
    let mut input = Worker::new(boxed(stream), WINDOW, stop.clone(), true);
    let clock = nmea_clock(0);
    set_nmea(&mut input, clock.clone(), NMEA_MIN_CYCLE);
    input.request(Some(0));
    let loss = lock(&input.status).command_bytes_dropped;
    assert!(loss > 0 && lock(&input.status).command_error.is_none());
    stop.set(Instant::now(), WRITE_OUT_ROOM);
    let end = *stop.end.get().unwrap();
    finish_stop_commands(
        &mut input,
        &[],
        &None,
        &mut [0; 16],
        &StopReadClock::new(Instant::now()),
    );
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 4);
    assert_eq!(lock(&input.status).command_bytes_written, 1);
    assert_eq!(lock(&input.status).command_bytes_dropped, loss);
    clock.advance(1000);
    input.request(Some(clock.tick()));
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
    assert_eq!(*stop.end.get().unwrap(), end);
}

#[test]
fn nmea_native_failure_prevents_stop_write_and_read() {
    let (mut stream, probe) = test_stream();
    stream.serial_stop_read = true;
    stream.fail_write = true;
    probe.give_all(vec![vec![1]; 3]);
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![vec![Command::Hex(vec![7])]])
        .unwrap();
    let mut input = Worker::new(boxed(stream), WINDOW, stop.clone(), true);
    set_nmea(&mut input, nmea_clock(0), NMEA_MIN_CYCLE);
    input.request(Some(0));
    let first = input.failed.clone();
    assert!(first.is_some());
    stop.set(Instant::now(), WRITE_OUT_ROOM);
    finish_stop_commands(
        &mut input,
        &[],
        &None,
        &mut [0; 16],
        &StopReadClock::new(Instant::now()),
    );
    input.request(Some(1000));
    assert_eq!(input.failed, first);
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn serial_stop_read_fresh_result_rejects_failed_batches() {
    for kind in [
        "short", "native", "panic", "cancel", "invalid", "wait", "baud", "empty",
    ] {
        let (mut stream, probe) = test_stream();
        if kind == "short" {
            stream.take = Take::Half;
        }
        stream.fail_write = kind == "native";
        stream.panic_from = (kind == "panic").then_some(1);
        let mut worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
        let actions = match kind {
            "invalid" => vec![Command::Baudrate(1)],
            "wait" => vec![Command::Wait(Duration::ZERO)],
            "baud" => vec![Command::Baudrate(9600)],
            "empty" => vec![Command::Hex(Vec::new())],
            _ => vec![Command::Hex(vec![1, 2])],
        };
        let sent = worker.command(&actions, |_| {
            if kind == "cancel" {
                Err(Error::CommandExecution("cancelled"))
            } else {
                Ok(())
            }
        });
        assert!(!sent, "{kind}");
        if kind == "native" || kind == "panic" {
            assert_eq!(worker.read(&mut [0; 8]).0, 0);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        }
    }
}

#[test]
fn serial_stop_read_failed_stop_keeps_only_the_old_poll() {
    for kind in ["short", "native", "panic", "invalid", "deadline", "closed"] {
        let (mut stream, probe) = test_stream();
        stream.serial_stop_read = true;
        if kind == "short" {
            stream.take = Take::Half;
        }
        stream.fail_write = kind == "native";
        stream.panic_from = (kind == "panic").then_some(1);
        if kind == "closed" {
            *probe.state.lock().unwrap() = Some(StreamState::Closed);
        }
        probe.give_all(vec![vec![1]; 8]);
        let mut actions = vec![Command::Hex(vec![7, 8])];
        if kind == "invalid" {
            actions.insert(0, Command::Baudrate(1));
        }
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands.set(vec![actions]).unwrap();
        stop.set(Instant::now(), WRITE_OUT_ROOM);
        let mut input = Worker::new(boxed(stream), WINDOW, stop, true);
        if kind == "deadline" {
            input.command_limit = Duration::ZERO;
        }
        finish_stop_commands(
            &mut input,
            &[],
            &None,
            &mut [0; 16],
            &StopReadClock::new(Instant::now()),
        );
        let failed = kind == "native" || kind == "panic";
        assert_eq!(
            probe.read_calls.load(Ordering::SeqCst),
            usize::from(!failed)
        );
        let status = lock(&input.status);
        assert_eq!(
            status.command_bytes_written + status.command_bytes_dropped,
            2
        );
        assert_eq!(
            status.command_bytes_dropped,
            match kind {
                "short" => 1,
                "closed" => 0,
                _ => 2,
            }
        );
    }
}

#[test]
fn serial_stop_read_native_error_and_disconnect_end_window() {
    for failure in [true, false] {
        let (mut stream, probe) = test_stream();
        let clock = StopReadClock::new(Instant::now());
        stream.serial_stop_read = true;
        stream.read_clock = Some((clock.clone(), vec![Duration::from_millis(1); 8].into()));
        if failure {
            stream.fail_read_from = Some(2);
        } else {
            stream.close_after_read = Some(2);
        }
        probe.give_all(vec![vec![1]; 8]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        stop.set(clock.now(), WRITE_OUT_ROOM);
        let mut input = Worker::new(boxed(stream), WINDOW, stop, true);
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
        assert_eq!(input.failed.is_some(), failure);
    }
}

#[test]
fn serial_stop_read_full_or_waiting_queues_preserve_flow_policy() {
    for waiting in [false, true] {
        let (mut input, probe, clock) =
            stop_read_input([b"new".to_vec()], [Duration::from_millis(1); 2]);
        let (mut queue, receiver, _) = command_queue(1);
        queue.wait = waiting;
        queue
            .sender
            .send(Work::Data(Arc::from(&b"old"[..])))
            .unwrap_or_else(|_| panic!("queue"));
        finish_stop_commands(
            &mut input,
            std::slice::from_ref(&queue),
            &None,
            &mut [0; 16],
            &clock,
        );
        assert_eq!(
            probe.read_calls.load(Ordering::SeqCst),
            if waiting { 0 } else { 2 }
        );
        assert_eq!(lock(&queue.status).dropped, if waiting { 0 } else { 3 });
        assert!(matches!(receiver.try_recv(),Ok(Work::Data(bytes)) if &*bytes==b"old"));
    }
}

#[test]
fn serial_stop_read_waits_for_output_stops_despite_output_failure() {
    struct AfterStopsClock {
        clock: StopReadClock,
        order: Arc<Mutex<Vec<usize>>>,
        input: Arc<Probe>,
        supplied: AtomicBool,
    }
    impl ControlClock for AfterStopsClock {
        fn now(&self) -> Instant {
            assert_eq!(*self.order.lock().unwrap(), [0, 1]);
            if !self.supplied.swap(true, Ordering::SeqCst) {
                self.input
                    .give_all([b"other".to_vec(), b"la".to_vec(), b"ter".to_vec()]);
            }
            self.clock.now()
        }
        fn sleep(&mut self, _: Duration) {
            panic!("stop receive does not sleep");
        }
    }
    let (mut input, probe, clock) = stop_read_input([], [Duration::from_millis(1); 64]);
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![
            vec![Command::Hex(vec![7])],
            vec![Command::Hex(vec![8])],
            vec![Command::Hex(vec![9])],
        ])
        .unwrap();
    stop.set(clock.now(), WRITE_OUT_ROOM);
    input.stop = Arc::clone(&stop);
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut outputs = Vec::new();
    let mut handles = Vec::new();
    for index in 0..2 {
        let (queue, receiver, _) = command_queue(QUEUE_BLOCKS);
        let (mut stream, out_probe) = test_stream();
        stream.fail_write = index == 0;
        let mut worker = Worker::new(boxed(stream), WINDOW, Arc::clone(&stop), false);
        worker.status = Arc::clone(&queue.status);
        let order = Arc::clone(&order);
        let input_probe = Arc::clone(&probe);
        handles.push(std::thread::spawn(move || {
            for work in receiver {
                if matches!(work, Work::Commands(..)) {
                    assert_eq!(input_probe.written(), [7]);
                    order.lock().unwrap().push(index);
                }
                worker.work(work);
            }
            (worker, out_probe)
        }));
        outputs.push(queue);
    }
    let clock = AfterStopsClock {
        clock,
        order,
        input: Arc::clone(&probe),
        supplied: AtomicBool::new(false),
    };
    finish_stop_commands(&mut input, &outputs, &None, &mut [0; 32], &clock);
    assert_eq!(input.counter.read_bytes, 10);
    assert!(clock.supplied.load(Ordering::SeqCst));
    drop(outputs);
    for (index, handle) in handles.into_iter().enumerate() {
        let (worker, out_probe) = handle.join().unwrap();
        let status = lock(&worker.status);
        assert_eq!(status.bytes_written + status.dropped, 10);
        assert_eq!(
            status.command_bytes_written + status.command_bytes_dropped,
            1
        );
        if index == 0 {
            assert_eq!(status.dropped, 10);
            assert!(status.command_error.is_some());
        } else {
            assert_eq!(out_probe.written(), b"\x09otherlater");
            assert!(status.command_error.is_none());
        }
    }
}

#[test]
fn serial_stop_read_full_and_disconnected_logs_count_each_byte_once() {
    for disconnected in [false, true] {
        let (mut input, _, clock) =
            stop_read_input([b"new".to_vec()], [Duration::from_millis(1); 2]);
        let (output, received, _) = command_queue(QUEUE_BLOCKS);
        let (log, logged, _) = command_queue(1);
        let logged = if disconnected {
            drop(logged);
            None
        } else {
            log.sender
                .send(Work::Data(Arc::from(&b"old"[..])))
                .unwrap_or_else(|_| panic!("queue"));
            Some(logged)
        };
        let log = Some(log);
        finish_stop_commands(
            &mut input,
            std::slice::from_ref(&output),
            &log,
            &mut [0; 16],
            &clock,
        );
        let (out, probe) = collect_stop_data(&output, &received, &input.stop);
        assert_eq!(probe.written(), b"new");
        assert_eq!(lock(&out.status).bytes_written, input.counter.read_bytes);
        assert_eq!(lock(&log.as_ref().unwrap().status).dropped, 3);
        assert_eq!(lock(&input.status).command_bytes_written, 1);
        if let Some(logged) = logged {
            assert!(matches!(logged.try_recv(),Ok(Work::Data(bytes)) if &*bytes==b"old"));
        }
    }
}

#[test]
fn serial_stop_read_late_data_gets_no_new_write_out_grace() {
    let (mut input, probe, clock) = stop_read_input([b"late".to_vec()], [POLL_TIME]);
    // Put both fake receive bounds before real time, so delivery is expired.
    *clock.0.lock().unwrap() -= WRITE_OUT_ROOM;
    let stop = Arc::new(StopSignal::default());
    stop.control.store(true, Ordering::Release);
    stop.commands
        .set(vec![vec![Command::Hex(vec![7])]])
        .unwrap();
    stop.set(clock.now(), POLL_TIME / 2);
    input.stop = stop;
    let end = *input.stop.end.get().unwrap();
    let (output, received, _) = command_queue(QUEUE_BLOCKS);
    let (log, logged, _) = command_queue(QUEUE_BLOCKS);
    let log = Some(log);
    finish_stop_commands(
        &mut input,
        std::slice::from_ref(&output),
        &log,
        &mut [0; 16],
        &clock,
    );
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 1);
    assert_eq!(*input.stop.end.get().unwrap(), end);
    for (queue, receiver) in [(&output, &received), (log.as_ref().unwrap(), &logged)] {
        let (worker, sink) = collect_stop_data(queue, receiver, &input.stop);
        assert!(sink.written().is_empty());
        assert_eq!(lock(&worker.status).dropped, input.counter.read_bytes);
        assert_eq!(lock(&worker.status).bytes_written, 0);
        assert_eq!(lock(&worker.status).command_bytes_dropped, 0);
    }
}

#[test]
fn ntrips_worker_counts_once_through_start_streams() {
    let (input, input_probe) = test_stream();
    let (source, script) = crate::ntrip::source_tests::scripted_source();
    let output = StreamSpec::new(
        parse_stream("ntrips://:pw@127.0.0.1:2102/MOUNT", Direction::Output)
            .unwrap()
            .0,
    );
    let config = ServerConfig::new(spec(INPUT_TEXT), vec![output]);
    let server =
        StreamServer::start_streams(config, boxed(input), vec![source], vec![None, None]).unwrap();
    input_probe.give(b"AAAA");
    wait_until("pre-OK drop", || server.status().streams[1].dropped == 4);
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    wait_until("source ready", || {
        matches!(
            server.status().streams[1].state,
            StreamState::Connected | StreamState::Active
        )
    });
    input_probe.give(b"BBB");
    wait_until("ready block", || {
        server.status().streams[1].bytes_written == 3
    });
    script.lock().unwrap().takes.push_back((2, true));
    input_probe.give(b"CCCCC");
    wait_until("prefix counted", || {
        let status = server.status();
        status.streams[1].bytes_written == 5 && status.streams[1].dropped == 7
    });
    {
        let mut s = script.lock().unwrap();
        s.now += Duration::from_millis(50);
        s.incoming.push_back(b"OK\r\n".to_vec());
    }
    wait_until("source recovered", || {
        matches!(
            server.status().streams[1].state,
            StreamState::Connected | StreamState::Active
        )
    });
    input_probe.give(b"DD");
    wait_until("recovered block", || {
        server.status().streams[1].bytes_written == 7
    });
    let status = server.stop();
    assert_eq!(status.streams[0].bytes_read, 14);
    assert_eq!(status.streams[1].bytes_written, 7);
    assert_eq!(status.streams[1].dropped, 7);
    assert_eq!(status.streams[1].command_bytes_written, 0);
    assert_eq!(status.streams[1].command_bytes_dropped, 0);
    assert!(status.streams[1].command_error.is_none());
    let s = script.lock().unwrap();
    assert_eq!(s.writes.len(), 5);
    assert_eq!(s.writes[0], s.writes[3]);
    assert_eq!(s.writes[1], b"BBB");
    assert_eq!(s.writes[2], b"CC");
    assert_eq!(s.writes[4], b"DD");
}

// Checks known difference KD-NS4 of `rtklib2_stream::ntrip`: rule of rtklib2.
#[test]
fn ntrips_idle_one_poll_per_cycle_and_no_getter_io() {
    let (mut output, probe) = test_stream();
    output.state = StreamState::Waiting;
    let mut worker = Worker::new(
        boxed(output),
        WINDOW,
        Arc::new(StopSignal::default()),
        false,
    );
    worker.poll_idle = true;
    worker.source_only = true;
    let back = ReadBack {
        log: None,
        relay: None,
    };
    worker.publish();
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
    for count in 1..=2 {
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), count);
    }
    worker.stop.set(Instant::now(), Duration::from_secs(10));
    read_back(&mut worker, &back, &mut [0; 8]);
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
    for failed in [false, true] {
        let (mut output, probe) = test_stream();
        output.state = StreamState::Error;
        let mut worker = Worker::new(
            boxed(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        worker.poll_idle = true;
        worker.source_only = true;
        if failed {
            worker.panicked();
        } else {
            worker.failed = Some("failed".into());
        }
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn ntrips_stop_disconnected_data_and_controls_do_not_connect() {
    for phase in [false, true] {
        let (source, script) = crate::ntrip::source_tests::scripted_source();
        let stop = Arc::new(StopSignal::default());
        stop.control.store(phase, Ordering::Release);
        let mut worker = Worker::new(source, WINDOW, Arc::clone(&stop), false);
        worker.poll_idle = true;
        worker.source_only = true;
        stop.set(Instant::now(), Duration::from_secs(10));
        worker.deliver(&Arc::from(b"DATA".as_slice()));
        worker.command(&[Command::Text("STOP".into())], |_| Ok(()));
        assert_eq!(script.lock().unwrap().attempts, 0);
        let status = lock(&worker.status);
        assert_eq!(status.dropped, 4);
        assert_eq!(status.command_bytes_written, 0);
        assert_eq!(status.command_bytes_dropped, 6);
        assert!(status.command_error.is_some());
    }
    let (source, script) = crate::ntrip::source_tests::scripted_source();
    script
        .lock()
        .unwrap()
        .incoming
        .push_back(b"OK\r\n".to_vec());
    let stop = Arc::new(StopSignal::default());
    let mut worker = Worker::new(source, WINDOW, Arc::clone(&stop), false);
    worker.poll_idle = true;
    worker.source_only = true;
    worker.read(&mut [0; 8]);
    assert!(worker.connected());
    stop.set(Instant::now(), Duration::ZERO);
    worker.deliver(&Arc::from(b"EXPIRED".as_slice()));
    assert_eq!(script.lock().unwrap().writes.len(), 1);
    assert_eq!(lock(&worker.status).dropped, 7);
}
#[test]
fn ntripc_aggregate_accounting() {
    for reverse in [false, true] {
        let (input, input_probe) = test_stream();
        let (caster, harness) = crate::ntrip::caster_tests::scripted_caster();
        let output = StreamSpec::new(
            parse_stream("ntripc://user:pw@127.0.0.1:2101/MOUNT", Direction::Output)
                .unwrap()
                .0,
        );
        let config = ServerConfig::new(spec(INPUT_TEXT), vec![output]);
        let server =
            StreamServer::start_streams(config, boxed(input), vec![caster], vec![None, None])
                .unwrap();
        input_probe.give(b"AAAA");
        wait_until("caster pre-join drop", || {
            server.status().streams[1].dropped == 4
        });
        let first = harness.lock().unwrap().add_client();
        wait_until("caster ready", || {
            server.status().streams[1].state == StreamState::Connected
        });
        input_probe.give(b"BBB");
        wait_until("caster first block", || {
            server.status().streams[1].bytes_written == 3
        });
        let second = harness.lock().unwrap().add_client();
        // Wait for second ICY before assigning application-send events.
        wait_until("second caster ready", || {
            second.lock().unwrap().written == b"ICY 200 OK\r\n"
        });
        for (client, prefix) in [
            (&first, if reverse { 5 } else { 3 }),
            (&second, if reverse { 3 } else { 5 }),
        ] {
            client.lock().unwrap().sends.extend([
                (Duration::ZERO, Ok(prefix)),
                (Duration::ZERO, Err(std::io::ErrorKind::BrokenPipe.into())),
            ]);
        }
        input_probe.give(b"CCCCCCCC");
        wait_until("caster largest prefix", || {
            let status = server.status();
            status.streams[1].bytes_written == 8 && status.streams[1].dropped == 7
        });
        harness.lock().unwrap().clear();
        let recovered = harness.lock().unwrap().add_client();
        wait_until("caster recovered", || {
            server.status().streams[1].state == StreamState::Connected
        });
        input_probe.give(b"DD");
        wait_until("caster new block only", || {
            server.status().streams[1].bytes_written == 10
        });
        assert_eq!(recovered.lock().unwrap().written, b"ICY 200 OK\r\nDD");
        harness.lock().unwrap().clear();
        let a = harness.lock().unwrap().add_client();
        let b = harness.lock().unwrap().add_client();
        wait_until("caster fanout ready", || {
            a.lock().unwrap().written == b"ICY 200 OK\r\n"
                && b.lock().unwrap().written == b"ICY 200 OK\r\n"
        });
        let failed = if reverse { a } else { b };
        failed
            .lock()
            .unwrap()
            .sends
            .push_back((Duration::ZERO, Err(std::io::ErrorKind::BrokenPipe.into())));
        input_probe.give(b"EEEEEE");
        wait_until("caster full receiver counted once", || {
            server.status().streams[1].bytes_written == 16
        });
        let status = server.stop();
        assert_eq!(status.streams[0].bytes_read, 23);
        assert_eq!(status.streams[1].bytes_written, 16);
        assert_eq!(status.streams[1].dropped, 7);
        assert_eq!(status.streams[1].bytes_read, 0);
        assert_eq!(status.streams[1].command_bytes_written, 0);
        assert_eq!(status.streams[1].command_bytes_dropped, 0);
        assert_eq!(
            status.streams[1].bytes_written + status.streams[1].dropped,
            status.streams[0].bytes_read
        );
    }
}

#[test]
fn ntripc_idle_one_pass_and_stopped_or_failed_no_io() {
    let back = ReadBack {
        log: None,
        relay: None,
    };
    let (mut output, probe) = test_stream();
    output.state = StreamState::Waiting;
    let mut worker = Worker::new(
        boxed(output),
        WINDOW,
        Arc::new(StopSignal::default()),
        false,
    );
    worker.poll_idle = true;
    worker.publish();
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
    for count in 1..=2 {
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), count);
    }
    worker.stop.set(Instant::now(), Duration::from_secs(10));
    read_back(&mut worker, &back, &mut [0; 8]);
    assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
    for panic in [false, true] {
        let (mut output, probe) = test_stream();
        output.state = StreamState::Waiting;
        let mut worker = Worker::new(
            boxed(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        worker.poll_idle = true;
        if panic {
            worker.panicked();
        } else {
            worker.failed = Some("failed".into());
        }
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
    }
    // Already expired data has no write or request progress.
    let (output, probe) = test_stream();
    let stop = Arc::new(StopSignal::default());
    let mut worker = Worker::new(boxed(output), WINDOW, Arc::clone(&stop), false);
    worker.poll_idle = true;
    stop.set(Instant::now(), Duration::ZERO);
    worker.deliver(&Arc::from(b"OLD".as_slice()));
    assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
    assert_eq!(lock(&worker.status).dropped, 3);
}

#[test]
fn ntripc_queued_stop_write_can_accept_without_extra_idle_pass() {
    let (caster, harness) = crate::ntrip::caster_tests::scripted_caster();
    let peer = harness.lock().unwrap().add_client();
    let stop = Arc::new(StopSignal::default());
    let mut worker = Worker::new(caster, WINDOW, Arc::clone(&stop), false);
    worker.poll_idle = true;
    stop.set(Instant::now(), Duration::from_secs(10));
    assert!(!worker.connected());
    worker.deliver(&Arc::from(b"DATA".as_slice()));
    assert_eq!(peer.lock().unwrap().written, b"ICY 200 OK\r\nDATA");
    assert_eq!(lock(&worker.status).bytes_written, 4);
    assert_eq!(lock(&worker.status).dropped, 0);
    let back = ReadBack {
        log: None,
        relay: None,
    };
    read_back(&mut worker, &back, &mut [0; 8]);
    assert_eq!(peer.lock().unwrap().reads, 1);
}
