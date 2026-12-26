//! Finite-result and refusal-state laws, no positioning accuracy claim.
//! Public GPS input supplies working context. Small generated changes and extreme
//! replacements are made-up inputs; no result is compared with stored C output.

use super::{
    rtk_harness::{RtkRun, read_rtk_run},
    runner::check,
};
use rtklib2_core::Error;
use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::rtk::{AmbiguityMode, Rtk, RtkEvent, RtkOptions};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Solution, SolutionStatus, Spp, SppOptions};

fn finite_solution(solution: &Solution) {
    assert!(solution.time.frac().is_finite());
    assert!(solution.position.as_array().iter().all(|v| v.is_finite()));
    assert!(solution.clock_bias.is_finite());
    assert!(solution.covariance.iter().flatten().all(|v| v.is_finite()));
    assert!(solution.time_offsets.iter().all(|v| v.offset.is_finite()));
    assert!(
        solution
            .age
            .into_iter()
            .chain(solution.ratio)
            .all(f64::is_finite)
    );
    if let Some(velocity) = &solution.velocity {
        assert!(velocity.ecef.iter().all(|v| v.is_finite()));
        assert!(velocity.covariance.iter().flatten().all(|v| v.is_finite()));
        assert!(velocity.clock_drift.into_iter().all(f64::is_finite));
    }
}

fn g07(epoch: &mut ObsEpoch) -> &mut SignalObs {
    let sat = Satellite::new(System::Gps, 7).unwrap();
    let record = epoch
        .satellites
        .iter_mut()
        .find(|r| r.satellite == sat)
        .unwrap();
    assert_eq!(
        record
            .pseudorange(0, epoch.code_selection.as_ref())
            .map(|s| s.0),
        Some(Code::L1C)
    );
    record
        .signals
        .iter_mut()
        .find(|s| s.code == Code::L1C)
        .unwrap()
}

fn assert_refusal(run: &RtkRun, before: &Rtk, after: &mut Rtk) {
    assert_eq!(after.events(), [RtkEvent::NotFinite]);
    assert!(after.double_differences().is_empty());
    assert!(after.baseline_residuals().is_empty());
    assert_eq!(after.states(), before.states());
    assert_eq!(after.satellites(), before.satellites());
    let mut skipped = before.clone();
    let empty = ObsEpoch {
        time: run.rover[2].time,
        satellites: Vec::new(),
        code_selection: None,
    };
    // Both calls clear only per-call diagnostics, before full carried-state compare.
    for engine in [&mut *after, &mut skipped] {
        assert_eq!(
            engine.solve(&empty, &empty, &run.base_position, &run.nav),
            Err(Error::NoObservations)
        );
    }
    assert_eq!(format!("{after:?}"), format!("{skipped:?}"));
    let next = after.solve(
        &run.rover[2],
        &run.engine_base(2),
        &run.base_position,
        &run.nav,
    );
    let expected = skipped.solve(
        &run.rover[2],
        &run.engine_base(2),
        &run.base_position,
        &run.nav,
    );
    finite_solution(expected.as_ref().expect("next valid epoch"));
    assert_eq!(next, expected);
    assert_eq!(format!("{after:?}"), format!("{skipped:?}"));
}

#[test]
fn generated_observations_keep_success_finite_and_refusal_atomic() {
    let run = read_rtk_run("gps_nodyn");
    check(8, 0x736f_6c76, 1_u16..9, |q| {
        let mut valid = run.rover[1].clone();
        let signal = g07(&mut valid);
        signal.pseudorange = Some(signal.pseudorange.unwrap() + f64::from(q) / 64.0);
        signal.phase = Some(signal.phase.unwrap() + f64::from(q) / 4096.0);
        for record in &mut valid.satellites {
            let selected = record
                .pseudorange(0, valid.code_selection.as_ref())
                .map(|s| s.0);
            for signal in &mut record.signals {
                if Some(signal.code) == selected {
                    signal.doppler = Some(1000.0 + f64::from(q) / 8.0);
                    signal.snr = Some(40.0 + f64::from(q) / 4.0);
                }
            }
        }
        let single = Spp::new(SppOptions::default())
            .solve(&valid, &run.nav)
            .expect("generated valid SPP");
        finite_solution(&single);
        assert!(single.velocity.is_some());
        let empty = ObsEpoch {
            time: valid.time,
            satellites: Vec::new(),
            code_selection: None,
        };
        assert_eq!(
            Spp::new(SppOptions::default()).solve(&empty, &run.nav),
            Err(Error::NoObservations)
        );
        for dynamics in [false, true] {
            let mut options = RtkOptions::default();
            options.dynamics = dynamics;
            options.ambiguity.mode = AmbiguityMode::Off;
            options.systems = run.systems.clone();
            let mut initialized = Rtk::new(options).unwrap();
            let first = initialized
                .solve(
                    &run.rover[0],
                    &run.engine_base(0),
                    &run.base_position,
                    &run.nav,
                )
                .expect("initial RTK epoch");
            assert_eq!(first.status, SolutionStatus::Float);
            finite_solution(&first);
            let mut positive = initialized.clone();
            let solution = positive
                .solve(&valid, &run.engine_base(1), &run.base_position, &run.nav)
                .expect("generated valid RTK");
            assert_eq!(solution.status, SolutionStatus::Float);
            finite_solution(&solution);
            assert!(solution.velocity.is_some());
            let mut no_observations = initialized.clone();
            assert_eq!(
                no_observations.solve(&empty, &empty, &run.base_position, &run.nav),
                Err(Error::NoObservations)
            );
            assert!(no_observations.events().is_empty());
            assert_eq!(no_observations.states(), initialized.states());
            assert_eq!(no_observations.satellites(), initialized.satellites());
            for field in 0..4 {
                for bad in [
                    f64::NAN,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::MAX,
                    f64::MIN,
                ] {
                    for in_base in [false, true] {
                        let mut rover = valid.clone();
                        let mut base = run.engine_base(1);
                        let signal = g07(if in_base { &mut base } else { &mut rover });
                        match field {
                            0 => signal.pseudorange = Some(bad),
                            1 => signal.phase = Some(bad),
                            2 => signal.doppler = Some(bad),
                            3 => signal.snr = Some(bad),
                            _ => unreachable!(),
                        }
                        if !in_base {
                            let single = Spp::new(SppOptions::default()).solve(&rover, &run.nav);
                            if field == 0 && !bad.is_finite() {
                                assert!(single.is_err());
                                assert_ne!(single, Err(Error::NoObservations));
                            }
                            if let Ok(solution) = single {
                                finite_solution(&solution);
                            }
                        }
                        let mut engine = initialized.clone();
                        let result = engine.solve(&rover, &base, &run.base_position, &run.nav);
                        if !bad.is_finite() {
                            assert_eq!(result, Err(Error::NotFinite));
                        }
                        if result == Err(Error::NotFinite) {
                            assert_refusal(&run, &initialized, &mut engine);
                        } else if let Ok(solution) = result {
                            finite_solution(&solution);
                        }
                    }
                }
            }
        }
        Ok(())
    });
}
