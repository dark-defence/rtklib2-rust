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

