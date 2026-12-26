//! Option values that are refused and further runs. Expected files: those of the C program,
//! commands of `testdata/reference/commands.txt`, sections 39, 42 and 44.

use super::*;

/// Each value that `guide/library.md` names as not supported is refused by the
/// command; the modes and `ant2-postype=rtcm` have their own tests.
#[test]
fn each_value_that_the_guide_lists_is_refused() {
    let folder = TempDir::new("guide-list");
    let conf = utf8(&folder.file("o.conf"));
    for (mode, lines, refused_line) in [
        ("kinematic", "pos1-sateph=precise", "pos1-sateph=precise"),
        ("kinematic", "pos1-tidecorr=1", "pos1-tidecorr=1"),
        ("kinematic", "misc-rnxopt1=-GL1X", "misc-rnxopt1=-GL1X"),
        ("kinematic", "misc-rnxopt2=-GL1X", "misc-rnxopt2=-GL1X"),
        ("kinematic", "file-dcbfile=a.dcb", "file-dcbfile=a.dcb"),
        ("kinematic", "out-height=geodetic", "out-height=geodetic"),
        ("kinematic", "pos2-niter=-1", "pos2-niter=-1"),
        (
            "kinematic",
            "ant2-postype=llh\nant2-pos1=200",
            "ant2-pos1=200",
        ),
        ("single", "pos1-ionoopt=sbas", "pos1-ionoopt=sbas"),
        ("single", "pos1-tropopt=off", "pos1-tropopt=off"),
        ("single", "pos1-tropopt=sbas", "pos1-tropopt=sbas"),
    ] {
        std::fs::write(&conf, format!("pos1-posmode={mode}\n{lines}\n")).unwrap();
        let args = join(&[&["-k", &conf], &GPS]);
        let stderr = refused("guide-value", &args);
        assert_eq!(
            stderr,
            format!("option not supported: {refused_line}\n"),
            "{lines}"
        );
    }
}
