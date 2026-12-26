//! Runs of a plan: names with `*` and keywords, station lists and sessions.
//!
//! The expected files are those of the C program (`commands.txt`, sections 42 and 59).
//! What C cannot give (sessions in one file, the refused calls) follows from the rules in
//! the module documentation of `rtklib2_stream::post_files`; the marks are made up.

use rtklib2_stream::post_files::{
    PlanTemplate, PlannedResult, PlannedRun, SkippedRun, plan, run_all, run_planned_to_writer,
};

use super::*;
use rtklib2_core::rtk::{RtkMode, RtkOptions};
use rtklib2_core::sat::System;
use rtklib2_formats::pos::PosOptions;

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

/// The report of a file and its sessions with no data.
#[derive(Debug)]
struct Done {
    report: PostReport,
    skipped: Vec<SkippedRun>,
}

impl std::ops::Deref for Done {
    type Target = PostReport;

    fn deref(&self) -> &PostReport {
        &self.report
    }
}

/// The reports, or the first error of a file.
fn reports(results: Vec<PlannedResult>) -> Result<Vec<Done>, PostError> {
    let done = |one: PlannedResult| {
        let report = one.result?;
        assert_eq!(
            (&one.files, &one.missing_files),
            (&report.files, &report.missing_files)
        );
        Ok(Done {
            report,
            skipped: one.skipped,
        })
    };
    results.into_iter().map(done).collect()
}

/// Does a plan with the options of `conf`.
fn call(template: &PlanTemplate, conf: &str) -> Result<Vec<Done>, PostError> {
    at_root();
    let (options, conf) = options(conf);
    reports(run_all(
        &plan(template)?,
        &source(&conf),
        &output(),
        &mut |_, _, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )?)
}

/// The reports of a single point run of a plan.
fn single(template: &PlanTemplate) -> Result<Vec<Done>, PostError> {
    at_root();
    reports(run_all(
        &plan(template)?,
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )?)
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
    // `post_span.pos`; the header is that of the first session. The epochs of this file
    // are 1 ms after the full second; one at 00:20:00.000 would be in both sessions.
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
            &mut |_, _, _| Ok(options.clone()),
            &mut |_| ControlFlow::Continue(()),
        )
        .and_then(reports)
        .expect("run")
    };
    let each = call("s_%h%M.pos");
    let names = ["s_0010.pos", "s_0020.pos"].map(|file| temp.name(file));
    let status = ["s_0010.pos.stat", "s_0020.pos.stat"].map(|file| temp.name(file));
    let files: Vec<&String> = each.iter().flat_map(|report| &report.files).collect();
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
            &mut |_, _, pos| {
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
        .and_then(reports)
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
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("one name");
    assert_eq!(error.to_string(), one_name(&name));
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

/// The line that the C program writes for the mark at 05:59:40.000 (`commands.txt`,
/// section 63; the mark is made up).
const C_MARK_40: &str = "1481 107980.000   35.872925666  138.389813445   993.2264   5   8   \
3.5549   3.4110   9.2570   1.7451   1.8077   3.0485   0.00    0.0";

/// The same for the mark at 05:59:59.9995 of the second hour (made up).
const C_MARK_HOUR: &str = "1481 108000.000   35.872922019  138.389822358   992.8815   5   8   \
3.5574   3.4091   9.2645   1.7403   1.8266   3.0625   0.00    0.0";

fn assert_line(context: &str, port: &str, c: &str) {
    assert_file(context, &format!("{port}\n"), &format!("{c}\n"));
}

/// The observation file with time marks, with `mark` before the epoch line that starts with
/// `before`, and without the epochs for which `drop` holds; its name.
fn changed_rover(temp: &Temp, mark: &str, before: &str, drop: &dyn Fn(&str) -> bool) -> String {
    at_root();
    let [rover, _, _] = MARKED;
    let text = std::fs::read_to_string(rover).expect("rover");
    let mut made = String::new();
    let mut skip = 0;
    for line in text.split_inclusive('\n') {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if !mark.is_empty() && line.starts_with(before) {
            made += &format!("{mark}\n");
        }
        // An epoch line of flag 0 has the count of its satellite lines.
        let fields: Vec<&str> = line.split_whitespace().collect();
        if line.starts_with("> ") && fields[7] == "0" && drop(line) {
            skip = fields[8].parse().expect("count");
            continue;
        }
        made += line;
    }
    assert!(made.contains(mark));
    let name = temp.name("marked.obs");
    std::fs::write(&name, made).expect("made file");
    name
}

/// Sessions over `rover` from 05:59:30 to 05:59:`end`.
fn mark_sessions(rover: &str, output: &str, end: f64, length: f64) -> PlanTemplate {
    let [_, _, navigation] = MARKED;
    let mut marked = template(&[rover], &[], &[navigation], output);
    marked.span = span(Some(made_time(30.0)), Some(made_time(end)), 0.0);
    marked.session = Some(length);
    marked
}

/// The rover of the case with the mark at 05:59:40.000, between the epochs 39.999 and
/// 40.999: the session before it has no epoch behind it.
fn border_mark(temp: &Temp) -> String {
    let mark = "> 2008 05 26 05 59 40.0000000  5  0";
    changed_rover(temp, mark, "> 2008 05 26 05 59 40.999", &|_| false)
}

#[test]
fn a_line_without_a_position_takes_that_of_the_next_session() {
    let temp = Temp::new("plan-m1");
    let rover = border_mark(&temp);
    let name = temp.name("out.pos");
    let reports = single(&mark_sessions(&rover, &name, 49.0, 20.0)).expect("run");
    let events = temp.name("out_events.pos");
    assert_eq!(reports[0].files, [name, events.clone()]);
    assert_eq!(
        mark_seconds(&events),
        ["30.40", "36.60", "40.00", "47.50", "48.50"]
    );
    assert_eq!(reports[0].marks, 5);
    assert_line("border mark", &event_lines(&events)[2], C_MARK_40);
}

#[test]
fn sessions_with_a_file_each_both_have_the_shared_mark() {
    let temp = Temp::new("plan-m7");
    let rover = border_mark(&temp);
    single(&mark_sessions(&rover, &temp.name("out_%S.pos"), 49.0, 20.0)).expect("run");
    let first = event_lines(&temp.name("out_30_events.pos"));
    let second = event_lines(&temp.name("out_40_events.pos"));
    let mark = |lines: &[String]| {
        let found = lines.iter().find(|line| line.contains("107980.000"));
        found.expect("mark").clone()
    };
    assert!(mark(&first).contains("not valid"), "{first:?}");
    assert_line("second file", &mark(&second), C_MARK_40);
}

#[test]
fn the_marks_of_a_session_without_data_have_lines_without_a_position() {
    let temp = Temp::new("plan-m2");
    // Without the epochs 34.999 to 39.999 the second session has none.
    let gone = |line: &str| {
        (34..40).any(|second| line.starts_with(&format!("> 2008 05 26 05 59 {second}.999")))
    };
    let mark = "> 2008 05 26 05 59 39.9900000  5  0";
    let rover = changed_rover(&temp, mark, "> 2008 05 26 05 59 40.999", &gone);
    let name = temp.name("out.pos");
    let reports = single(&mark_sessions(&rover, &name, 44.0, 5.0)).expect("run");
    assert_eq!(reports[0].skipped.len(), 1);
    let events = temp.name("out_events.pos");
    assert_eq!(mark_seconds(&events), ["30.40", "36.60", "39.99"]);
    let lines = event_lines(&events);
    assert!(lines[1].contains("not valid") && lines[2].contains("not valid"));
    assert_eq!(reports[0].marks, lines.len());
}

/// A time of the day of the 30 s recordings.
fn multi_time(minute: f64, second: f64) -> Time {
    let fields = [2026.0, 10.0, 27.0, 0.0, minute, second];
    Time::from_calendar(CalendarFields::from_raw(fields)).expect("time")
}

#[test]
fn sessions_without_a_base_keep_a_line_for_each_mark() {
    let temp = Temp::new("plan-m3");
    at_root();
    let [rover, base, navigation] = MULTI;
    let mut marked = std::fs::read_to_string(rover).expect("rover");
    for minute in [12, 22, 32] {
        let before = format!("> 2026 10 27 00 {minute} 30.0000000");
        assert!(marked.contains(&before));
        let mark = format!("> 2026 10 27 00 {minute} 10.0000000  5  0\n{before}");
        marked = marked.replace(&before, &mark);
    }
    std::fs::write(temp.name("rover.obs"), marked).expect("made file");
    let full = std::fs::read_to_string(base).expect("base");
    let end = full.find("> 2026 10 27  0 15 30").expect("epoch");
    std::fs::write(temp.name("base.obs"), &full[..end]).expect("made file");
    let mut sessions = template(
        &[&temp.name("rover.obs")],
        &[&temp.name("base.obs")],
        &[navigation],
        &temp.name("out.pos"),
    );
    sessions.span = span(
        Some(multi_time(10.0, 0.0)),
        Some(multi_time(39.0, 59.0)),
        0.0,
    );
    sessions.session = Some(600.0);
    let reports = run_all(
        &plan(&sessions).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| Ok(PostOptions::relative(RtkOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .and_then(reports)
    .expect("run");
    assert_eq!(reports[0].skipped.len(), 2);
    assert_eq!(reports[0].marks, 3);
    let lines = event_lines(&temp.name("out_events.pos"));
    assert_eq!(lines.len(), 3);
    let invalid: Vec<bool> = lines.iter().map(|l| l.contains("not valid")).collect();
    assert_eq!(invalid, [false, true, true]);
}

/// Two observation files of the hours 5 and 6 (`r_f.obs` and `r_g.obs`), cut before the
/// epoch 05:59:59.999; the second has a made mark at 05:59:59.9995 behind its first epoch.
fn two_hours(temp: &Temp) -> PlanTemplate {
    at_root();
    let [_, rover, navigation] = MARKED;
    let text = std::fs::read_to_string(rover).expect("rover");
    let header = &text[..text.find("> ").expect("epoch")];
    let cut = text.find("> 2008 05 26 05 59 59.999").expect("cut");
    let next = cut + 2 + text[cut + 2..].find("> ").expect("next epoch");
    let mark = "> 2008 05 26 05 59 59.9995000  5  0\n";
    let second = format!("{header}{}{mark}{}", &text[cut..next], &text[next..]);
    std::fs::write(temp.name("r_f.obs"), &text[..cut]).expect("made file");
    std::fs::write(temp.name("r_g.obs"), second).expect("made file");
    let mut hours = template(
        &[&temp.name("r_%H.obs")],
        &[],
        &[navigation],
        &temp.name("out.pos"),
    );
    let end = [2008.0, 5.0, 26.0, 6.0, 0.0, 30.0];
    let end = Time::from_calendar(CalendarFields::from_raw(end)).expect("time");
    hours.span = span(Some(made_time(30.0)), Some(end), 0.0);
    hours.session = Some(3600.0);
    hours
}

#[test]
fn a_mark_in_the_file_of_the_later_session_only_has_its_line() {
    let temp = Temp::new("plan-m4");
    single(&two_hours(&temp)).expect("run");
    let lines = event_lines(&temp.name("out_events.pos"));
    let shared: Vec<&String> = lines
        .iter()
        .filter(|line| line.starts_with("1481 108000.000"))
        .collect();
    assert_eq!(shared.len(), 1, "{lines:?}");
    assert_line("mark of the second file", shared[0], C_MARK_HOUR);
}

#[test]
fn a_later_session_that_fails_keeps_the_lines_so_far() {
    let temp = Temp::new("plan-m6");
    let mut hours = two_hours(&temp);
    // The second session reads a navigation file in place of its observation file.
    let [_, _, navigation] = MARKED;
    std::fs::copy(navigation, temp.name("r_g.obs")).expect("copy");
    let first = std::fs::read_to_string(temp.name("r_f.obs")).expect("rover");
    let before = "> 2008 05 26 05 59 58.999";
    assert!(first.contains(before));
    let mark = format!("> 2008 05 26 05 59 58.5000000  5  0\n{before}");
    std::fs::write(temp.name("r_f.obs"), first.replace(before, &mark)).expect("made file");
    hours.output = temp.name("out.pos");
    let results = run_all(
        &plan(&hours).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    let error = results[0].result.as_ref().expect_err("kind of file");
    assert!(matches!(error, PostError::FileKind { .. }), "{error}");
    let files = [temp.name("out.pos"), temp.name("out_events.pos")];
    assert_eq!(results[0].files, files);
    assert!(results[0].skipped.is_empty());
    let lines = event_lines(&temp.name("out_events.pos"));
    let made = lines
        .iter()
        .filter(|line| line.starts_with("1481 107998.500"));
    assert_eq!(made.count(), 1, "{lines:?}");
    // The `.pos` file has the lines of the first session, up to its epoch 05:59:58.999.
    let pos = text(&temp.name("out.pos"));
    let solutions = body(&pos);
    let last = solutions.lines().last().expect("lines of session 1");
    assert!(last.starts_with("1481 107999.000"), "{last}");
}

#[test]
fn an_epoch_that_two_sessions_share_has_the_line_of_the_session_that_ends() {
    let temp = Temp::new("plan-m5");
    let [rover, _, navigation] = MULTI;
    let name = temp.name("out.pos");
    let mut sessions = template(&[rover], &[], &[navigation], &name);
    sessions.span = span(
        Some(multi_time(10.0, 0.0)),
        Some(multi_time(29.0, 59.0)),
        0.0,
    );
    sessions.session = Some(600.0);
    at_root();
    let done = run_all(
        &plan(&sessions).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| {
            let mut spp = SppOptions::default();
            spp.systems = vec![
                System::Gps,
                System::Glonass,
                System::Galileo,
                System::Qzss,
                System::BeiDou,
            ];
            Ok(PostOptions::single(spp))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .and_then(reports)
    .expect("run");
    let c = read_stable_or_original_text("spp_multi_str1.pos");
    let seconds = |line: &str| -> f64 {
        line.split_whitespace()
            .nth(1)
            .expect("tow")
            .parse()
            .expect("tow")
    };
    // 00:10:00 is 173400 s of the week.
    let part = |from: f64, to: f64| -> String {
        c.split_inclusive('\n')
            .filter(|line| !line.starts_with('%') && (from..=to).contains(&seconds(line)))
            .collect()
    };
    // The C program writes 41 lines for these two spans: 00:20:00 is in both, and the
    // line of the second span is left out here.
    let (first, second) = (part(173_400.0, 174_000.0), part(174_000.0, 174_570.0));
    let doubled = second.split_inclusive('\n').next().expect("00:20:00");
    assert!(first.ends_with(doubled));
    let expected = first + &second[doubled.len()..];
    assert_eq!(expected.lines().count(), 40);
    assert_eq!((done[0].solutions, done[0].rover_epochs), (40, 41));
    assert_file("shared epoch", &body(&text(&name)), &expected);
}

/// The plan of the two rovers against the base station, with `first` as name of the first.
fn two_rovers(first: &str, rover_files: &str, output: &str) -> PlanTemplate {
    let mut key = template(
        &[rover_files],
        &["testdata/rinex/%b%n0.%yo"],
        &[NAV],
        output,
    );
    key.rovers = texts(&[first, "0759"]);
    key.bases = texts(&["3040"]);
    key.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(1.0, 0.0, 0.0)), 900.0);
    key
}

/// The results of a plan with the options of the C files of two rovers.
fn results(template: &PlanTemplate) -> Vec<PlannedResult> {
    at_root();
    let (options, conf) = options("post_base_llh.conf");
    run_all(
        &plan(template).expect("plan"),
        &source(&conf),
        &output(),
        &mut |_, _, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results")
}

/// The rover file of the first station: not there, with no epoch in the span, or no RINEX.
#[test]
fn a_station_that_fails_does_not_end_the_call() {
    at_root();
    let rover = std::fs::read_to_string(ROVER).expect("rover");
    let header = &rover[..rover.find("END OF HEADER").expect("header")];
    let header = format!("{header}END OF HEADER\n");
    let cases = [
        ("missing", None),
        ("no epoch", Some(header.as_str())),
        ("garbage", Some("x")),
    ];
    for (index, (case, text)) in cases.into_iter().enumerate() {
        let temp = Temp::new(&format!("plan-fails-{index}"));
        std::fs::copy(ROVER, temp.name("r_0759.obs")).expect("copy");
        if let Some(text) = text {
            std::fs::write(temp.name("r_9999.obs"), text).expect("made file");
        }
        let key = two_rovers("9999", &temp.name("r_%r.obs"), &temp.name("%r.pos"));
        let results = results(&key);
        let outputs: Vec<&str> = results.iter().map(|one| one.output.as_str()).collect();
        assert_eq!(
            outputs,
            [temp.name("9999.pos"), temp.name("0759.pos")],
            "{case}"
        );
        let error = results[0].result.as_ref().expect_err(case);
        let expected = match case {
            "missing" => matches!(error, PostError::Open { .. }),
            "no epoch" => matches!(error, PostError::NoRoverData),
            _ => matches!(error, PostError::Read { .. } | PostError::FileKind { .. }),
        };
        assert!(expected, "{case}: {error}");
        assert!(
            !std::path::Path::new(&temp.name("9999.pos")).exists(),
            "{case}"
        );
        let report = results[1].result.as_ref().expect(case);
        assert_eq!(report.files, [temp.name("0759.pos")], "{case}");
        // The header names another rover file: the solution lines are those of C.
        let c = read_stable_or_original_text("post_key_0759_3040_2005040200.pos");
        assert_file(case, &body(&text_of(&temp, "0759.pos")), &body(&c));
    }
}

fn text_of(temp: &Temp, file: &str) -> String {
    text(&temp.name(file))
}

#[test]
fn a_missing_rover_file_gives_the_whole_file_of_c_for_the_other_station() {
    let temp = Temp::new("plan-first-missing");
    let key = two_rovers(
        "9999",
        "testdata/rinex/%r%n0.%yo",
        &temp.name("post_key_%r_%b_%Y%m%d%h.pos"),
    );
    let results = results(&key);
    assert!(results[0].result.is_err());
    let file = "post_key_0759_3040_2005040200.pos";
    assert_file(
        file,
        &text_of(&temp, file),
        &read_stable_or_original_text(file),
    );
}

#[test]
fn every_station_that_fails_has_its_error() {
    let temp = Temp::new("plan-all-fail");
    let mut key = two_rovers("9999", "testdata/rinex/%r%n0.%yo", &temp.name("%r.pos"));
    key.rovers = texts(&["9999", "8888"]);
    let results = results(&key);
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|one| one.result.is_err()));
    assert!(folder(&temp).is_empty());
}

#[test]
fn a_later_station_that_fails_has_its_error_after_the_report_of_the_first() {
    let temp = Temp::new("plan-second-fails");
    std::fs::write(temp.name("r_9999.obs"), "x").expect("made file");
    at_root();
    std::fs::copy(ROVER, temp.name("r_0759.obs")).expect("copy");
    let mut key = two_rovers("9999", &temp.name("r_%r.obs"), &temp.name("%r.pos"));
    key.rovers = texts(&["0759", "9999"]);
    let results = results(&key);
    assert!(results[0].result.is_ok());
    assert!(results[1].result.is_err());
}

/// The first station has no navigation file, and its rover file has the name of the output
/// of the second one.
#[test]
fn an_output_that_is_an_input_of_a_failed_station_is_refused() {
    let temp = Temp::new("plan-failed-input");
    at_root();
    let [rover, output] = ["r.obs", "r.obs.out"].map(|file| temp.name(file));
    std::fs::copy(ROVER, &rover).expect("copy");
    std::fs::copy(ROVER, &output).expect("copy");
    std::fs::copy(NAV, temp.name("r.obs.nav")).expect("copy");
    let mut key = template(&["%r"], &[], &["%r.nav"], "%r.out");
    key.rovers = vec![output.clone(), rover];
    let before = std::fs::read(&output).expect("input");
    let results = run_all(
        &plan(&key).expect("plan"),
        &BasePosition::Header,
        &super::output(),
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    assert!(matches!(results[0].result, Err(PostError::Open { .. })));
    let error = results[1].result.as_ref().expect_err("input");
    assert!(matches!(error, PostError::Output { .. }), "{error}");
    assert_eq!(std::fs::read(&output).expect("input"), before);
}

#[test]
fn a_writer_leaves_out_a_missing_hour_and_names_it() {
    let temp = Temp::new("plan-writer-hours");
    at_root();
    for hour in ["a", "c"] {
        std::fs::copy(ROVER, temp.name(&format!("r_{hour}.obs"))).expect("copy");
    }
    let mut hours = template(&[&temp.name("r_%H.obs")], &[], &[NAV], "");
    hours.span = span(Some(time(0.0, 0.0, 0.0)), Some(time(2.0, 0.0, 0.0)), 900.0);
    let runs = plan(&hours).expect("plan");
    let mut out = Vec::new();
    let report = run_planned_to_writer(
        &runs[0],
        &BasePosition::Header,
        &output(),
        &mut out,
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("run");
    assert_eq!(report.missing_files, [temp.name("r_b.obs")]);
    assert_eq!(report.rover_epochs, 4);
    // The lines are those of the run of a `.pos` file over the same plan.
    let mut file = hours.clone();
    file.output = temp.name("out.pos");
    single(&file).expect("run");
    assert_eq!(
        String::from_utf8(out).expect("text"),
        text_of(&temp, "out.pos")
    );
}

#[test]
fn a_stop_starts_no_further_file() {
    at_root();
    let temp = Temp::new("plan-stop-files");
    let key = two_rovers("3040", "testdata/rinex/%r%n0.%yo", &temp.name("%r.pos"));
    let (options, conf) = options("post_base_llh.conf");
    let results = run_all(
        &plan(&key).expect("plan"),
        &source(&conf),
        &output(),
        &mut |_, _, _| Ok(options.clone()),
        &mut |_| ControlFlow::Break(()),
    )
    .expect("results");
    assert_eq!(results.len(), 1);
    assert!(results[0].result.as_ref().expect("report").stopped);
    assert!(!std::path::Path::new(&temp.name("0759.pos")).exists());
}

/// The first session is left out with its mark, the second has data and no mark.
#[test]
fn marks_that_wait_for_a_session_with_data_are_written() {
    let temp = Temp::new("plan-first-skipped");
    let gone = |line: &str| {
        (29..35).any(|second| line.starts_with(&format!("> 2008 05 26 05 59 {second}.999")))
    };
    let rover = changed_rover(&temp, "", "> 2008 05 26 05 59 40.999", &gone);
    let reports = single(&mark_sessions(&rover, &temp.name("out.pos"), 36.0, 5.0)).expect("run");
    assert_eq!(reports[0].skipped.len(), 1);
    let events = temp.name("out_events.pos");
    assert_eq!(mark_seconds(&events), ["30.40"]);
    assert!(event_lines(&events)[0].contains("not valid"));
}

/// Only the last session has a mark, and it is left out: the events file is made at the
/// end, and not over an input.
#[test]
fn marks_of_a_last_session_without_data_make_the_events_file_at_the_end() {
    let temp = Temp::new("plan-last-skipped");
    let gone = |line: &str| {
        (34..40).any(|second| line.starts_with(&format!("> 2008 05 26 05 59 {second}.999")))
    };
    let rover = changed_rover(&temp, "", "> 2008 05 26 05 59 40.999", &gone);
    let mut sessions = mark_sessions(&rover, &temp.name("out.pos"), 39.0, 5.0);
    sessions.span.start = Some(made_time(31.0));
    let reports = single(&sessions).expect("run");
    assert_eq!(reports[0].skipped.len(), 1);
    let events = temp.name("out_events.pos");
    assert_eq!(reports[0].files, [temp.name("out.pos"), events.clone()]);
    assert!(event_lines(&events)[0].contains("not valid"));

    // The same with the rover file under the name of the events file.
    std::fs::remove_file(&events).expect("remove");
    std::fs::rename(&rover, &events).expect("rename");
    sessions.files.rover = vec![events.clone()];
    let before = std::fs::read(&events).expect("rover");
    let error = single(&sessions).expect_err("input");
    assert!(matches!(error, PostError::Output { .. }), "{error}");
    assert_eq!(std::fs::read(&events).expect("rover"), before);
}

/// A folder with the 30 s recording `site.obs` (with a made mark at 00:20:10) and the base
/// files `b_<minute>.obs` of `minutes`, and the plan of three sessions of 15 minutes over
/// them, whose output `site.pos` the rover pattern lists too.
fn site(temp: &Temp, minutes: &[&str]) -> PlanTemplate {
    at_root();
    let [rover, base, navigation] = MULTI;
    let text = std::fs::read_to_string(rover).expect("rover");
    let before = "> 2026 10 27 00 20 30.0000000";
    assert!(text.contains(before));
    let mark = format!("> 2026 10 27 00 20 10.0000000  5  0\n{before}");
    std::fs::write(temp.name("site.obs"), text.replace(before, &mark)).expect("made file");
    for minute in minutes {
        std::fs::copy(base, temp.name(&format!("b_{minute}.obs"))).expect("copy");
    }
    let mut sessions = template(
        &[&temp.name("site*")],
        &[&temp.name("b_%t.obs")],
        &[navigation],
        &temp.name("site.pos"),
    );
    sessions.span = span(
        Some(multi_time(0.0, 0.0)),
        Some(multi_time(44.0, 59.0)),
        0.0,
    );
    sessions.session = Some(900.0);
    sessions
}

/// The results of a relative run of a plan.
fn relative(
    template: &PlanTemplate,
    base: &BasePosition,
    prepare: &mut dyn FnMut() -> Result<(), PostError>,
) -> Vec<PlannedResult> {
    at_root();
    run_all(
        &plan(template).expect("plan"),
        base,
        &output(),
        &mut |_, _, _| {
            prepare()?;
            Ok(PostOptions::relative(RtkOptions::default()))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results")
}

/// The output is in the folder of a rover pattern: the marks of a session with no data are
/// read from the files that the call listed before the output was there.
#[test]
fn a_skipped_session_takes_its_rover_files_from_the_first_listing() {
    let temp = Temp::new("plan-r1");
    let sessions = site(&temp, &["00", "30"]);
    let results = relative(&sessions, &BasePosition::Header, &mut || Ok(()));
    assert_eq!(results.len(), 1);
    assert!(results[0].result.is_ok(), "{results:?}");
    assert_eq!(results[0].skipped.len(), 1);
    assert_eq!(
        results[0].skipped[0].span.start,
        Some(multi_time(15.0, 0.0))
    );
    let [_, _, navigation] = MULTI;
    let lines = |minute: f64, end: Time, base: &str, name: &str| {
        let mut files = PostFiles::default();
        files.rover = vec![temp.name("site.obs")];
        files.base = vec![temp.name(base)];
        files.navigation = vec![navigation.to_owned()];
        run_to_files(
            &files,
            &span(Some(multi_time(minute, 0.0)), Some(end), 0.0),
            &BasePosition::Header,
            &output(),
            &temp.name(name),
            &mut |_, _| Ok(PostOptions::relative(RtkOptions::default())),
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("run");
        body(&text_of(&temp, name))
    };
    assert_eq!(
        body(&text_of(&temp, "site.pos")),
        lines(0.0, multi_time(14.0, 59.975), "b_00.obs", "first.pos")
            + &lines(30.0, multi_time(44.0, 59.0), "b_30.obs", "third.pos")
    );
    let marks = event_lines(&temp.name("site_events.pos"));
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert!(marks[0].contains("not valid"), "{marks:?}");
}

/// A station file that is not there is an error of the output, not a session with no data.
#[test]
fn a_missing_station_file_is_an_error() {
    let temp = Temp::new("plan-r2");
    let sessions = site(&temp, &["15", "30"]);
    let station = temp.name("stations.pos");
    let base = BasePosition::StationFile(station.clone());
    let results = relative(&sessions, &base, &mut || Ok(()));
    let error = results[0].result.as_ref().expect_err("station file");
    assert!(
        matches!(error, PostError::Open { name, .. } if *name == station),
        "{error}"
    );
    assert_eq!(results[0].skipped.len(), 1);
    assert_eq!(results[0].skipped[0].span.start, Some(multi_time(0.0, 0.0)));
    assert!(results[0].files.is_empty());
    assert!(!std::path::Path::new(&temp.name("site.pos")).exists());
}

#[test]
fn a_joined_plan_that_goes_back_in_time_is_refused() {
    at_root();
    let temp = Temp::new("plan-r6");
    let name = temp.name("out.pos");
    let mut sessions = two_sessions(&name);
    sessions.span = span(
        Some(time(0.0, 0.0, 0.0)),
        Some(time(0.0, 44.0, 59.0)),
        150.0,
    );
    sessions.session = Some(900.0);
    let mut runs = plan(&sessions).expect("plan");
    sessions.span.start = Some(time(0.0, 5.0, 0.0));
    sessions.session = Some(600.0);
    runs.extend(plan(&sessions).expect("plan"));
    let error = run_all(
        &runs,
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect_err("one output twice");
    assert!(matches!(error, PostError::SameOutput { .. }), "{error}");
    assert!(!std::path::Path::new(&name).exists());
}

/// A single point run does not read the station file; no output of the call writes over it.
#[test]
fn a_single_point_run_does_not_write_over_the_station_file() {
    at_root();
    let temp = Temp::new("plan-r7");
    let name = temp.name("stations.pos");
    std::fs::write(&name, "made station file\n").expect("made file");
    let run = two_sessions(&name);
    let results = run_all(
        &plan(&run).expect("plan"),
        &BasePosition::StationFile(name.clone()),
        &output(),
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    let error = results[0].result.as_ref().expect_err("input");
    assert!(matches!(error, PostError::Output { .. }), "{error}");
    assert_eq!(text(&name), "made station file\n");
}

/// What `prepare` gives for the second session says whether that session is left out.
#[test]
fn prepare_can_say_that_a_session_has_no_data() {
    let not_found = || PostError::Open {
        name: "made".to_owned(),
        error: std::io::Error::from(std::io::ErrorKind::NotFound),
    };
    for skips in [true, false] {
        let temp = Temp::new(&format!("plan-r3-{skips}"));
        let sessions = site(&temp, &["00", "15", "30"]);
        let mut calls = 0;
        let results = relative(&sessions, &BasePosition::Header, &mut || {
            calls += 1;
            match (calls, skips) {
                (2, true) => Err(PostError::NoNavigationData),
                (2, false) => Err(not_found()),
                _ => Ok(()),
            }
        });
        let one = &results[0];
        assert_eq!(one.files.first(), Some(&temp.name("site.pos")));
        let solutions = body(&text_of(&temp, "site.pos"));
        let last = solutions.lines().last().expect("lines");
        // The time of the week of 00:00:00 of that day is 172800 s.
        let tow: f64 = last
            .split_whitespace()
            .nth(1)
            .expect("tow")
            .parse()
            .expect("tow");
        if skips {
            assert!(one.result.is_ok(), "{one:?}");
            assert_eq!(one.skipped.len(), 1);
            assert!(tow >= 172800.0 + 1800.0, "{last}");
        } else {
            assert!(matches!(one.result, Err(PostError::Open { .. })), "{one:?}");
            assert!(one.skipped.is_empty());
            // The first session takes the epoch of 00:15:00.
            assert!(tow <= 172800.0 + 900.0, "{last}");
        }
    }
}

/// `prepare` gets the run that it gives the options of, before the observer of that run.
#[test]
fn prepare_gets_the_runs_in_the_order_of_the_plan() {
    at_root();
    let temp = Temp::new("plan-r5");
    let mut key = two_rovers("3040", "testdata/rinex/%r%n0.%yo", &temp.name("%r.pos"));
    key.session = Some(1800.0);
    key.span.end = Some(time(0.0, 59.0, 59.0));
    let runs = plan(&key).expect("plan");
    let (options, conf) = options("post_base_llh.conf");
    let mut seen: Vec<(String, Option<Time>)> = Vec::new();
    run_all(
        &runs,
        &source(&conf),
        &output(),
        &mut |run, _, _| {
            seen.push((run.output().to_owned(), run.span().start));
            Ok(options.clone())
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    // The files are done one after the other, each with its sessions.
    let of = |file: &str| {
        let output = temp.name(file);
        let here = runs.iter().filter(move |run| run.output() == output);
        here.map(|run| (run.output().to_owned(), run.span().start))
    };
    let expected: Vec<_> = of("3040.pos").chain(of("0759.pos")).collect();
    assert_eq!(expected.len(), runs.len());
    assert_eq!(seen, expected);
}

/// `prepare` can end the whole call: no further station is run and no file is made.
#[test]
fn a_stop_of_prepare_starts_no_further_station() {
    at_root();
    let temp = Temp::new("plan-prepare-stops");
    let key = two_rovers("3040", "testdata/rinex/%r%n0.%yo", &temp.name("%r.pos"));
    let mut asked = 0;
    let results = run_all(
        &plan(&key).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| {
            asked += 1;
            Err(PostError::Stopped("by hand".to_owned()))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    assert_eq!((asked, results.len()), (1, 1));
    let error = results[0].result.as_ref().expect_err("stopped");
    assert_eq!(error.to_string(), "by hand");
    assert!(folder(&temp).is_empty());
}

/// A span of 200 days with no session length stays one run.
#[test]
fn a_long_span_with_no_session_length_is_one_run() {
    let mut long = template(&[ROVER], &[], &[NAV], "out.pos");
    let start = time(0.0, 0.0, 0.0);
    long.span = span(Some(start), Some(start + 200.0 * 86_400.0), 0.0);
    let runs = plan(&long).expect("plan");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].span(), long.span);
}

/// The second session has no base file, so it is left out, and its rover file is read for
/// its marks: what stops that reading is the error of the output.
#[test]
fn a_bad_rover_file_of_a_skipped_session_is_an_error() {
    let temp = Temp::new("plan-skipped-rover");
    let mut hours = two_hours(&temp);
    let [_, _, navigation] = MARKED;
    std::fs::copy(navigation, temp.name("r_g.obs")).expect("copy");
    std::fs::copy(temp.name("r_f.obs"), temp.name("b_f.obs")).expect("copy");
    hours.files.base = vec![temp.name("b_%H.obs")];
    hours.output = temp.name("out.pos");
    let error = single(&hours).expect_err("kind of file");
    assert!(matches!(error, PostError::FileKind { .. }), "{error}");
}

/// The rover has marks and no session has its base file: no file is made.
#[test]
fn marks_with_no_session_that_ran_make_no_events_file() {
    let temp = Temp::new("plan-no-session");
    let rover = border_mark(&temp);
    let mut sessions = mark_sessions(&rover, &temp.name("out.pos"), 49.0, 10.0);
    sessions.files.base = vec![temp.name("none.obs")];
    let results = run_all(
        &plan(&sessions).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| Ok(PostOptions::single(SppOptions::default())),
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    assert_eq!(results[0].skipped.len(), 2);
    assert!(results[0].result.is_err());
    assert!(results[0].files.is_empty());
    assert!(!std::path::Path::new(&temp.name("out_events.pos")).exists());
}

/// The first session has no mark, the second is left out with one, and the events file
/// cannot be made: a folder has its name. When the third session fails too, its error is
/// the result.
#[test]
fn the_error_of_a_session_goes_out_when_the_events_file_fails_too() {
    let temp = Temp::new("plan-two-errors");
    let gone = |line: &str| {
        (34..40).any(|second| line.starts_with(&format!("> 2008 05 26 05 59 {second}.999")))
    };
    let rover = changed_rover(&temp, "", "> 2008 05 26 05 59 40.999", &gone);
    let mut sessions = mark_sessions(&rover, &temp.name("out.pos"), 44.0, 5.0);
    sessions.span.start = Some(made_time(31.0));
    let events = temp.name("out_events.pos");
    std::fs::create_dir(&events).expect("folder");
    for third_fails in [false, true] {
        let mut calls = 0;
        let results = run_all(
            &plan(&sessions).expect("plan"),
            &BasePosition::Header,
            &output(),
            &mut |_, _, _| {
                calls += 1;
                if third_fails && calls == 2 {
                    return Err(PostError::Refused("third session".to_owned()));
                }
                Ok(PostOptions::single(SppOptions::default()))
            },
            &mut |_| ControlFlow::Continue(()),
        )
        .expect("results");
        assert_eq!(results[0].skipped.len(), 1);
        let error = results[0].result.as_ref().expect_err("an error");
        if third_fails {
            assert!(matches!(error, PostError::Refused(_)), "{error}");
        } else {
            assert!(matches!(error, PostError::Output { .. }), "{error}");
        }
    }
}

/// The base file of the second hour is there when the call lists it and gone when it is
/// read.
#[test]
fn a_listed_file_that_is_gone_later_is_an_error() {
    let temp = Temp::new("plan-gone");
    let mut hours = two_hours(&temp);
    hours.output = temp.name("out.pos");
    for hour in ["f", "g"] {
        std::fs::copy(temp.name("r_f.obs"), temp.name(&format!("b_{hour}.obs"))).expect("copy");
    }
    hours.files.base = vec![temp.name("b_%H.obs")];
    let second = temp.name("b_g.obs");
    let results = run_all(
        &plan(&hours).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| {
            let _ = std::fs::remove_file(&second);
            Ok(PostOptions::single(SppOptions::default()))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    let error = results[0].result.as_ref().expect_err("gone");
    assert!(
        matches!(error, PostError::Open { name, .. } if *name == second),
        "{error}"
    );
    assert!(results[0].skipped.is_empty());
    assert_eq!(results[0].files.first(), Some(&temp.name("out.pos")));
}

/// Three sessions of 10 minutes over the 30 s recording, from 00:10:00: the epochs
/// 00:20:00 and 00:30:00 are in two of them.
fn ten_minutes(output: &str) -> PlanTemplate {
    let [rover, base, navigation] = MULTI;
    let mut sessions = template(&[rover], &[base], &[navigation], output);
    sessions.span = span(
        Some(multi_time(10.0, 0.0)),
        Some(multi_time(39.0, 59.0)),
        0.0,
    );
    sessions.session = Some(600.0);
    sessions
}

/// Runs a plan with a status file; `prepare` gets the number of the run, from 1.
fn border_runs(
    template: &PlanTemplate,
    prepare: &dyn Fn(usize, &mut PosOptions) -> PostOptions,
) -> Vec<Done> {
    at_root();
    let mut output = output();
    output.status = Some(StatusLevel::Residual);
    let mut calls = 0;
    run_all(
        &plan(template).expect("plan"),
        &BasePosition::Header,
        &output,
        &mut |_, _, pos| {
            calls += 1;
            Ok(prepare(calls, pos))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .and_then(reports)
    .expect("run")
}

/// The time of a solution line.
fn time_of(line: &str) -> Vec<&str> {
    line.split_whitespace().take(2).collect()
}

/// The lines of the sessions one after the other, with one line for each time that two
/// neighbors share: that of the session that ends, or that of the new one when the session
/// that ends ran backward. Also how many lines are left out.
fn joined(sessions: &[String], backward: &[bool]) -> (String, usize) {
    let times: Vec<Vec<Vec<&str>>> = sessions
        .iter()
        .map(|session| session.lines().map(time_of).collect())
        .collect();
    let (mut text, mut left) = (String::new(), 0);
    for (index, session) in sessions.iter().enumerate() {
        for line in session.split_inclusive('\n') {
            let time = time_of(line);
            let from_before = index > 0 && !backward[index - 1] && times[index - 1].contains(&time);
            let from_next = backward[index]
                && times
                    .get(index + 1)
                    .is_some_and(|next| next.contains(&time));
            if from_before || from_next {
                left += 1;
            } else {
                text.push_str(line);
            }
        }
    }
    (text, left)
}

/// One file for all sessions of `template` against a file for each, named `each`, which
/// keeps its own lines: the runs are the same, so every line but a doubled one is equal.
/// The status file has all.
fn check_one_file(
    name: &str,
    template: &dyn Fn(&Temp, &str) -> PlanTemplate,
    each: &str,
    files: &[&str],
    backward: &[bool],
    left_out: usize,
    prepare: &dyn Fn(usize, &mut PosOptions) -> PostOptions,
) {
    let temp = Temp::new(name);
    let apart = border_runs(&template(&temp, &temp.name(each)), prepare);
    let one = border_runs(&template(&temp, &temp.name("one.pos")), prepare);
    let bodies: Vec<String> = files.iter().map(|f| body(&text_of(&temp, f))).collect();
    let (expected, left) = joined(&bodies, backward);
    assert_eq!(left, left_out, "{name}");
    assert_eq!(body(&text_of(&temp, "one.pos")), expected, "{name}");
    let sum = |count: fn(&Done) -> usize| apart.iter().map(count).sum::<usize>();
    assert_eq!(one[0].solutions, sum(|r| r.solutions) - left_out, "{name}");
    assert_eq!(one[0].rover_epochs, sum(|r| r.rover_epochs), "{name}");
    let status: String = files
        .iter()
        .map(|f| text_of(&temp, &format!("{f}.stat")))
        .collect();
    assert_eq!(text_of(&temp, "one.pos.stat"), status, "{name}");
}

/// [`check_one_file`] for the sessions of [`ten_minutes`].
fn check_borders(
    name: &str,
    backward: [bool; 3],
    left_out: usize,
    prepare: &dyn Fn(usize, &mut PosOptions) -> PostOptions,
) {
    check_one_file(
        name,
        &|_, output| ten_minutes(output),
        "s_%h%M.pos",
        &["s_0010.pos", "s_0020.pos", "s_0030.pos"],
        &backward,
        left_out,
        prepare,
    );
}

#[test]
fn each_kind_of_run_has_one_line_at_each_border() {
    for (name, direction) in [
        ("plan-border-forward", Direction::Forward),
        ("plan-border-backward", Direction::Backward),
        ("plan-border-combined", Direction::Combined),
    ] {
        let backward = [direction == Direction::Backward; 3];
        check_borders(name, backward, 2, &|_, _| {
            let mut options = PostOptions::relative(RtkOptions::default());
            options.direction = direction;
            options
        });
    }
}

/// The line of a static run stands for its whole session, so none is left out.
#[test]
fn a_static_run_with_one_line_keeps_the_line_of_each_session() {
    check_borders("plan-border-static", [false; 3], 0, &|_, _| {
        let mut rtk = RtkOptions::default();
        rtk.mode = RtkMode::Static;
        let mut options = PostOptions::relative(rtk);
        options.one_solution = true;
        options
    });
}

/// The session before has no line for 00:20:00, without a solution or by the limit of the
/// deviation: the line of the new session stays. The border at 00:30:00 has one line.
#[test]
fn the_line_of_the_new_session_stays_when_the_one_before_has_none() {
    check_borders("plan-border-no-solution", [false; 3], 1, &|run, _| {
        let mut spp = SppOptions::default();
        // The first of the three runs of a call solves nothing.
        if run % 3 == 1 {
            spp.systems = Vec::new();
        }
        PostOptions::single(spp)
    });
    check_borders("plan-border-limit", [false; 3], 1, &|run, pos| {
        if run % 3 == 1 {
            pos.max_deviation = Some(1e-9);
        }
        PostOptions::single(SppOptions::default())
    });
}

/// The new session has no line for 00:20:00 by the limit of the deviation: the line of the
/// session that ends stays, and both solutions are counted.
#[test]
fn a_solution_with_no_line_in_the_new_session_stays_counted() {
    check_borders("plan-border-limit-new", [false; 3], 0, &|run, pos| {
        if run % 3 == 2 {
            pos.max_deviation = Some(1e-9);
        }
        PostOptions::single(SppOptions::default())
    });
}

/// The second of the three sessions is left out, so the two others share no epoch.
#[test]
fn a_skipped_session_leaves_the_lines_of_its_neighbours() {
    let temp = Temp::new("plan-border-skipped");
    at_root();
    let mut calls = 0;
    let results = run_all(
        &plan(&ten_minutes(&temp.name("one.pos"))).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| {
            calls += 1;
            if calls == 2 {
                return Err(PostError::NoNavigationData);
            }
            Ok(PostOptions::single(SppOptions::default()))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    assert_eq!(results[0].skipped.len(), 1);
    let report = results[0].result.as_ref().expect("report");
    assert_eq!((report.solutions, report.rover_epochs), (41, 41));
}

/// Two rovers in one call, each with its own file: each has one line at each border.
#[test]
fn each_station_of_a_call_has_one_line_at_each_border() {
    let temp = Temp::new("plan-border-stations");
    at_root();
    let [rover, _, _] = MULTI;
    for station in ["a", "b"] {
        std::fs::copy(rover, temp.name(&format!("{station}.obs"))).expect("copy");
    }
    let mut call = ten_minutes(&temp.name("%r.pos"));
    call.files.rover = vec![temp.name("%r.obs")];
    call.files.base.clear();
    call.rovers = texts(&["a", "b"]);
    let done = single(&call).expect("run");
    let counts: Vec<_> = done.iter().map(|r| (r.solutions, r.rover_epochs)).collect();
    assert_eq!(counts, [(60, 62), (60, 62)]);
}

/// Sessions of 10 s from 05:59:30: the epoch 05:59:39.999, just before the start of the
/// second one, is in both.
#[test]
fn an_epoch_just_before_a_border_has_one_line() {
    let [rover, _, _] = MARKED;
    check_one_file(
        "plan-border-before",
        &|_, output| mark_sessions(rover, output, 49.0, 10.0),
        "s_%S.pos",
        &["s_30.pos", "s_40.pos"],
        &[false; 2],
        1,
        &|_, _| PostOptions::single(SppOptions::default()),
    );
}

/// The rover of `MARKED` with a made up copy of the epoch 05:59:39.999 at 05:59:39.985.
fn twice_before_the_border(temp: &Temp) -> String {
    at_root();
    let [rover, _, _] = MARKED;
    let text = std::fs::read_to_string(rover).expect("rover");
    let start = text.find("> 2008 05 26 05 59 39.9990000").expect("epoch");
    let first = text[start..].lines().next().expect("epoch line");
    // An epoch line has the count of its satellite lines.
    let count = first.split_whitespace().nth(8).expect("count");
    let count: usize = count.parse().expect("count");
    let block: String = text[start..]
        .split_inclusive('\n')
        .take(1 + count)
        .collect();
    let copy = block.replacen("39.9990000", "39.9850000", 1);
    let name = temp.name("twice.obs");
    let made = format!("{}{copy}{}", &text[..start], &text[start..]);
    std::fs::write(&name, made).expect("made file");
    name
}

/// Two epochs less than 0.025 s before a start are both in the two sessions, also the one
/// that is not the last of the session that ends.
#[test]
fn two_epochs_that_sessions_share_have_one_line_each() {
    check_one_file(
        "plan-border-two",
        &|temp, output| mark_sessions(&twice_before_the_border(temp), output, 49.0, 10.0),
        "s_%S.pos",
        &["s_30.pos", "s_40.pos"],
        &[false; 2],
        2,
        &|_, _| PostOptions::single(SppOptions::default()),
    );
}

/// The options of a relative run in `direction`.
fn relative_to(direction: Direction) -> PostOptions {
    let mut options = PostOptions::relative(RtkOptions::default());
    options.direction = direction;
    options
}

/// The lines of the C program for the epochs on the two borders, each from a session that
/// runs backward and starts there (`commands.txt`, section 65).
const C_BORDERS: [&str; 2] = [
    "2442 174000.000  -35.315525860  149.010055463   799.8484   1  35   0.0028   0.0027   \
     0.0069   0.0004  -0.0005   0.0010   0.00   11.7",
    "2442 174600.000  -35.315525866  149.010055470   799.8489   1  36   0.0026   0.0026   \
     0.0070  -0.0002  -0.0007  -0.0006   0.00   12.6",
];

#[test]
fn a_backward_run_has_the_line_of_the_new_session_at_each_border() {
    let temp = Temp::new("plan-border-backward-c");
    let (mut options, conf) = options("rtk_multi_ar_kin.conf");
    options.direction = Direction::Backward;
    at_root();
    run_all(
        &plan(&ten_minutes(&temp.name("one.pos"))).expect("plan"),
        &source(&conf),
        &output(),
        &mut |_, _, _| Ok(options.clone()),
        &mut |_| ControlFlow::Continue(()),
    )
    .and_then(reports)
    .expect("run");
    let text = text_of(&temp, "one.pos");
    for c in C_BORDERS {
        let time = time_of(c);
        let found: Vec<&str> = text.lines().filter(|line| time_of(line) == time).collect();
        assert_eq!(found.len(), 1, "{found:?}");
        assert_line("border", found[0], c);
    }
}

/// The second session has no line, so the lines of the first one all stay in their places.
#[test]
fn a_backward_line_stays_when_the_new_session_has_none() {
    let backward = [true; 3];
    check_borders("plan-back-no-solution", backward, 0, &|run, _| {
        let mut rtk = RtkOptions::default();
        if run % 3 == 2 {
            rtk.systems = Vec::new();
        }
        let mut options = PostOptions::relative(rtk);
        options.direction = Direction::Backward;
        options
    });
    check_borders("plan-back-limit", backward, 0, &|run, pos| {
        if run % 3 == 2 {
            pos.max_deviation = Some(1e-9);
        }
        relative_to(Direction::Backward)
    });
}

/// The direction of the session that ends decides, not that of the new one.
#[test]
fn sessions_of_two_directions_have_one_line_at_each_border() {
    check_borders("plan-back-mixed", [true, false, true], 2, &|run, _| {
        relative_to(if run % 3 == 2 {
            Direction::Forward
        } else {
            Direction::Backward
        })
    });
}

/// A single point run is forward, whatever the direction says. The second session writes
/// velocities too, so that its line of an epoch differs from that of a neighbor.
#[test]
fn a_single_point_run_keeps_the_line_of_the_session_that_ends() {
    check_borders("plan-back-single", [false; 3], 2, &|run, pos| {
        pos.velocity = run % 3 == 2;
        let mut options = PostOptions::single(SppOptions::default());
        options.direction = Direction::Backward;
        options
    });
}

/// The files of the three sessions apart, and the call for one file in which `prepare`
/// gets the number of the run and the observer says where to stop.
fn backward_call(
    temp: &Temp,
    prepare: &dyn Fn(usize) -> Result<PostOptions, PostError>,
    stop_at: usize,
) -> (Vec<String>, PlannedResult) {
    border_runs(&ten_minutes(&temp.name("s_%h%M.pos")), &|_, _| {
        relative_to(Direction::Backward)
    });
    let apart = ["s_0010.pos", "s_0020.pos", "s_0030.pos"]
        .map(|file| body(&text_of(temp, file)))
        .to_vec();
    let calls = std::cell::Cell::new(0);
    let mut results = run_all(
        &plan(&ten_minutes(&temp.name("one.pos"))).expect("plan"),
        &BasePosition::Header,
        &output(),
        &mut |_, _, _| {
            calls.set(calls.get() + 1);
            prepare(calls.get())
        },
        &mut |_| {
            if calls.get() == stop_at {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        },
    )
    .expect("results");
    (apart, results.remove(0))
}

/// The lines of a backward session wait for the next one and are written when there is
/// none: that session is left out, or the observer or `prepare` ends the call there.
#[test]
fn the_lines_of_a_backward_session_are_never_lost() {
    let backward = |_| Ok(relative_to(Direction::Backward));
    let temp = Temp::new("plan-back-skipped");
    let (apart, result) = backward_call(
        &temp,
        &|run| match run {
            2 => Err(PostError::NoNavigationData),
            _ => Ok(relative_to(Direction::Backward)),
        },
        0,
    );
    let report = result.result.expect("report");
    assert_eq!((report.solutions, report.rover_epochs), (41, 41));
    let expected = format!("{}{}", apart[0], apart[2]);
    assert_eq!(body(&text_of(&temp, "one.pos")), expected);

    let temp = Temp::new("plan-back-stopped");
    let (apart, result) = backward_call(&temp, &backward, 2);
    assert!(result.result.expect("report").stopped);
    let text = body(&text_of(&temp, "one.pos"));
    assert!(text.starts_with(&apart[0]), "{text}");
    // The epoch of the second session before the observer stopped it.
    assert_eq!(text.lines().count(), apart[0].lines().count() + 1);

    let temp = Temp::new("plan-back-refused");
    let (apart, result) = backward_call(
        &temp,
        &|run| match run {
            1 => Ok(relative_to(Direction::Backward)),
            _ => Err(PostError::Refused("no".into())),
        },
        0,
    );
    assert!(matches!(result.result, Err(PostError::Refused(_))));
    assert_eq!(body(&text_of(&temp, "one.pos")), apart[0]);
}

/// The status file of one call is a pipe whose reader goes away when the second session
/// starts, so that session ends in a write error while it is solved. The first session
/// ran backward: its lines still waited and go out all the same.
#[cfg(unix)]
#[test]
fn an_error_in_the_next_session_does_not_lose_the_waiting_lines() {
    let temp = Temp::new("plan-back-status-error");
    at_root();
    border_runs(&ten_minutes(&temp.name("s_%h%M.pos")), &|_, _| {
        relative_to(Direction::Backward)
    });
    let status = temp.name("one.pos.stat");
    let made = std::process::Command::new("mkfifo").arg(&status).status();
    assert!(made.expect("mkfifo").success());
    let mut both_ends = std::fs::File::options();
    let mut reader = Some(
        both_ends
            .read(true)
            .write(true)
            .open(&status)
            .expect("pipe"),
    );
    let mut calls = 0;
    let mut output = output();
    // The states of one session fit in the buffer of the writer, those of two do not.
    output.status = Some(StatusLevel::State);
    let mut results = run_all(
        &plan(&ten_minutes(&temp.name("one.pos"))).expect("plan"),
        &BasePosition::Header,
        &output,
        &mut |_, _, _| {
            calls += 1;
            if calls == 2 {
                reader = None;
            }
            Ok(relative_to(Direction::Backward))
        },
        &mut |_| ControlFlow::Continue(()),
    )
    .expect("results");
    let error = results.remove(0).result.expect_err("no reader");
    assert!(
        matches!(&error, PostError::Write { name: Some(name), .. } if *name == status),
        "{error}"
    );
    assert_eq!(
        body(&text_of(&temp, "one.pos")),
        body(&text_of(&temp, "s_0010.pos"))
    );
}
