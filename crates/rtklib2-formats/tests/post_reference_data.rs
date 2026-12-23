//! Checks of the stored C output of the post-processing runs: backward and combined solutions,
//! status files, output forms, antennas, spans, base positions, time marks and option files.
//!
//! Source of every expected number: the C program `rnx2rtkp` built from the reference commit,
//! run as `testdata/reference/commands.txt` says (section 42: option files, commands, counts,
//! sizes; section 14: the soundness counts). The test reads stored files only; it does not run
//! the engine.

mod common;

use common::{conf_entries, read_reference_text, testdata};
use std::collections::BTreeSet;

/// The runs of section 42, part (b), in the order of the table: name, start option file and
/// the changed keys as `key=value`, in the order of the table.
const OPTION_FILES: [(&str, &str, &[&str]); 49] = [
    ("back_float", "gps_nodyn", &["pos1-soltype=backward"]),
    ("back_fix", "gps_ar_cont", &["pos1-soltype=backward"]),
    ("back_intp", "gps_intp", &["pos1-soltype=backward"]),
    ("fore_tie", "multi_static", &["pos1-navsys=1"]),
    (
        "back_tie",
        "multi_static",
        &["pos1-soltype=backward", "pos1-navsys=1"],
    ),
    ("comb_float", "gps_nodyn", &["pos1-soltype=combined"]),
    ("comb_fix", "gps_ar_cont", &["pos1-soltype=combined"]),
    (
        "comb_valid",
        "multi_ar_kin",
        &["pos1-soltype=combined", "pos1-navsys=5"],
    ),
    ("comb_mixed", "gps_reject", &["pos1-soltype=combined"]),
    (
        "comb_gap",
        "multi_kin",
        &["pos1-soltype=combined", "pos1-elmask=43", "pos1-navsys=1"],
    ),
    ("comb_intp", "gps_intp", &["pos1-soltype=combined"]),
    (
        "comb_enu",
        "multi_ar_glo",
        &["pos1-soltype=combined", "out-solformat=enu"],
    ),
    (
        "keep_float",
        "gps_nodyn",
        &["pos1-soltype=combined-nophasereset"],
    ),
    (
        "keep_fix",
        "gps_ar_hold",
        &["pos1-soltype=combined-nophasereset"],
    ),
    (
        "keep_intp",
        "gps_intp",
        &["pos1-soltype=combined-nophasereset"],
    ),
    ("one_fore", "multi_static", &["out-solstatic=single"]),
    (
        "one_back",
        "multi_static",
        &["pos1-soltype=backward", "out-solstatic=single"],
    ),
    (
        "one_comb",
        "multi_static",
        &["pos1-soltype=combined", "out-solstatic=single"],
    ),
    (
        "stat_state",
        "multi_static",
        &[
            "pos1-ionoopt=est-stec",
            "pos1-tropopt=est-ztdgrad",
            "out-outstat=state",
            "pos2-armode=continuous",
            "pos2-gloarmode=autocal",
        ],
    ),
    (
        "stat_comb",
        "gps_ar_cont",
        &["pos1-soltype=combined", "out-outstat=residual"],
    ),
    (
        "stat_single",
        "multi_static",
        &["pos1-posmode=single", "out-outstat=residual"],
    ),
    ("form_rtk", "multi_ar_part", &["out-outopt=on"]),
    (
        "form_single",
        "multi_static",
        &["pos1-posmode=single", "out-outopt=on"],
    ),
    (
        "form_dgps",
        "gps_nodyn",
        &["pos1-posmode=dgps", "pos1-frequency=l1", "out-outopt=on"],
    ),
    (
        "form_lc",
        "gps_iflc",
        &[
            "pos1-soltype=backward",
            "pos1-posmode=static",
            "pos1-tropopt=est-ztd",
            "out-outopt=on",
        ],
    ),
    (
        "form_ztd",
        "multi_static",
        &[
            "pos1-soltype=combined-nophasereset",
            "pos1-posmode=static-start",
            "pos1-frequency=l1+l2+l5+l6",
            "pos1-ionoopt=est-stec",
            "pos1-tropopt=est-ztdgrad",
            "pos2-armode=instantaneous",
            "pos2-gloarmode=autocal",
            "pos2-arthres=0",
            "out-outopt=on",
        ],
    ),
    ("form_bare", "gps_nodyn", &["out-outhead=off"]),
    (
        "form_only_opts",
        "gps_nodyn",
        &["out-outhead=off", "out-outopt=on"],
    ),
    ("form_dec0", "gps_nodyn", &["out-timendec=0"]),
    (
        "form_dec12",
        "gps_nodyn",
        &["out-timendec=12", "out-timeform=hms"],
    ),
    ("form_maxstd", "gps_nodyn", &["out-maxsolstd=0.6"]),
    (
        "form_vel_enu",
        "gps_nodyn",
        &[
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-dynamics=on",
            "out-outvel=on",
            "out-solformat=enu",
        ],
    ),
    (
        "ant_offset",
        "multi_static",
        &[
            "ant1-anttype=*",
            "ant2-anttype=*",
            "file-rcvantfile=testdata/antenna/igs14_cut.atx",
        ],
    ),
    (
        "ant_pcv",
        "multi_ar_cont",
        &[
            "pos1-posopt2=on",
            "ant1-anttype=*",
            "ant2-anttype=*",
            "file-rcvantfile=testdata/antenna/igs14_cut.atx",
        ],
    ),
    ("ant_star", "multi_static", &["ant1-anttype=*"]),
    (
        "ant_name",
        "multi_static",
        &[
            "pos1-frequency=l1+l2+l5",
            "pos1-posopt2=on",
            "out-outopt=on",
            "ant1-anttype=CNTAT340        NONE",
            "ant2-anttype=ASH701945C_M    OLGA",
            "ant1-antdele=0.01",
            "ant1-antdeln=-0.02",
            "ant1-antdelu=1.5",
            "ant2-antdele=0.03",
            "ant2-antdeln=0.04",
            "ant2-antdelu=0.1",
            "file-rcvantfile=testdata/antenna/igs14_cut.atx",
        ],
    ),
    (
        "ant_ngs",
        "gps_static",
        &[
            "pos1-posopt2=on",
            "ant1-anttype=TRM29659.00 SCIS",
            "ant2-anttype=*",
            "file-rcvantfile=testdata/antenna/ngs_abs_cut.pcv",
        ],
    ),
    ("base_single", "gps_nodyn", &["ant2-postype=single"]),
    (
        "base_file",
        "gps_nodyn",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/stations.pos",
        ],
    ),
    (
        "base_prefix",
        "multi_static",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/stations.pos",
        ],
    ),
    (
        "base_sinex",
        "multi_static",
        &[
            "ant2-postype=posfile",
            "file-staposfile=testdata/station/igs20P2131_cut.snx",
        ],
    ),
    ("base_header", "multi_static", &["ant2-postype=rinexhead"]),
    (
        "base_header_star",
        "multi_static",
        &["ant2-postype=rinexhead", "ant2-anttype=*"],
    ),
    (
        "base_llh",
        "gps_nodyn",
        &[
            "ant2-postype=llh",
            "ant2-pos1=35.132057068",
            "ant2-pos2=139.624306577",
            "ant2-pos3=73.9077",
        ],
    ),
    ("mark_single", "gps_nodyn", &["pos1-posmode=single"]),
    (
        "mark_bad",
        "gps_nodyn",
        &["pos1-posmode=single", "pos1-elmask=41.2"],
    ),
    (
        "mark_back",
        "gps_nodyn",
        &[
            "pos1-soltype=backward",
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
        ],
    ),
    (
        "mark_comb",
        "gps_nodyn",
        &[
            "pos1-soltype=combined",
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-dynamics=on",
            "out-outvel=on",
        ],
    ),
    (
        "mark_comb_bad",
        "gps_nodyn",
        &[
            "pos1-soltype=combined",
            "ant2-pos1=-3869317",
            "ant2-pos2=3436570",
            "ant2-pos3=3717371",
            "pos1-elmask=41.2",
            "out-timeform=hms",
            "out-timesys=utc",
        ],
    ),
];

/// The names of the files of `testdata/reference` that start with `post_` and end with
/// `suffix`.
fn post_files(suffix: &str) -> BTreeSet<String> {
    std::fs::read_dir(testdata("reference"))
        .expect("reference folder")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .filter(|name| name.starts_with("post_") && name.ends_with(suffix))
        .collect()
}

#[test]
fn option_files_are_start_files_with_the_changes_of_the_table() {
    let mut listed = BTreeSet::new();
    for (name, start, changes) in OPTION_FILES {
        let file = format!("post_{name}.conf");
        let mut expected = conf_entries(&read_reference_text(&format!("rtk_{start}.conf")));
        for change in changes {
            let (key, value) = change.split_once('=').expect("key=value");
            match expected.iter_mut().find(|(k, _)| k == key) {
                Some(entry) => entry.1 = value.to_string(),
                None => expected.push((key.to_string(), value.to_string())),
            }
        }
        let stored = conf_entries(&read_reference_text(&file));
        assert_eq!(stored, expected, "{file}");
        listed.insert(file);
    }
    assert_eq!(post_files(".conf"), listed, "post_*.conf: files and rows");
}
