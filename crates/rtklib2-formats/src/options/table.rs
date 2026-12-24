// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The table of the option file: the name, the kind, the default and the comment text
//! of each of the 128 keys, in the order of the file.

const MODE: &str = "0:single,1:dgps,2:kinematic,3:static,4:static-start,\
    5:movingbase,6:fixed,7:ppp-kine,8:ppp-static,9:ppp-fixed";
const FREQUENCY: &str = "1:l1,2:l1+l2,3:l1+l2+l5,4:l1+l2+l5+l6";
const SOLUTION_TYPE: &str = "0:forward,1:backward,2:combined,3:combined-nophasereset";
const SWITCH: &str = "0:off,1:on";
const IONOSPHERE: &str = "0:off,1:brdc,2:sbas,3:dual-freq,4:est-stec,5:ionex-tec,6:qzs-brdc";
const TROPOSPHERE: &str = "0:off,1:saas,2:sbas,3:est-ztd,4:est-ztdgrad";
const EPHEMERIS: &str = "0:brdc,1:precise,2:brdc+sbas,3:brdc+ssrapc,4:brdc+ssrcom";
const PHASE_WINDUP: &str = "0:off,1:on,2:precise";
const AMBIGUITY: &str = "0:off,1:continuous,2:instantaneous,3:fix-and-hold";
const GLONASS_AMBIGUITY: &str = "0:off,1:on,2:autocal,3:fix-and-hold";
const FORMAT: &str = "0:llh,1:xyz,2:enu,3:nmea";
const TIME_SYSTEM: &str = "0:gpst,1:utc,2:jst";
const TIME_FORM: &str = "0:tow,1:hms";
const ANGLE_FORM: &str = "0:deg,1:dms";
const HEIGHT: &str = "0:ellipsoidal,1:geodetic";
const GEOID: &str = "0:internal,1:egm96,2:egm08_2.5,3:egm08_1,4:gsi2000";
const STATIC_SOLUTION: &str = "0:all,1:single";
const STATUS: &str = "0:off,1:state,2:residual";
const POSITION: &str = "0:llh,1:xyz,2:single,3:posfile,4:rinexhead,5:rtcm";

/// Kind of the value of a key, with the default of an option file. The default of a
/// text is the empty text.
#[derive(Clone, Copy, Debug)]
pub(super) enum Kind {
    /// A whole number.
    Integer(i32),
    /// A number.
    Number(f64),
    /// A text.
    Text,
    /// A word of the list that the comment text of the row holds; the number of the
    /// default word.
    Choice(i32),
}

/// One key of the option file.
#[derive(Clone, Copy, Debug)]
pub(super) struct Row {
    /// Name of the key.
    pub name: &'static str,
    /// Kind and default of the value.
    pub kind: Kind,
    /// Text that a written file has in the comment: the unit, or the list of words
    /// (`number:word` with commas).
    pub comment: &'static str,
}

const fn row(name: &'static str, kind: Kind, comment: &'static str) -> Row {
    Row {
        name,
        kind,
        comment,
    }
}

use Kind::{Choice, Integer, Number, Text};

/// All keys, in the order of the file, of the search and of a written file.
#[rustfmt::skip]
pub(super) const TABLE: [Row; 128] = [
    row("pos1-posmode", Choice(2), MODE),
    row("pos1-frequency", Choice(2), FREQUENCY),
    row("pos1-soltype", Choice(0), SOLUTION_TYPE),
    row("pos1-elmask", Number(15.0), "deg"),
    row("pos1-snrmask_r", Choice(0), SWITCH),
    row("pos1-snrmask_b", Choice(0), SWITCH),
    row("pos1-snrmask_L1", Text, ""),
    row("pos1-snrmask_L2", Text, ""),
    row("pos1-snrmask_L5", Text, ""),
    row("pos1-snrmask_L6", Text, ""),
    row("pos1-dynamics", Choice(1), SWITCH),
    row("pos1-tidecorr", Integer(0), "1:solid+2:otl+4:spole"),
    row("pos1-ionoopt", Choice(1), IONOSPHERE),
    row("pos1-tropopt", Choice(1), TROPOSPHERE),
    row("pos1-sateph", Choice(0), EPHEMERIS),
    row("pos1-posopt1", Choice(0), SWITCH),
    row("pos1-posopt2", Choice(0), SWITCH),
    row("pos1-posopt3", Choice(0), PHASE_WINDUP),
    row("pos1-posopt4", Choice(0), SWITCH),
    row("pos1-posopt5", Choice(0), SWITCH),
    row("pos1-posopt6", Choice(0), SWITCH),
    row("pos1-exclsats", Text, "prn ..."),
    row("pos1-navsys", Integer(45), "1:gps+2:sbas+4:glo+8:gal+16:qzs+32:bds+64:navic"),
    row("pos2-armode", Choice(3), AMBIGUITY),
    row("pos2-gloarmode", Choice(3), GLONASS_AMBIGUITY),
    row("pos2-bdsarmode", Choice(0), SWITCH),
    row("pos2-arfilter", Choice(1), SWITCH),
    row("pos2-arthres", Number(3.0), ""),
    row("pos2-arthresmin", Number(3.0), ""),
    row("pos2-arthresmax", Number(3.0), ""),
    row("pos2-arthres1", Number(0.25), ""),
    row("pos2-arthres2", Number(0.0), ""),
    row("pos2-arthres3", Number(1e-9), ""),
    row("pos2-arthres4", Number(1e-5), ""),
    row("pos2-varholdamb", Number(0.1), "cyc^2"),
    row("pos2-gainholdamb", Number(0.01), ""),
    row("pos2-arlockcnt", Integer(0), ""),
    row("pos2-minfixsats", Integer(4), ""),
    row("pos2-minholdsats", Integer(5), ""),
    row("pos2-mindropsats", Integer(10), ""),
    row("pos2-arelmask", Number(0.0), "deg"),
    row("pos2-arminfix", Integer(20), ""),
    row("pos2-armaxiter", Integer(1), ""),
    row("pos2-elmaskhold", Number(0.0), "deg"),
    row("pos2-aroutcnt", Integer(20), ""),
    row("pos2-maxage", Number(30.0), "s"),
    row("pos2-syncsol", Choice(0), SWITCH),
    row("pos2-slipthres", Number(0.05), "m"),
    row("pos2-dopthres", Number(0.0), "m"),
    row("pos2-rejionno", Number(5.0), "m (DEPRECATED)"),
    row("pos2-rejphase", Number(5.0), "m"),
    row("pos2-rejcode", Number(30.0), "m"),
    row("pos2-niter", Integer(1), ""),
    row("pos2-baselen", Number(0.0), "m"),
    row("pos2-basesig", Number(0.0), "m"),
    row("out-solformat", Choice(0), FORMAT),
    row("out-outhead", Choice(1), SWITCH),
    row("out-outopt", Choice(0), SWITCH),
    row("out-outvel", Choice(0), SWITCH),
    row("out-timesys", Choice(0), TIME_SYSTEM),
    row("out-timeform", Choice(1), TIME_FORM),
    row("out-timendec", Integer(3), ""),
    row("out-degform", Choice(0), ANGLE_FORM),
    row("out-fieldsep", Text, ""),
    row("out-outsingle", Choice(0), SWITCH),
    row("out-maxsolstd", Number(0.0), "m"),
    row("out-height", Choice(0), HEIGHT),
    row("out-geoid", Choice(0), GEOID),
    row("out-solstatic", Choice(0), STATIC_SOLUTION),
    row("out-nmeaintv1", Number(0.0), "s"),
    row("out-nmeaintv2", Number(0.0), "s"),
    row("out-outstat", Choice(0), STATUS),
    row("stats-eratio1", Number(300.0), ""),
    row("stats-eratio2", Number(300.0), ""),
    row("stats-eratio5", Number(300.0), ""),
    row("stats-eratio6", Number(300.0), ""),
    row("stats-errphase", Number(0.003), "m"),
    row("stats-errphaseel", Number(0.003), "m"),
    row("stats-errphasebl", Number(0.0), "m/10km"),
    row("stats-errdoppler", Number(1.0), "Hz"),
    row("stats-snrmax", Number(52.0), "dB.Hz"),
    row("stats-errsnr", Number(0.0), "m"),
    row("stats-errrcv", Number(0.0), " "),
    row("stats-stdbias", Number(30.0), "m"),
    row("stats-stdiono", Number(0.03), "m"),
    row("stats-stdtrop", Number(0.3), "m"),
    row("stats-prnaccelh", Number(0.1), "m/s^2"),
    row("stats-prnaccelv", Number(0.01), "m/s^2"),
    row("stats-prnbias", Number(1e-4), "m"),
    row("stats-prniono", Number(1e-3), "m"),
    row("stats-prntrop", Number(1e-4), "m"),
    row("stats-prnpos", Number(0.0), "m"),
    row("stats-clkstab", Number(5e-12), "s/s"),
    row("ant1-postype", Choice(0), POSITION),
    row("ant1-pos1", Number(0.0), "deg|m"),
    row("ant1-pos2", Number(0.0), "deg|m"),
    row("ant1-pos3", Number(0.0), "m|m"),
    row("ant1-anttype", Text, ""),
    row("ant1-antdele", Number(0.0), "m"),
    row("ant1-antdeln", Number(0.0), "m"),
    row("ant1-antdelu", Number(0.0), "m"),
    row("ant2-postype", Choice(0), POSITION),
    row("ant2-pos1", Number(0.0), "deg|m"),
    row("ant2-pos2", Number(0.0), "deg|m"),
    row("ant2-pos3", Number(0.0), "m|m"),
    row("ant2-anttype", Text, ""),
    row("ant2-antdele", Number(0.0), "m"),
    row("ant2-antdeln", Number(0.0), "m"),
    row("ant2-antdelu", Number(0.0), "m"),
    row("ant2-maxaveep", Integer(1), ""),
    row("ant2-initrst", Choice(1), SWITCH),
    row("misc-timeinterp", Choice(0), SWITCH),
    row("misc-sbasatsel", Integer(0), "0:all"),
    row("misc-rnxopt1", Text, ""),
    row("misc-rnxopt2", Text, ""),
    row("misc-pppopt", Text, ""),
    row("file-satantfile", Text, ""),
    row("file-rcvantfile", Text, ""),
    row("file-staposfile", Text, ""),
    row("file-geoidfile", Text, ""),
    row("file-ionofile", Text, ""),
    row("file-dcbfile", Text, ""),
    row("file-eopfile", Text, ""),
    row("file-blqfile", Text, ""),
    row("file-tempdir", Text, ""),
    row("file-geexefile", Text, ""),
    row("file-solstatfile", Text, ""),
    row("file-tracefile", Text, ""),
];
