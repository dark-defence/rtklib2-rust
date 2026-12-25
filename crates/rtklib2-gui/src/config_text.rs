//! The words of the view Configuration: one entry for each setting that the view shows,
//! and the texts of its values, states and dialogs. The view, the dialogs and the names
//! for a screen reader take their words from here.
//!
//! The limits of a number are the ranges of UBX-22008968 R01 (6.9) or the narrower ones
//! that the entry names.

use rtklib2_formats::ubx::cfg::{KeyId, KeyInfo, Layer, RawValue, ValueKind, keys};

use crate::config_base;
use crate::config_model::Keep;
use crate::history::SHORTEST_MEASUREMENT_PERIOD;
use crate::session::ResetKind;

/// The groups of the view, in the order of the screen. `Receiver` is the card at the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Group {
    Receiver,
    Everyday,
    Position,
    Signals,
    Messages,
    Corrections,
    UsbData,
    Interference,
}

impl Group {
    /// The groups below the card.
    pub(crate) const LISTED: [Group; 7] = [
        Group::Everyday,
        Group::Position,
        Group::Signals,
        Group::Messages,
        Group::Corrections,
        Group::UsbData,
        Group::Interference,
    ];

    /// The title of the group.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Group::Receiver => "Receiver type",
            Group::Everyday => "Everyday settings",
            Group::Position => "Position calculation",
            Group::Signals => "Signals in detail",
            Group::Messages => "Messages to this computer (USB)",
            Group::Corrections => "Corrections for rovers (USB)",
            Group::UsbData => "Data on the USB port",
            Group::Interference => "Interference watch",
        }
    }
}

/// The kind of control of a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Control {
    /// The card of the receiver type.
    Type,
    /// The list of the two forms of a point.
    Form,
    /// The text field of a number of the point or of its survey.
    Field,
    /// The list of measurement rates, with "Other...".
    Rate,
    /// A list of the listed values.
    Choice,
    /// A number field.
    Number,
    /// A switch.
    Switch,
    /// A list of output rates, with "Other...".
    Messages,
}

/// The words and the control of one setting.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) key: KeyInfo,
    pub(crate) group: Group,
    pub(crate) name: &'static str,
    pub(crate) help: &'static str,
    pub(crate) info: &'static str,
    pub(crate) control: Control,
}

/// Text of every message output: what "Off" does.
macro_rules! off_text {
    () => {
        "With \"Off\" the receiver does not send it on USB. The program switches on what it \
         needs at each Connect, until power off."
    };
}

/// Text of every system and signal switch.
macro_rules! restarts {
    () => {
        "A change starts the satellite part of the receiver again."
    };
}

const fn entry(
    key: KeyInfo,
    group: Group,
    control: Control,
    name: &'static str,
    help: &'static str,
    info: &'static str,
) -> Entry {
    Entry {
        key,
        group,
        name,
        help,
        info,
        control,
    }
}

/// Every setting of the view, in the order of the screen.
pub(crate) const ENTRIES: [Entry; 57] = {
    use Control::{Choice, Field, Form, Messages, Number, Rate, Switch, Type};
    use Group::{Corrections, Everyday, Interference, Position, Receiver, Signals, UsbData};
    const M: Group = Group::Messages;
    [
        entry(
            keys::TMODE_MODE,
            Receiver,
            Type,
            "Receiver type",
            "A rover moves and finds its position. A base stands still at one point and helps rovers.",
            "Use Rover for a receiver that you carry or drive. Use Base for a receiver whose antenna is fixed in one place. A base computes no own position: it takes its point as true.",
        ),
        entry(
            keys::TMODE_SVIN_MIN_DUR,
            Receiver,
            Field,
            "Shortest time",
            "The survey takes at least this long.",
            "The receiver takes the mean of its positions. A longer survey gives a better point: a few minutes for a first try, some hours up to one day for a base that stays.",
        ),
        entry(
            keys::TMODE_SVIN_ACC_LIMIT,
            Receiver,
            Field,
            "Accuracy to reach",
            "The survey ends when its own estimate is better than this and the shortest time is over.",
            "With a small number the survey can run without end: even under open sky it seldom gets better than 1 m. Start with 5 m.",
        ),
        entry(
            keys::TMODE_POS_TYPE,
            Receiver,
            Form,
            "Coordinates as",
            "Choose the form in which you have the coordinates.",
            "Both forms name the same point. The program converts the numbers when you change the form. X, Y, Z are distances from the center of the Earth.",
        ),
        entry(
            keys::TMODE_LAT,
            Receiver,
            Field,
            "Latitude",
            "North is positive, south is negative.",
            "WGS84, or the frame that your rovers should work in. A rover gets its position in the frame of the base point.",
        ),
        entry(
            keys::TMODE_LON,
            Receiver,
            Field,
            "Longitude",
            "East is positive, west is negative.",
            "As for latitude.",
        ),
        entry(
            keys::TMODE_HEIGHT,
            Receiver,
            Field,
            "Height",
            "Height above the ellipsoid, not above sea level.",
            "Maps and phones often show the height above sea level. The two can differ by tens of metres. The point is the reference point at the bottom of the antenna.",
        ),
        entry(
            keys::TMODE_ECEF_X,
            Receiver,
            Field,
            "X",
            "Distance from the center of the Earth along this axis.",
            "WGS84, or the frame that your rovers should work in.",
        ),
        entry(
            keys::TMODE_ECEF_Y,
            Receiver,
            Field,
            "Y",
            "Distance from the center of the Earth along this axis.",
            "WGS84, or the frame that your rovers should work in.",
        ),
        entry(
            keys::TMODE_ECEF_Z,
            Receiver,
            Field,
            "Z",
            "Distance from the center of the Earth along this axis.",
            "WGS84, or the frame that your rovers should work in.",
        ),
        entry(
            keys::TMODE_FIXED_POS_ACC,
            Receiver,
            Field,
            "Accuracy of the point",
            "How well you know the point.",
            "Rovers use this number only to say how good their own position is. It does not repair a wrong point: an error of the point goes into every rover position.",
        ),
        entry(
            keys::RATE_MEAS,
            Everyday,
            Rate,
            "Measurement rate",
            "How often the receiver measures the satellites.",
            "A high rate follows fast movement better and makes more data. How fast the receiver can go depends on the satellite systems in use. For most work, 1 per second is enough. For a car or a drone, use 5 or 10 per second.",
        ),
        entry(
            keys::NAVSPG_DYNMODEL,
            Everyday,
            Choice,
            "Kind of movement",
            "How the antenna moves. The receiver uses it to smooth the position.",
            "\"General use\" fits most cases. An entry that does not fit gives a bad position, and above the limits of an entry there is no position. \"Aircraft\" is also right for a drone. A base uses \"Not moving\".",
        ),
        entry(
            keys::NAVSPG_INFIL_MINELEV,
            Everyday,
            Number,
            "Lowest satellite angle",
            "Satellites lower than this above the horizon are not used.",
            "Low satellites have weak signals and more reflections. 10 to 15 degrees is usual. Use less when few satellites are visible, more between buildings or trees. It matters most while there is no RTK result.",
        ),
        entry(
            keys::SIGNAL_GPS_ENA,
            Everyday,
            Switch,
            "GPS",
            "Satellites of the United States.",
            concat!(
                "Leave it on: QZSS and SBAS work only together with GPS. ",
                restarts!()
            ),
        ),
        entry(
            keys::SIGNAL_GAL_ENA,
            Everyday,
            Switch,
            "Galileo",
            "Satellites of the European Union.",
            concat!("Leave it on for more satellites. ", restarts!()),
        ),
        entry(
            keys::SIGNAL_GLO_ENA,
            Everyday,
            Switch,
            "GLONASS",
            "Satellites of Russia.",
            concat!(
                "Leave it on for more satellites. Switch it off when you need a higher rate. ",
                restarts!()
            ),
        ),
        entry(
            keys::SIGNAL_BDS_ENA,
            Everyday,
            Switch,
            "BeiDou",
            "Satellites of China.",
            concat!(
                "Leave it on for more satellites. Switch it off when you need a higher rate. ",
                restarts!()
            ),
        ),
        entry(
            keys::SIGNAL_QZSS_ENA,
            Everyday,
            Switch,
            "QZSS",
            "Satellites of Japan.",
            concat!(
                "Useful in East Asia and Oceania only. Works only together with GPS. ",
                restarts!()
            ),
        ),
        entry(
            keys::SIGNAL_SBAS_ENA,
            Everyday,
            Switch,
            "SBAS",
            "Satellites that send corrections for a large region, for example EGNOS or WAAS.",
            concat!(
                "Improves the position of a receiver that gets no corrections from a base. Works only together with GPS. ",
                restarts!()
            ),
        ),
        entry(
            keys::RATE_NAV,
            Position,
            Number,
            "Measurements for each position",
            "The receiver gives one position after this many measurements.",
            "With 1, each measurement gives a position. Use more when you record fast raw data and need only few positions.",
        ),
        entry(
            keys::NAVSPG_FIXMODE,
            Position,
            Choice,
            "Position with height",
            "What the receiver does with too few satellites for a height.",
            "Automatic: with three satellites it gives a position with the last height. \"Always with height\" gives no position then. \"Never with height\" is for special cases. It matters most while there is no RTK result.",
        ),
        entry(
            keys::NAVSPG_INFIL_MINCNO,
            Position,
            Number,
            "Weakest signal to use",
            "Weaker satellite signals are not used.",
            "Good signals have 40 to 50 dBHz. A higher limit removes reflected signals, but too high leaves too few satellites. Change it only with a reason. It matters most while there is no RTK result.",
        ),
        entry(
            keys::NAVHPG_DGNSSMODE,
            Position,
            Choice,
            "RTK result",
            "What the receiver tries to reach with corrections from a base.",
            "\"Centimetres\" solves whole numbers of radio waves and is the usual choice. \"Float only\" is steadier when corrections are poor. Without corrections it changes nothing.",
        ),
        entry(
            keys::SIGNAL_GPS_L1CA_ENA,
            Signals,
            Switch,
            "GPS L1 C/A",
            "First GPS signal, at 1575 MHz.",
            "GPS needs it. Use L1 and L2 of GPS together, or neither.",
        ),
        entry(
            keys::SIGNAL_GPS_L2C_ENA,
            Signals,
            Switch,
            "GPS L2C",
            "Second GPS signal, at 1228 MHz.",
            "The second signal makes RTK fast and removes the error of the ionosphere. Use L1 and L2 of GPS together, or neither.",
        ),
        entry(
            keys::SIGNAL_GAL_E1_ENA,
            Signals,
            Switch,
            "Galileo E1",
            "First Galileo signal, at 1575 MHz.",
            "Use E1 and E5b together, or neither.",
        ),
        entry(
            keys::SIGNAL_GAL_E5B_ENA,
            Signals,
            Switch,
            "Galileo E5b",
            "Second Galileo signal, at 1207 MHz.",
            "Use E1 and E5b together, or neither.",
        ),
        entry(
            keys::SIGNAL_GLO_L1_ENA,
            Signals,
            Switch,
            "GLONASS L1",
            "First GLONASS signal, near 1602 MHz.",
            "Use L1 and L2 of GLONASS together, or neither.",
        ),
        entry(
            keys::SIGNAL_GLO_L2_ENA,
            Signals,
            Switch,
            "GLONASS L2",
            "Second GLONASS signal, near 1246 MHz.",
            "Use L1 and L2 of GLONASS together, or neither.",
        ),
        entry(
            keys::SIGNAL_BDS_B1_ENA,
            Signals,
            Switch,
            "BeiDou B1",
            "First BeiDou signal, at 1561 MHz.",
            "BeiDou needs it. It works also without B2.",
        ),
        entry(
            keys::SIGNAL_BDS_B2_ENA,
            Signals,
            Switch,
            "BeiDou B2",
            "Second BeiDou signal, at 1207 MHz.",
            "Works only together with B1.",
        ),
        entry(
            keys::SIGNAL_QZSS_L1CA_ENA,
            Signals,
            Switch,
            "QZSS L1 C/A",
            "First QZSS signal, at 1575 MHz.",
            "Use L1 and L2 of QZSS together, or neither.",
        ),
        entry(
            keys::SIGNAL_QZSS_L2C_ENA,
            Signals,
            Switch,
            "QZSS L2C",
            "Second QZSS signal, at 1228 MHz.",
            "Use L1 and L2 of QZSS together, or neither.",
        ),
        entry(
            keys::SIGNAL_QZSS_L1S_ENA,
            Signals,
            Switch,
            "QZSS L1S",
            "Corrections for Japan, at 1575 MHz.",
            "Off from the factory. Useful in Japan only, for a receiver without corrections from a base.",
        ),
        entry(
            keys::SIGNAL_SBAS_L1CA_ENA,
            Signals,
            Switch,
            "SBAS L1 C/A",
            "The only SBAS signal, at 1575 MHz.",
            "Off switches SBAS off.",
        ),
        entry(
            keys::MSGOUT_UBX_NAV_PVT_USB,
            M,
            Messages,
            "Position, speed and time",
            "Message NAV-PVT. The views Fix and sky and Map need it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_NAV_HPPOSLLH_USB,
            M,
            Messages,
            "Position with more digits",
            "Message NAV-HPPOSLLH. The view Map needs it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_NAV_DOP_USB,
            M,
            Messages,
            "Satellite geometry",
            "Message NAV-DOP. Fix and sky shows how well the satellites are spread.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_NAV_SAT_USB,
            M,
            Messages,
            "Satellites in view",
            "Message NAV-SAT. The sky plot needs it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_NAV_SIG_USB,
            M,
            Messages,
            "Signals in view",
            "Message NAV-SIG. The view Signals needs it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_MON_RF_USB,
            M,
            Messages,
            "Radio state",
            "Message MON-RF. Dashboard and Interference watch need it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_RXM_RAWX_USB,
            M,
            Messages,
            "Raw measurements",
            "Message RXM-RAWX. rtklib2 and recordings for later work need it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_UBX_RXM_SFRBX_USB,
            M,
            Messages,
            "Orbits from the satellites",
            "Message RXM-SFRBX. rtklib2 and recordings for later work need it.",
            off_text!(),
        ),
        entry(
            keys::MSGOUT_RTCM_3X_TYPE1005_USB,
            Corrections,
            Messages,
            "Base point",
            "RTCM 1005: the coordinates of the base.",
            "A rover cannot work without it. During a survey the receiver does not send it.",
        ),
        entry(
            keys::MSGOUT_RTCM_3X_TYPE1074_USB,
            Corrections,
            Messages,
            "GPS measurements",
            "RTCM 1074: what the base measures from GPS.",
            "Needed for RTK with GPS.",
        ),
        entry(
            keys::MSGOUT_RTCM_3X_TYPE1084_USB,
            Corrections,
            Messages,
            "GLONASS measurements",
            "RTCM 1084: what the base measures from GLONASS.",
            "Needed for RTK with GLONASS, together with \"GLONASS code delays\".",
        ),
        entry(
            keys::MSGOUT_RTCM_3X_TYPE1094_USB,
            Corrections,
            Messages,
            "Galileo measurements",
            "RTCM 1094: what the base measures from Galileo.",
            "Needed for RTK with Galileo.",
        ),
        entry(
            keys::MSGOUT_RTCM_3X_TYPE1124_USB,
            Corrections,
            Messages,
            "BeiDou measurements",
            "RTCM 1124: what the base measures from BeiDou.",
            "Needed for RTK with BeiDou.",
        ),
        entry(
            keys::MSGOUT_RTCM_3X_TYPE1230_USB,
            Corrections,
            Messages,
            "GLONASS code delays",
            "RTCM 1230: small differences between GLONASS channels.",
            "With it a rover can use GLONASS for centimetres.",
        ),
        entry(
            keys::USBINPROT_UBX,
            UsbData,
            Switch,
            "Receive commands (UBX)",
            "The program talks to the receiver through it.",
            "Locked on: without it this program could not change anything, not even switch it on again.",
        ),
        entry(
            keys::USBINPROT_NMEA,
            UsbData,
            Switch,
            "Receive text (NMEA)",
            "Text commands of other programs.",
            "Leave it on, unless another device sends text that disturbs.",
        ),
        entry(
            keys::USBINPROT_RTCM3X,
            UsbData,
            Switch,
            "Receive corrections (RTCM 3)",
            "A rover needs it to get corrections through USB.",
            "Leave it on for a rover that gets corrections from this computer.",
        ),
        entry(
            keys::USBOUTPROT_UBX,
            UsbData,
            Switch,
            "Send data (UBX)",
            "All views of this program live from it.",
            "Locked on: without it the program would see nothing.",
        ),
        entry(
            keys::USBOUTPROT_NMEA,
            UsbData,
            Switch,
            "Send text (NMEA)",
            "Position as text lines, for map programs and others.",
            "This program does not need it. Off makes recordings smaller.",
        ),
        entry(
            keys::USBOUTPROT_RTCM3X,
            UsbData,
            Switch,
            "Send corrections (RTCM 3)",
            "A base needs it to send corrections through USB.",
            "Off stops all messages of \"Corrections for rovers\" on USB.",
        ),
        entry(
            keys::ITFM_ENABLE,
            Interference,
            Switch,
            "Watch for interference",
            "The receiver looks for signals that disturb it.",
            "The view Dashboard shows the state: fine, warning or critical. It starts to work after the first good position. Off from the factory.",
        ),
    ]
};

/// The entry of a setting. A fine part of a point has the entry of its main part.
pub(crate) fn entry_of(id: KeyId) -> Option<&'static Entry> {
    let id = config_base::main_of(id);
    ENTRIES.iter().find(|entry| entry.key.id == id)
}

/// The name of a setting, or its key name when the view has no row for it.
pub(crate) fn name_of(id: KeyId) -> String {
    match entry_of(id) {
        Some(entry) => entry.name.to_owned(),
        None => keys::info(id).map_or_else(
            || format!("0x{:08x}", id.value()),
            |key| key.name.to_owned(),
        ),
    }
}

/// `CFG-RATE-MEAS` in milliseconds, as the list of rates shows it (6.9.18).
pub(crate) const RATE_LIST: [(u64, &str); 12] = [
    (1000, "1 per second"),
    (500, "2 per second"),
    (250, "4 per second"),
    (200, "5 per second"),
    (125, "8 per second"),
    (100, "10 per second"),
    (50, "20 per second"),
    (40, "25 per second"),
    (2000, "every 2 s"),
    (5000, "every 5 s"),
    (10000, "every 10 s"),
    (30000, "every 30 s"),
];

/// The output rates of a message: a message with every n-th position.
pub(crate) const OUTPUT_LIST: [(u64, &str); 5] = [
    (0, "Off"),
    (1, "With every position"),
    (2, "Every 2nd position"),
    (5, "Every 5th position"),
    (10, "Every 10th position"),
];

/// The choices of the list "Keep".
pub(crate) const KEEP_CHOICES: [(Keep, &str); 3] = [
    (Keep::PowerOff, "Until power off"),
    (Keep::Battery, "With backup battery"),
    (Keep::ForGood, "For good"),
];

/// "1 setting" or "n settings".
pub(crate) fn settings_text(count: usize) -> String {
    if count == 1 {
        "1 setting".to_owned()
    } else {
        format!("{count} settings")
    }
}

/// What a write of `count` settings is called, with its choice of "Keep".
pub(crate) fn writing_text(count: usize, keep: Keep) -> String {
    let kept = KEEP_CHOICES.iter().find(|(choice, _)| *choice == keep);
    let kept = kept.map_or("", |(_, text)| *text).to_lowercase();
    format!("Writing {} ({kept})", settings_text(count))
}

/// The settings that a memory of the receiver keeps, in words.
pub(crate) fn kept_text(layer: Layer) -> &'static str {
    match layer {
        Layer::Bbr => "the settings kept by the backup battery",
        Layer::Flash => "the settings kept for good",
        _ => "the settings",
    }
}

/// The names of the four restarts, as the menu and the notes say them.
pub(crate) fn reset_name(kind: ResetKind) -> &'static str {
    match kind {
        ResetKind::Hot => "Start again, keep all data",
        ResetKind::Warm => "Start again, forget the orbits",
        ResetKind::Cold => "Start again, forget all",
        ResetKind::Restart => "Restart the receiver",
    }
}

/// The entry of a list that opens a number field.
pub(crate) const OTHER_TEXT: &str = "Other...";

/// The listed values of a setting with their words, or an empty list.
pub(crate) fn choices(id: KeyId) -> &'static [(u64, &'static str)] {
    if id == keys::NAVSPG_DYNMODEL.id {
        // UBX-18010802 R12, 3.1.8.1, tables 14 and 15.
        &[
            (0, "General use"),
            (2, "Not moving"),
            (3, "Walking"),
            (4, "Car"),
            (5, "Boat or ship"),
            (6, "Aircraft, gentle flight"),
            (7, "Aircraft, normal flight"),
            (8, "Aircraft, extreme flight"),
            (9, "On the wrist (not in every receiver)"),
            (10, "Motorbike (not in every receiver)"),
            (11, "Robot mower (not in every receiver)"),
            (12, "Electric scooter (not in every receiver)"),
        ]
    } else if id == keys::NAVSPG_FIXMODE.id {
        &[
            (3, "Automatic"),
            (2, "Always with height"),
            (1, "Never with height"),
        ]
    } else if id == keys::NAVHPG_DGNSSMODE.id {
        &[(3, "Centimetres (fixed)"), (2, "Decimetres (float only)")]
    } else if id == keys::TMODE_POS_TYPE.id {
        &[(1, "Latitude, longitude, height"), (0, "X, Y, Z")]
    } else if id == keys::TMODE_MODE.id {
        &[
            (0, "Rover"),
            (1, "Base that measures its point"),
            (2, "Base at a known point"),
        ]
    } else {
        &[]
    }
}

/// The limits of a kind of movement (UBX-18010802 R12, tables 14 and 15).
pub(crate) fn movement_limits(bits: u64) -> Option<&'static str> {
    Some(match bits {
        0 => "General use: up to 310 m/s, height up to 12 km.",
        2 => "Not moving: the speed is always 0, height up to 9 km.",
        3 => "Walking: up to 30 m/s, height up to 9 km.",
        4 => "Car: up to 100 m/s, height up to 6 km.",
        5 => "Boat or ship: up to 25 m/s, height up to 500 m.",
        6 => "Aircraft, gentle flight: up to 100 m/s, height up to 80 km.",
        7 => "Aircraft, normal flight: up to 250 m/s, height up to 80 km.",
        8 => "Aircraft, extreme flight: up to 500 m/s, height up to 80 km.",
        9 => "On the wrist: up to 30 m/s, height up to 9 km.",
        _ => return None,
    })
}

/// The largest `CFG-RATE-MEAS` in s: the largest value of its type U2 in ms.
const RATE_MEAS_MAX_S: f64 = 65.535;

/// The lowest and highest number of a setting, in the unit of its key: the limits that
/// the field checks.
pub(crate) fn limits(id: KeyId) -> Option<(f64, f64)> {
    if id == keys::RATE_MEAS.id {
        Some((SHORTEST_MEASUREMENT_PERIOD.as_secs_f64(), RATE_MEAS_MAX_S))
    } else if id == keys::RATE_NAV.id {
        // 6.9.18.
        Some((1.0, 127.0))
    } else if id == keys::NAVSPG_INFIL_MINELEV.id {
        Some((-90.0, 90.0))
    } else if id == keys::NAVSPG_INFIL_MINCNO.id {
        Some((0.0, 60.0))
    } else if entry_of(id).is_some_and(|entry| entry.control == Control::Messages) {
        // The largest value of the type U1.
        Some((0.0, 255.0))
    } else {
        None
    }
}

/// Said of a field whose text is no number.
pub(crate) const NOT_A_NUMBER_TEXT: &str = "This is not a number.";

/// Said of a number with a comma: "1,000" could mean 1 or 1000.
pub(crate) const COMMA_TEXT: &str = "Use a point, not a comma.";

/// The reason that a number is outside the limits of its setting.
pub(crate) fn limit_text(key: &KeyInfo, number: f64) -> Option<String> {
    let (low, high) = limits(key.id)?;
    if (low..=high).contains(&number) {
        return None;
    }
    let unit = key.unit.map(|unit| format!(" {unit}")).unwrap_or_default();
    Some(if key.id == keys::RATE_MEAS.id && number < low {
        format!(
            "At least {low} s: {} measurements per second.",
            trim_number(1.0 / low)
        )
    } else if key.id == keys::RATE_MEAS.id {
        format!("At most {high} s.")
    } else {
        format!("From {low} to {high}{unit}.")
    })
}

/// The reason that a number inside the limits does not fit the steps of the setting.
pub(crate) fn step_text(key: &KeyInfo) -> String {
    match key.scale {
        Some(scale) => format!("Use steps of {scale}."),
        None => "Use a whole number.".to_owned(),
    }
}

/// The most decimals of a number on the screen. The smallest scale of a setting with a
/// row is 0.001 (CFG-RATE-MEAS, 6.9.18), so 6 decimals show every value without
/// rounding.
const NUMBER_DECIMALS: usize = 6;

/// A number without trailing zeros.
pub(crate) fn trim_number(number: f64) -> String {
    let text = format!("{number:.NUMBER_DECIMALS$}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The value of a setting in words: what a list shows, or the number with its unit.
/// A value of two parts is put together by [`config_base::plain`].
pub(crate) fn plain(key: &KeyInfo, raw: RawValue) -> String {
    let field = entry_of(key.id).is_some_and(|entry| entry.control == Control::Field);
    if field && let Some(steps) = config_base::steps(key.id, |_| Some(raw)) {
        return config_base::plain(key.id, steps);
    }
    if key.kind == ValueKind::L {
        return match key.to_bool(raw) {
            Ok(true) => "On".to_owned(),
            Ok(false) => "Off".to_owned(),
            Err(_) => "invalid".to_owned(),
        };
    }
    let listed = |list: &'static [(u64, &'static str)]| {
        list.iter()
            .find(|(bits, _)| *bits == raw.bits())
            .map(|(_, text)| (*text).to_owned())
    };
    let control = entry_of(key.id).map(|entry| entry.control);
    match control {
        Some(Control::Rate) => listed(&RATE_LIST).unwrap_or_else(|| number_with_unit(key, raw)),
        Some(Control::Messages) => {
            listed(&OUTPUT_LIST).unwrap_or_else(|| format!("Every {} positions", raw.bits()))
        }
        _ if key.kind == ValueKind::E1 => {
            listed(choices(key.id)).unwrap_or_else(|| format!("unknown value ({})", raw.bits()))
        }
        _ => number_with_unit(key, raw),
    }
}

/// The number of a value with its unit.
fn number_with_unit(key: &KeyInfo, raw: RawValue) -> String {
    match (key.to_number(raw), key.unit) {
        (Ok(number), Some(unit)) => format!("{} {unit}", trim_number(number)),
        (Ok(number), None) => trim_number(number),
        (Err(_), _) => "invalid".to_owned(),
    }
}

/// The names of the three ways to start the receiver again and keep the port open, and of
/// the restart, with their help lines, in the order of the menu.
pub(crate) const RESET_MENU: [(ResetKind, &str, &str); 4] = [
    (
        ResetKind::Hot,
        "Start again, keep all data (hot start)",
        "The receiver looks for satellites again. This takes seconds.",
    ),
    (
        ResetKind::Warm,
        "Start again, forget the orbits (warm start)",
        "For a test of the start time.",
    ),
    (
        ResetKind::Cold,
        "Start again, forget all (cold start)",
        "Forgets orbits, time and position. The next position takes longer.",
    ),
    (
        ResetKind::Restart,
        "Restart the receiver...",
        "Changes that are not kept are lost.",
    ),
];

/// The menu entry that deletes the kept settings.
pub(crate) const FACTORY_MENU: (&str, &str) = (
    "Back to factory settings...",
    "Deletes the kept settings. Asks what to delete.",
);

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// The keys of the library that have an entry of their own, typed by their
    /// names: every key but the fine parts of a point.
    fn shown_keys() -> Vec<KeyId> {
        keys::ALL
            .iter()
            .filter(|key| !key.name.ends_with("_HP"))
            .map(|key| key.id)
            .collect()
    }

    #[test]
    fn every_key_of_the_screen_has_one_entry_with_all_texts() {
        let keys = shown_keys();
        assert_eq!(keys.len(), ENTRIES.len());
        for id in keys {
            let found = ENTRIES.iter().filter(|entry| entry.key.id == id).count();
            assert_eq!(found, 1, "{id:?}");
        }
        for entry in ENTRIES {
            for text in [entry.name, entry.help, entry.info] {
                assert!(!text.trim().is_empty(), "{}", entry.key.name);
            }
        }
    }

    #[test]
    fn names_of_a_group_are_unique() {
        for group in Group::LISTED {
            let entries = ENTRIES.iter().filter(|entry| entry.group == group);
            let mut seen = HashSet::new();
            for entry in entries {
                assert!(seen.insert(entry.name), "{} twice", entry.name);
            }
        }
    }

    #[test]
    fn texts_hold_no_key_name_and_no_empty_help() {
        for entry in ENTRIES {
            for text in [entry.name, entry.help, entry.info] {
                assert!(!text.contains("CFG-"), "{text}");
                assert!(!text.contains('_'), "{text}");
            }
            assert!(entry.help.ends_with('.'), "{}", entry.name);
        }
    }

    #[test]
    fn limits_of_a_field_are_named_with_their_unit() {
        let text = |key: &KeyInfo, number| limit_text(key, number);
        assert_eq!(
            text(&keys::NAVSPG_INFIL_MINELEV, 95.0).as_deref(),
            Some("From -90 to 90 deg.")
        );
        assert_eq!(
            text(&keys::RATE_MEAS, 0.01).as_deref(),
            Some("At least 0.025 s: 40 measurements per second.")
        );
        assert_eq!(
            text(&keys::RATE_MEAS, 66.0).as_deref(),
            Some("At most 65.535 s.")
        );
        assert_eq!(text(&keys::RATE_MEAS, 0.025), None);
    }
}
