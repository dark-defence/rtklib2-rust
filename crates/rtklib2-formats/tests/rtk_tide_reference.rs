//! The residuals of the fixed solution with tides against the C program.
//!
//! `testdata/reference/rtk_tides_ar7.pos` and `.pos.stat` are the output of RTKLIB-EX
//! (commit 62d4677, unchanged) for all three tides and a continuous integer search
//! (`testdata/reference/commands.txt`, section 73). In an epoch with a fixed solution the
//! values `resp` and `resc` of `$SAT` are those of the pass with the fixed integers.

mod common;
mod rtk_harness;

use common::{
    STAT_RESIDUAL_BOUND, conf_entries, conf_value, parse_pos_lines, parse_stat, read_bytes,
    read_reference_text,
};
use rtk_harness::{RtkRun, base_pairs, navsys_systems, pair_options, read_obs_step};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::earth::EarthOrientationTable;
use rtklib2_core::rtk::{DoubleDifferencePass, ResidualKind, Rtk};
use rtklib2_core::spp::SolutionStatus;
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::erp::read_erp;
use rtklib2_formats::rinex::read_nav_file;

fn run_of_the_files() -> RtkRun {
    let conf = conf_entries(&read_reference_text("rtk_tides_ar7.conf"));
    assert_eq!(conf_value(&conf, "pos1-tidecorr").trim(), "7");
    let base_position = ["ant2-pos1", "ant2-pos2", "ant2-pos3"]
        .map(|key| conf_value(&conf, key).trim().parse().expect("a number"));
    let mask = conf_value(&conf, "pos1-navsys").trim().parse().unwrap();
    let rover = read_obs_step("tides/longa.obs", None);
    let base = read_obs_step("tides/longb.obs", None);
    let stations = [rover.station, base.station];
    let nav = common::testdata("rinex/STR100AUS_R_20263000000_01D_MN.rnx");
    RtkRun {
        systems: navsys_systems(mask),
        pairs: base_pairs(&rover.epochs, &base.epochs, false),
        rover: rover.epochs,
        base: base.epochs,
        nav: read_nav_file(nav).expect("navigation file"),
        base_position: EcefPosition::from_raw(base_position),
        conf,
        stations,
    }
}

/// An engine with the files of the three tides of the run.
fn engine(run: &RtkRun) -> Rtk {
    let mut options = pair_options(run);
    options.tides.solid = true;
    options.tides.ocean = true;
    options.tides.pole = true;
    let records = ["tides/eop2026_1.erp", "tides/eop2026_2.erp"]
        .into_iter()
        .flat_map(|name| read_erp(read_bytes(name).as_slice()).unwrap())
        .collect();
    options.tides.earth_orientation = EarthOrientationTable::try_new(records).unwrap();
    let loading = |station: &str| {
        let file = read_bytes("tides/loading.blq");
        let found = find_ocean_loading(file.as_slice(), station).unwrap();
        Some(found.expect("station of the file"))
    };
    options.ocean_loading_rover = loading("LONGA");
    options.ocean_loading_base = loading("LONGB");
    Rtk::new(options).expect("options")
}

/// Each residual of the pass with the fixed integers equals that of C. Without the tides in
/// this pass they differ by up to 0.18 m.
#[test]
fn residuals_of_the_fixed_solution() {
    let run = run_of_the_files();
    let lines = parse_pos_lines(&read_reference_text("rtk_tides_ar7.pos"));
    let status = parse_stat(&read_reference_text("rtk_tides_ar7.pos.stat"));
    assert_eq!((run.rover.len(), lines.len(), status.len()), (20, 20, 20));
    let mut rtk = engine(&run);
    let (mut fixed_epochs, mut rows) = (0, 0);
    for (index, (line, c)) in lines.iter().zip(&status).enumerate() {
        let base = run.engine_base(index);
        let solution = rtk
            .solve(&run.rover[index], &base, &run.base_position, &run.nav)
            .expect("a solution");
        let fixed = solution.status == SolutionStatus::Fix;
        assert_eq!(fixed, line.q == 1, "epoch {index}");
        fixed_epochs += usize::from(fixed);
        for row in rtk.double_differences() {
            if row.pass != DoubleDifferencePass::Fixed {
                continue;
            }
            let of_c = c
                .satellites
                .iter()
                .find(|s| {
                    s.satellite == row.satellite && usize::from(s.frequency) == row.frequency + 1
                })
                .expect("a line of the satellite");
            let wanted = match row.kind {
                ResidualKind::Phase => of_c.phase_residual,
                ResidualKind::Code => of_c.code_residual,
                _ => panic!("epoch {index}: {:?}", row.kind),
            };
            assert!(
                (row.residual - wanted).abs() <= STAT_RESIDUAL_BOUND,
                "epoch {index} {:?} {} {:?}: {} against {wanted}",
                row.kind,
                row.frequency,
                row.satellite,
                row.residual
            );
            rows += 1;
        }
    }
    assert_eq!((fixed_epochs, rows), (17, 548));
}
