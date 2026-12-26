//! Runs of a plan: names with `*` and keywords, station lists and sessions.
//!
//! The expected files are those of the C program (`commands.txt`, sections 42 and 59).
//! What C cannot give (sessions in one file, the refused calls) follows from the rules in
//! the module documentation of `rtklib2_stream::post_files`; the marks are made up.

use rtklib2_stream::post_files::{PlanTemplate, PlannedRun, plan, run_all};

use super::*;

const ROVER: &str = "testdata/rinex/07590920.05o";
const BASE: &str = "testdata/rinex/30400920.05o";
const NAV: &str = "testdata/rinex/07590920.05n";

fn texts(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn template(rover: &[&str], base: &[&str], nav: &[&str], output: &str) -> PlanTemplate {
    let mut template = PlanTemplate::default();
    template.files.rover = texts(rover);
    template.files.base = texts(base);
    template.files.navigation = texts(nav);
    template.output = output.to_owned();
    template
}

/// Does a plan with the options of `conf`.
fn call(template: &PlanTemplate, conf: &str) -> Result<Vec<PostReport>, PostError> {
    at_root();
    let (options, conf) = options(conf);
    run_all(
        &plan(template)?,
        &source(&conf),
        &output(),
        &mut |_, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
}

/// The reports of a single point run of a plan.
fn single(template: &PlanTemplate) -> Result<Vec<PostReport>, PostError> {
    at_root();
    run_all(
        &plan(template)?,
        &BasePosition::Header,
        &output(),
        &mut |_, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
}

fn text(name: &str) -> String {
    std::fs::read_to_string(name).expect("output file")
}

fn body(text: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| !line.starts_with('%'))
        .collect()
}

#[test]
fn a_pattern_gives_the_file_of_c_and_its_name_in_the_header() {
    let temp = Temp::new("plan-wild");
    let name = temp.name("out.pos");
    let mut wild = template(
        &["testdata/rinex/0759092*.05o"],
        &["testdata/rinex/3040092*.05o"],
        &["testdata/rinex/07*.05n"],
        &name,
    );
    wild.span.interval = Some(900.0);
    let reports = call(&wild, "post_base_llh.conf").expect("run");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].files, std::slice::from_ref(&name));
    assert!(reports[0].missing_files.is_empty() && reports[0].skipped.is_empty());
    assert_file(
        "wild",
        &text(&name),
        &read_stable_or_original_text("post_wild.pos"),
    );
}

#[test]
fn two_rovers_of_a_key_word_give_the_two_files_of_c() {
    let temp = Temp::new("plan-key");
    let mut key = template(
        &["testdata/rinex/%r%n0.%yo"],
        &["testdata/rinex/%b%n0.%yo"],
        &[NAV],
        &temp.name("post_key_%r_%b_%Y%m%d%h.pos"),
    );
    key.rovers = texts(&["0759", "3040"]);
    key.bases = texts(&["3040"]);
    key.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(1.0, 0.0, 0.0)), 900.0);
    let reports = call(&key, "post_base_llh.conf").expect("run");
    assert_eq!(reports.len(), 2);
    for (report, rover) in reports.iter().zip(["0759", "3040"]) {
        let file = format!("post_key_{rover}_3040_2005040200.pos");
        let name = temp.name(&file);
        assert_eq!(report.files, std::slice::from_ref(&name));
        assert_file(&file, &text(&name), &read_stable_or_original_text(&file));
    }
}

/// The template of the two sessions of ten minutes, with the step of the C files.
fn two_sessions(output: &str) -> PlanTemplate {
    let mut sessions = template(&[ROVER], &[BASE], &[NAV], output);
    sessions.span = span(
        Some(time(0.0, 10.0, 0.0)),
        Some(time(0.0, 29.0, 59.0)),
        150.0,
    );
    sessions.session = Some(600.0);
    sessions
}

#[test]
fn sessions_of_one_file_have_the_lines_of_the_two_c_runs() {
    let temp = Temp::new("plan-sessions");
    let name = temp.name("out.pos");
    let reports = call(&two_sessions(&name), "post_base_llh.conf").expect("run");
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].files, std::slice::from_ref(&name));
    assert_eq!((reports[0].rover_epochs, reports[0].solutions), (8, 8));
    // The first session ends before 00:20:00, so it has the first 4 of the 5 lines of
    // `post_span.pos`; the header is that of the first session.
    let first = read_stable_or_original_text("post_span.pos");
    let second = read_stable_or_original_text("post_span_next.pos");
    let lines: Vec<&str> = first.split_inclusive('\n').collect();
    let header: String = lines
        .iter()
        .filter(|line| line.starts_with('%'))
        .map(|line| {
            line.replace(
                "00:20:00.0 GPST (week1316 519600.0s)",
                "00:17:30.0 GPST (week1316 519450.0s)",
            )
        })
        .collect();
    let expected = header
        + &body(&first)
            .split_inclusive('\n')
            .take(4)
            .collect::<String>()
        + &body(&second);
    assert_file("sessions", &text(&name), &expected);
}

#[test]
fn an_output_with_a_time_key_word_gives_a_file_for_each_session() {
    at_root();
    let temp = Temp::new("plan-each");
    let (options, conf) = options("post_base_llh.conf");
    let mut output = output();
    output.status = Some(StatusLevel::Residual);
    let call = |name: &str| {
        run_all(
            &plan(&two_sessions(&temp.name(name))).expect("plan"),
            &source(&conf),
            &output,
            &mut |_, _| Ok(options.clone()),
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("run")
    };
    let reports = call("s_%h%M.pos");
    let names = ["s_0010.pos", "s_0020.pos"].map(|file| temp.name(file));
    let status = ["s_0010.pos.stat", "s_0020.pos.stat"].map(|file| temp.name(file));
    let files: Vec<&String> = reports.iter().flat_map(|report| &report.files).collect();
    assert_eq!(files, [&names[0], &status[0], &names[1], &status[1]]);
    assert_file(
        "second session",
        &text(&names[1]),
        &read_stable_or_original_text("post_span_next.pos"),
    );
    // One file for both has the status lines of the two, one after the other.
    call("one.pos");
    assert_eq!(
        text(&temp.name("one.pos.stat")),
        text(&status[0]) + &text(&status[1])
    );
}

#[test]
fn a_stop_starts_no_further_session_and_each_run_asks_for_its_options() {
    at_root();
    let temp = Temp::new("plan-stop");
    let name = temp.name("out.pos");
    let sessions = plan(&two_sessions(&name)).expect("plan");
    let (options, conf) = options("post_base_llh.conf");
    for (stop, asked, lines) in [(None, 2, 8), (Some(2), 1, 2)] {
        let (mut prepared, mut seen) = (0, 0);
        let reports = run_all(
            &sessions,
            &source(&conf),
            &output(),
            &mut |_, pos| {
                assert!(pos.option_lines.is_empty(), "a new copy for each run");
                pos.option_lines = vec!["a".to_owned()];
                prepared += 1;
                Ok(options.clone())
            },
            &mut |_| {
                seen += 1;
                if stop == Some(seen) {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            },
        )
        .expect("run");
        assert_eq!(prepared, asked);
        assert_eq!(reports[0].stopped, stop.is_some());
        let text = text(&name);
        assert_eq!(parse_pos_lines(&text).len(), lines);
        assert_eq!(text.matches("% a").count(), 1);
    }
}

/// The spans of a plan as pairs of start and end.
fn check_spans(start: Time, end: Time, length: f64, expected: &[(Time, Time)]) {
    let mut sessions = template(&["r.obs"], &[], &["n.nav"], "o.pos");
    sessions.span = span(Some(start), Some(end), 0.0);
    sessions.session = Some(length);
    let runs = plan(&sessions).expect("plan");
    let pair = |run: &PlannedRun| run.span().start.zip(run.span().end).expect("span");
    let spans: Vec<(Time, Time)> = runs.iter().map(pair).collect();
    assert_eq!(spans.len(), expected.len(), "{spans:?}");
    for (got, hand) in spans.iter().zip(expected) {
        // Times are sums of seconds, so they differ by rounding.
        let apart = (got.0 - hand.0).abs().max((got.1 - hand.1).abs());
        assert!(apart < 1.0e-9, "{spans:?}");
    }
}

#[test]
fn sessions_start_at_multiples_of_their_length() {
    // Hand values: 900 s sessions start at quarters of an hour.
    check_spans(
        time(0.0, 7.0, 0.0),
        time(0.0, 20.0, 0.0),
        900.0,
        &[
            (time(0.0, 7.0, 0.0), time(0.0, 14.0, 59.975)),
            (time(0.0, 15.0, 0.0), time(0.0, 20.0, 0.0)),
        ],
    );
    // Two days from the start of a day: 2005/04/02 is the last day of its GPS week.
    let day = |day: f64, hour: f64, second: f64| {
        let fields = [2005.0, 4.0, day, hour, 0.0, second];
        Time::from_calendar(CalendarFields::from_raw(fields)).expect("time")
    };
    check_spans(
        day(2.0, 12.0, 0.0),
        day(5.0, 0.0, 0.0),
        172_800.0,
        &[
            (day(2.0, 12.0, 0.0), day(3.0, 23.0, 3_599.975)),
            (day(4.0, 0.0, 0.0), day(5.0, 0.0, 0.0)),
        ],
    );
    // A start in the last moments of a session leaves that session no time.
    check_spans(
        time(0.0, 14.0, 59.99),
        time(0.0, 16.0, 0.0),
        900.0,
        &[(time(0.0, 15.0, 0.0), time(0.0, 16.0, 0.0))],
    );
}

#[test]
fn names_that_cannot_be_planned_are_errors() {
    let base = template(&["%r.obs"], &[], &["n.nav"], "%r.pos");
    let error = |change: &dyn Fn(&mut PlanTemplate)| {
        let mut bad = base.clone();
        change(&mut bad);
        plan(&bad).expect_err("plan").to_string()
    };
    let two = texts(&["a", "b"]);
    assert_eq!(error(&|_| {}), "%r.obs: no name for %r");
    assert_eq!(
        error(&|t| {
            t.rovers = two.clone();
            t.files.rover = texts(&["a.obs"]);
        }),
        "several names and no input with %r"
    );
    assert_eq!(
        error(&|t| {
            t.rovers = two.clone();
            t.files.navigation = texts(&["%Y.nav"]);
        }),
        "%Y.nav: a time keyword needs the start of the span"
    );
    let early = time(0.0, 0.0, 0.0);
    let late = time(1.0, 0.0, 0.0);
    assert_eq!(
        error(&|t| {
            t.rovers = two.clone();
            t.span = span(Some(late), Some(early), 0.0);
        }),
        "the end of the span is before its start"
    );
    assert_eq!(
        error(&|t| {
            t.rovers = two.clone();
            t.session = Some(600.0);
        }),
        "sessions need the start and the end of the span"
    );
    for length in [0.0, 0.025, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            error(&|t| {
                t.rovers = two.clone();
                t.span = span(Some(early), Some(late), 0.0);
                t.session = Some(length);
            }),
            "the session length is not usable",
            "{length}"
        );
    }
    // More than 100,000 names of one argument, and more than 100,000 sessions.
    let years = |t: &mut PlanTemplate| {
        t.rovers = two.clone();
        t.span = span(Some(early), Some(early + 1.0e8), 0.0);
    };
    assert_eq!(
        error(&|t| {
            years(t);
            t.files.navigation = texts(&["%h%M.nav"]);
        }),
        "too many names or runs"
    );
    assert_eq!(
        error(&|t| {
            years(t);
            t.session = Some(1.0);
        }),
        "too many names or runs"
    );
}

#[test]
fn two_stations_with_one_output_name_are_refused_before_the_start() {
    let temp = Temp::new("plan-one-name");
    let mut key = template(
        &["testdata/rinex/%r%n0.05o"],
        &[],
        &[NAV],
        &temp.name("out.pos"),
    );
    key.rovers = texts(&["0759", "3040"]);
    key.span.start = Some(time(0.0, 0.0, 0.0));
    let error = single(&key).expect_err("one name");
    let name = temp.name("out.pos");
    assert_eq!(error.to_string(), one_name(&name));
    // The events file of the two rovers would be one too.
    key.output = temp.name("out.%r");
    let error = single(&key).expect_err("one events name");
    let both = |first: &str, second: &str| {
        let [first, second, events] = [first, second, "out_events.pos"].map(|file| temp.name(file));
        format!(
            "outputs {first} and {second} would both write {events}: put the keyword \
             (for example %r) before the extension"
        )
    };
    assert_eq!(error.to_string(), both("out.0759", "out.3040"));
    // And that of two sessions of one station.
    let mut hours = two_sessions(&temp.name("out.%h"));
    hours.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(1.0, 59.0, 0.0)), 900.0);
    hours.session = Some(3600.0);
    let error = single(&hours).expect_err("one events name");
    assert_eq!(error.to_string(), both("out.00", "out.01"));
    assert!(folder(&temp).is_empty());
}

fn one_name(name: &str) -> String {
    format!("output {name}: two stations would write it: put %r or %b into the output name")
}

#[test]
fn runs_of_two_plans_with_one_output_name_are_refused() {
    let temp = Temp::new("plan-two-plans");
    let name = temp.name("out.pos");
    let mut runs = plan(&template(&[ROVER], &[], &[NAV], &name)).expect("plan");
    runs.extend(plan(&template(&[BASE], &[], &[NAV], &name)).expect("plan"));
    at_root();
    let error = run_all(
        &runs,
        &BasePosition::Header,
        &output(),
        &mut |_, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("one name");
    assert_eq!(error.to_string(), one_name(&name));
    assert!(folder(&temp).is_empty());
}

#[test]
fn a_file_missing_for_a_later_station_is_an_error_before_the_first_output() {
    let temp = Temp::new("plan-later-missing");
    let mut key = template(
        &["testdata/rinex/%r0920.05o"],
        &[],
        &[NAV],
        &temp.name("%r.pos"),
    );
    key.rovers = texts(&["0759", "9999"]);
    let error = single(&key).expect_err("no file");
    assert!(matches!(error, PostError::Open { .. }), "{error}");
    assert!(folder(&temp).is_empty());
}

/// Hand values: a broadcast file of a day takes the names of two more hours; a span with no
/// end has the name at its start.
#[test]
fn broadcast_names_go_two_hours_past_the_end() {
    let mut names = template(&["r.obs"], &[], &["brdc_%H.nav", "other_%H.nav"], "o.pos");
    names.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(0.0, 30.0, 0.0)), 0.0);
    let runs = plan(&names).expect("plan");
    assert_eq!(
        runs[0].files().navigation,
        ["brdc_a.nav", "brdc_b.nav", "brdc_c.nav", "other_a.nav"]
    );
    names.span.end = None;
    let runs = plan(&names).expect("plan");
    assert_eq!(runs[0].files().navigation, ["brdc_a.nav", "other_a.nav"]);
}

#[test]
fn a_plan_goes_by_session_then_base_then_rover() {
    let mut all = template(&["%r.obs"], &["%b.obs"], &["n.nav"], "%r_%b_%h%M.pos");
    all.rovers = texts(&["r1", "r2"]);
    all.bases = texts(&["b1", "b2"]);
    all.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(0.0, 19.0, 0.0)), 0.0);
    all.session = Some(600.0);
    let runs = plan(&all).expect("plan");
    let outputs: Vec<&str> = runs.iter().map(PlannedRun::output).collect();
    assert_eq!(
        outputs,
        [
            "r1_b1_0000.pos",
            "r2_b1_0000.pos",
            "r1_b2_0000.pos",
            "r2_b2_0000.pos",
            "r1_b1_0010.pos",
            "r2_b1_0010.pos",
            "r1_b2_0010.pos",
            "r2_b2_0010.pos",
        ]
    );
}

#[test]
fn a_later_station_does_not_write_over_an_output_of_an_earlier_one() {
    let temp = Temp::new("plan-earlier");
    let mut key = template(
        &["testdata/rinex/%r0920.05o"],
        &[],
        &[NAV],
        &temp.name("%r.pos"),
    );
    // Two texts of one rover file and of one output file.
    key.rovers = texts(&["0759", "./0759"]);
    let error = single(&key).expect_err("one file");
    assert!(matches!(error, PostError::Output { .. }), "{error}");
    let written = folder(&temp);
    assert_eq!(written.len(), 1);
    assert!(!written[0].1.is_empty());
}

#[test]
fn an_output_of_a_session_that_names_an_input_is_refused() {
    let temp = Temp::new("plan-input");
    at_root();
    let rover = temp.name("r10.pos");
    std::fs::copy(ROVER, &rover).expect("copy");
    let mut sessions = two_sessions(&temp.name("r%M.pos"));
    sessions.files.rover = vec![rover.clone()];
    let before = std::fs::read(&rover).expect("rover");
    let error = call(&sessions, "post_base_llh.conf").expect_err("input");
    assert!(matches!(error, PostError::Output { .. }), "{error}");
    assert_eq!(std::fs::read(&rover).expect("rover"), before);
}

#[test]
fn a_missing_file_of_a_span_is_named_and_an_argument_with_none_is_an_error() {
    let temp = Temp::new("plan-hours");
    at_root();
    for hour in ["a", "c"] {
        std::fs::copy(ROVER, temp.name(&format!("r_{hour}.obs"))).expect("copy");
    }
    let name = temp.name("out.pos");
    let mut hours = template(&[&temp.name("r_%H.obs")], &[], &[NAV], &name);
    hours.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(2.0, 0.0, 0.0)), 900.0);
    let reports = single(&hours).expect("run");
    assert_eq!(reports[0].missing_files, [temp.name("r_b.obs")]);
    // The two files hold the same epochs, so they are those of one file.
    assert_eq!(reports[0].rover_epochs, 4);
    // Each name is in the header, also that of the missing file.
    let inputs = text(&name).matches("% inp file").count();
    assert_eq!(inputs, 4);
    for missing in ["x_%H.obs", "x*.obs", "x.obs"] {
        let mut none = hours.clone();
        none.files.rover = vec![temp.name(missing)];
        none.output = temp.name("none.pos");
        let error = single(&none).expect_err(missing);
        assert!(matches!(error, PostError::Open { .. }), "{error}");
    }
    assert!(!std::path::Path::new(&temp.name("none.pos")).exists());
}

#[test]
fn a_session_without_data_is_left_out_and_named() {
    let temp = Temp::new("plan-gap");
    let name = temp.name("out.pos");
    // The files end before 01:00:00.
    let mut gap = template(&[ROVER], &[], &[NAV], &name);
    gap.span = span(
        Some(time(0.0, 50.0, 0.0)),
        Some(time(1.0, 20.0, 0.0)),
        150.0,
    );
    gap.session = Some(600.0);
    let reports = single(&gap).expect("run");
    assert_eq!(reports[0].files, std::slice::from_ref(&name));
    assert!(reports[0].skipped.iter().all(|s| s.output == name));
    let skipped: Vec<Option<Time>> = reports[0].skipped.iter().map(|s| s.span.start).collect();
    assert_eq!(
        skipped,
        [
            Some(time(1.0, 0.0, 0.0)),
            Some(time(1.0, 10.0, 0.0)),
            Some(time(1.0, 20.0, 0.0))
        ]
    );
    // No session of the call has data: the error of the first, and no file.
    gap.span = span(Some(time(1.0, 0.0, 0.0)), Some(time(1.0, 20.0, 0.0)), 150.0);
    gap.output = temp.name("none.pos");
    let error = single(&gap).expect_err("no data");
    assert!(matches!(error, PostError::NoRoverData), "{error}");
    assert_eq!(folder(&temp).len(), 1);
    // A span that leaves its only session no time has no run.
    gap.span = span(
        Some(time(0.0, 9.0, 59.99)),
        Some(time(0.0, 9.0, 59.999)),
        0.0,
    );
    let error = single(&gap).expect_err("no run");
    assert!(matches!(error, PostError::NoRoverData), "{error}");
}

#[test]
fn a_session_does_not_write_over_an_input_of_a_session_that_fails() {
    let temp = Temp::new("plan-failing-input");
    at_root();
    // The navigation file of the second session is not there, and its rover file has the
    // name of the output of the first one.
    std::fs::copy(NAV, temp.name("n_a.nav")).expect("copy");
    for name in ["r_a.obs", "r_b.obs"] {
        std::fs::copy(ROVER, temp.name(name)).expect("copy");
    }
    let mut sessions = two_sessions(&temp.name("r_b.obs"));
    sessions.files.rover = vec![temp.name("r_%H.obs")];
    sessions.files.navigation = vec![temp.name("n_%H.nav")];
    sessions.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(1.0, 59.0, 0.0)), 900.0);
    sessions.session = Some(3600.0);
    let before = std::fs::read(temp.name("r_b.obs")).expect("rover");
    let error = call(&sessions, "post_base_llh.conf").expect_err("input");
    assert!(matches!(error, PostError::Output { .. }), "{error}");
    assert_eq!(std::fs::read(temp.name("r_b.obs")).expect("rover"), before);
}

fn made_time(second: f64) -> Time {
    let fields = [2008.0, 5.0, 26.0, 5.0, 59.0, second];
    Time::from_calendar(CalendarFields::from_raw(fields)).expect("time")
}

/// The template of sessions over the rover with time marks, with one more mark at
/// 05:59:39.99, which two sessions of 10 s share.
fn marked(temp: &Temp, start: f64, length: f64) -> PlanTemplate {
    at_root();
    let [rover, _, navigation] = MARKED;
    let epoch = "> 2008 05 26 05 59 39.9990000";
    let mark = format!("> 2008 05 26 05 59 39.9900000  5  0\n{epoch}");
    let made = temp.name("marked.obs");
    let text = std::fs::read_to_string(rover).expect("rover");
    assert!(text.contains(epoch));
    std::fs::write(&made, text.replace(epoch, &mark)).expect("made file");
    let mut marked = template(&[&made], &[], &[navigation], &temp.name("out.pos"));
    marked.span = span(Some(made_time(start)), Some(made_time(49.0)), 0.0);
    marked.session = Some(length);
    marked
}

/// The seconds of the minute of the lines of an events file.
fn mark_seconds(name: &str) -> Vec<String> {
    let week_start = 107_940.0;
    event_lines(name)
        .iter()
        .map(|line| {
            let tow: f64 = line
                .split_whitespace()
                .nth(1)
                .expect("tow")
                .parse()
                .expect("tow");
            format!("{:.2}", tow - week_start)
        })
        .collect()
}

#[test]
fn a_mark_that_two_sessions_share_gets_one_line() {
    let temp = Temp::new("plan-shared-mark");
    let reports = single(&marked(&temp, 30.0, 10.0)).expect("run");
    let events = temp.name("out_events.pos");
    assert_eq!(reports[0].files, [temp.name("out.pos"), events.clone()]);
    assert_eq!(
        mark_seconds(&events),
        ["30.40", "36.60", "39.99", "47.50", "48.50"]
    );
    assert_eq!(reports[0].marks, 5);
    assert_eq!(
        header_of(&text(&events)),
        header_of(&text(&temp.name("out.pos")))
    );
}

#[test]
fn the_events_file_is_made_at_the_first_session_with_a_mark() {
    let temp = Temp::new("plan-late-mark");
    // The first session, 05:59:31 to 05:59:35, has no mark.
    let reports = single(&marked(&temp, 31.0, 5.0)).expect("run");
    let events = temp.name("out_events.pos");
    assert_eq!(reports[0].files, [temp.name("out.pos"), events.clone()]);
    assert_eq!(mark_seconds(&events), ["36.60", "39.99", "47.50", "48.50"]);
    let marks = text(&events);
    assert_eq!(header_of(&marks), header_of(&text(&temp.name("out.pos"))));
    assert_eq!(marks.matches("% program").count(), 1);
}

#[test]
fn arguments_with_patterns_and_key_words_are_sorted_by_their_files() {
    at_root();
    let mut sorted = PlanTemplate::default();
    sorted.rovers = texts(&["9999", "0759"]);
    sorted.bases = texts(&["3040"]);
    sorted.span.start = Some(time(0.0, 0.0, 0.0));
    let arguments = texts(&[
        "testdata/rinex/07*.05n",
        "testdata/rinex/%r0920.05o",
        "testdata/rinex/%b*.05o",
    ]);
    sorted.sort_arguments(&arguments).expect("sorted");
    assert_eq!(sorted.files.navigation, arguments[..1]);
    assert_eq!(sorted.files.rover, arguments[1..2]);
    assert_eq!(sorted.files.base, arguments[2..]);
    sorted.rovers.clear();
    let error = sorted.sort_arguments(&texts(&["testdata/rinex/none*"]));
    assert!(matches!(error, Err(PostError::Open { .. })));
}
