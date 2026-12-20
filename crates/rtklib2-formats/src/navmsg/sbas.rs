// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! SBAS messages and the GEO navigation message (message type 9).
//!
//! [`SbasMessage`] is the C type `sbsmsg_t` (`src/rtklib.h:774-778`) without the field
//! `rcv`, which only the C real-time server sets (`src/rtksvr.c:228`).
//! [`SbasMessage::from_words`] ports `sbsdecodemsg` (`src/sbas.c:903-924`): a message of 8
//! words of a receiver, with the CRC test. The UBX decoder of RXM-SFRBX makes the message
//! with the rule of C `decode_snav` (`src/rcv/ublox.c:1168-1187`, in `ubx::sfrbx`).
//! [`SbasNav`] ports the type 9 arm of `sbsupdatecorr` (`src/sbas.c:426-453`) and
//! `decode_sbstype9` (`src/sbas.c:226-268`), with the records that C keeps in `nav->seph`
//! of the decoder (`src/rcvraw.c:1347-1360`). The other message types (the corrections)
//! give nothing. The module uses only `core` and `alloc` items.

use super::bits;
use crate::DTTOL;
use core::ops::RangeInclusive;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::SbasEphemeris;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

/// Bytes of an SBAS message (`msg[29]`, `src/rtklib.h:774-778`).
pub const MESSAGE_BYTES: usize = 29;

/// Words of a receiver that make an SBAS message (`src/sbas.c:916-923`).
pub const MESSAGE_WORDS: usize = 8;

/// Mask of the CRC in the last word (`src/sbas.c:923`).
const CRC_MASK: u32 = 0xFF_FFFF;

/// Shift of the last word that gives the last byte of the message (`src/sbas.c:919`).
const LAST_WORD_SHIFT: u32 = 18;

/// Mask of the last byte of the message: only its 2 high bits are data (`src/sbas.c:919`,
/// `src/rcv/ublox.c:1185`).
pub(crate) const LAST_BYTE_MASK: u8 = 0xC0;

/// The CRC is taken over the 226 bits of the message moved right by 6 bits in 29 bytes, so
/// the first 6 bits are 0 (`src/sbas.c:920-921`).
const CRC_SHIFT: u32 = 6;

/// Shift of the second byte that gives the message type (`src/sbas.c:595`).
const TYPE_SHIFT: u32 = 2;

/// PRN of the first SBAS satellite. C: `MINPRNSBS`, `src/rtklib.h:244`.
const MIN_PRN: u8 = 120;

/// PRN of the last SBAS satellite. C: `MAXPRNSBS`, `src/rtklib.h:245`.
const MAX_PRN: u8 = 158;

/// PRNs of a QZSS L1S message. C: `MINPRNQZS_S`, `MAXPRNQZS_S`, `src/rtklib.h:197-198`.
const QZSS_L1S_PRNS: RangeInclusive<u8> = 183..=191;

/// Number between the PRN of a QZSS L1S message and the QZSS PRN of its satellite (C:
/// `prn-=10`, `src/rcv/ublox.c:1214`; `prn+=10`, `src/convrnx.c:1216`).
pub(crate) const QZSS_L1S_PRN_OFFSET: u8 = 10;

/// Number of SBAS satellites. C: `NSATSBS`, `src/rtklib.h:246`.
const SATELLITES: usize = 39;

/// The message type of the GEO navigation message (`src/sbas.c:443`).
const TYPE_GEO_NAV: u8 = 9;

/// Position and length (bits) of the field `t0` of message type 9 (`src/sbas.c:237`).
const T0_FIELD: (usize, usize) = (22, 13);

/// Scale of the field `t0` (s, `src/sbas.c:237`).
const T0_SCALE: i32 = 16;

/// Seconds of a day (`src/sbas.c:237-239`).
const SECONDS_PER_DAY: i32 = 86_400;

/// Half a day in seconds (`src/sbas.c:238-239`).
const HALF_DAY: i32 = 43_200;

/// Position and length (bits) of the URA index (`src/sbas.c:243`).
const URA_FIELD: (usize, usize) = (35, 4);

/// The URA index that marks an unhealthy satellite (`src/sbas.c:244`).
const URA_UNHEALTHY: u8 = 15;

/// Position, length (bits) and scale of the 9 fields of position, velocity and
/// acceleration, in the order of C (`src/sbas.c:246-254`): position x, y, z (m), velocity
/// x, y, z (m/s), acceleration x, y, z (m/s^2).
const STATE_FIELDS: [(usize, usize, f64); 9] = [
    (39, 30, 0.08),
    (69, 30, 0.08),
    (99, 25, 0.4),
    (124, 17, 0.000625),
    (141, 17, 0.000625),
    (158, 18, 0.004),
    (176, 10, 0.0000125),
    (186, 10, 0.0000125),
    (196, 10, 0.0000625),
];

/// Position and length (bits) of the clock offset `af0` (`src/sbas.c:256`).
const AF0_FIELD: (usize, usize) = (206, 12);

/// Position and length (bits) of the clock drift `af1` (`src/sbas.c:257`).
const AF1_FIELD: (usize, usize) = (218, 8);

/// Divisor of the clock drift after the scale (`src/sbas.c:257`).
const AF1_DIVISOR: f64 = 2.0;

/// Two records with a `t0` closer than this (s) are the same (`src/sbas.c:260`).
const SAME_T0: f64 = 1E-3;

/// An SBAS message without its CRC.
///
/// This is the C type `sbsmsg_t` (`src/rtklib.h:774-778`) without the field `rcv`, which
/// only the C real-time server sets (`src/rtksvr.c:228`). The week and the time of week
/// are those of the time of reception.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SbasMessage {
    /// GPS week of the reception.
    pub week: i32,
    /// Time of week of the reception (s, whole seconds).
    pub tow: i32,
    /// PRN of the satellite: 120 to 158, or 183 to 192 for a QZSS L1S message.
    pub prn: u8,
    /// The message without its CRC: 226 bits (C `sbsmsg_t`, `src/rtklib.h:777`), most
    /// significant bit first; the low 6 bits of the last byte are 0.
    pub msg: [u8; MESSAGE_BYTES],
}

impl SbasMessage {
    /// Makes the message from the 8 words of a receiver that hold it, with the time of
    /// reception `time`.
    ///
    /// C: `sbsdecodemsg`, `src/sbas.c:903-924`. The words hold the first 28 bytes of the
    /// message, most significant byte first, and in the last word the 2 last data bits
    /// (bits 24 and 25) and the CRC-24Q (the low 24 bits). Gives `None` when the CRC does
    /// not match (C returns 0). C also returns 0 for a time 0; here the caller gives a time.
    /// A time before the GPS origin: [`Time::to_gps_week`] gives a week one lower and a
    /// time of week 604800 s higher than C (`src/rtkcmn.c:1691`), except at the start of
    /// a week. In the week before the origin C gives the week 0, and [`SbasNav::push`]
    /// drops a message of week 0 (`src/sbas.c:432`); here that message has the week -1
    /// and `push` takes it.
    pub fn from_words(time: Time, prn: u8, words: &[u32; MESSAGE_WORDS]) -> Option<SbasMessage> {
        let (week, tow) = time.to_gps_week();
        let mut msg = pack_words(words); // src/sbas.c:916-918
        let last = words[MESSAGE_WORDS - 1];
        msg[MESSAGE_BYTES - 1] = (last >> LAST_WORD_SHIFT) as u8 & LAST_BYTE_MASK; // src/sbas.c:919
        let mut f = [0_u8; MESSAGE_BYTES];
        f[0] = msg[0] >> CRC_SHIFT;
        for (out, pair) in f[1..].iter_mut().zip(msg.windows(2)) {
            *out = (pair[1] >> CRC_SHIFT) | (pair[0] << (u8::BITS - CRC_SHIFT)); // src/sbas.c:920
        }
        (bits::crc24q(&f) == last & CRC_MASK).then_some(SbasMessage {
            week,
            tow: (tow + DTTOL) as i32, // src/sbas.c:914
            prn,
            msg,
        })
    }

    /// The message type, 0 to 63: the bits 8 to 13 of the message (C `sbsoutmsg`,
    /// `src/sbas.c:595`; the same bits as `getbitu(msg,8,6)` in `src/sbas.c:428`).
    pub fn message_type(&self) -> u8 {
        self.msg[1] >> TYPE_SHIFT
    }

    /// Writes the line of the message in the SBAS message log: week, time of week, PRN and
    /// message type, then the 29 bytes in hex, and a line end. C: `sbsoutmsg`,
    /// `src/sbas.c:593-602`.
    ///
    /// # Errors
    ///
    /// The error of `out`.
    pub fn write_log_line(&self, out: &mut impl core::fmt::Write) -> core::fmt::Result {
        let (week, tow, prn, kind) = (self.week, self.tow, self.prn, self.message_type());
        write!(out, "{week:4} {tow:6} {prn:3} {kind:2} : ")?; // src/sbas.c:599
        for byte in self.msg {
            write!(out, "{byte:02X}")?; // src/sbas.c:600
        }
        writeln!(out) // src/sbas.c:601
    }

    /// The satellite of the message, as C `convsbs` finds it (`src/convrnx.c:1210-1222`):
    /// PRN 120 to 158 is SBAS, PRN 183 to 191 (QZSS L1S) is the QZSS satellite of the PRN
    /// plus 10; any other PRN gives `None`.
    pub(crate) fn satellite(&self) -> Option<Satellite> {
        if (MIN_PRN..=MAX_PRN).contains(&self.prn) {
            Satellite::new(System::Sbas, self.prn).ok()
        } else if QZSS_L1S_PRNS.contains(&self.prn) {
            Satellite::new(System::Qzss, self.prn + QZSS_L1S_PRN_OFFSET).ok()
        } else {
            None
        }
    }
}

/// The first 29 bytes of the 8 words, each word most significant byte first. The last
/// byte is the first byte of the last word: the callers set it by their own rule
/// (`src/sbas.c:919`, `src/rcv/ublox.c:1185`).
pub(crate) fn pack_words(words: &[u32; MESSAGE_WORDS]) -> [u8; MESSAGE_BYTES] {
    let mut msg = [0_u8; MESSAGE_BYTES];
    for (out, byte) in msg
        .iter_mut()
        .zip(words.iter().flat_map(|w| w.to_be_bytes()))
    {
        *out = byte;
    }
    msg
}

/// The SBAS ephemeris records that a decoder keeps, as C keeps them in `nav->seph`.
///
/// C keeps one array of 78 records: the current record of each PRN 120 to 158, then the
/// previous ones (`src/rcvraw.c:1347-1360`, `src/sbas.c:263-264`). [`SbasNav::push`]
/// ports the type 9 arm of `sbsupdatecorr` with `decode_sbstype9`. The correction types
/// give nothing: they are not decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct SbasNav {
    current: [Option<SbasEphemeris>; SATELLITES],
    previous: [Option<SbasEphemeris>; SATELLITES],
}

impl Default for SbasNav {
    fn default() -> SbasNav {
        SbasNav::new()
    }
}

impl SbasNav {
    /// A store with no record.
    pub fn new() -> SbasNav {
        SbasNav {
            current: [const { None }; SATELLITES],
            previous: [const { None }; SATELLITES],
        }
    }

    /// Takes a message. Gives the new record when the message is of type 9 and its `t0`
    /// differs from the current record of the PRN, exactly when C `sbsupdatecorr` returns
    /// 9 (`src/sbas.c:426-453`, `decode_sbstype9`). The current record becomes the
    /// previous one. A message of week 0 (`src/sbas.c:432`), of another type (the
    /// corrections are not decoded here) or of a PRN with no satellite
    /// (`src/sbas.c:233-236`) gives `None`. A hand-built message with a time of week far
    /// outside a week: the sum `tow + t` saturates where C overflows its `int`, and a time
    /// of week above 1E9 in size gives `None` here, where C `gpst2time` sets it to 0 and
    /// keeps a record at the start of the week (`src/rtkcmn.c:1676`).
    pub fn push(&mut self, message: &SbasMessage) -> Option<SbasEphemeris> {
        if message.week == 0 || message.message_type() != TYPE_GEO_NAV {
            return None; // src/sbas.c:432, 434-451
        }
        let record = geo_nav_record(message)?; // src/sbas.c:233-257
        let index = usize::from(message.prn - MIN_PRN); // src/sbas.c:259
        let same = self.current[index]
            .as_ref()
            .is_some_and(|current| (current.t0 - record.t0).abs() < SAME_T0);
        if same {
            return None; // src/sbas.c:260-262
        }
        self.previous[index] = self.current[index].replace(record.clone()); // src/sbas.c:263-264
        Some(record)
    }

    /// The records in the order of the C array: the current records of the PRN 120 to
    /// 158, then the previous ones (`src/rcvraw.c:1347-1360`). A PRN with no record is
    /// left out: the C record is all zero there, its satellite is 0, and `selseph` skips
    /// it (`src/ephemeris.c:506`).
    pub fn records(&self) -> impl Iterator<Item = &SbasEphemeris> + '_ {
        self.current.iter().chain(&self.previous).flatten()
    }
}

/// The record of a message of type 9 (C `decode_sbstype9`, `src/sbas.c:226-257`). `None`
/// for a PRN with no satellite.
fn geo_nav_record(message: &SbasMessage) -> Option<SbasEphemeris> {
    let satellite = Satellite::new(System::Sbas, message.prn).ok()?; // src/sbas.c:233-236
    let msg = &message.msg;
    let (t0_pos, t0_len) = T0_FIELD;
    let mut t =
        bits::get_bitu(msg, t0_pos, t0_len)? as i32 * T0_SCALE - message.tow % SECONDS_PER_DAY; // src/sbas.c:237
    if t <= -HALF_DAY {
        t += SECONDS_PER_DAY; // src/sbas.c:238
    } else if t > HALF_DAY {
        t -= SECONDS_PER_DAY; // src/sbas.c:239
    }
    let t0 = Time::from_gps_week(message.week, f64::from(message.tow.saturating_add(t))).ok()?; // src/sbas.c:241
    let tof = Time::from_gps_week(message.week, f64::from(message.tow)).ok()?; // src/sbas.c:242
    let (ura_pos, ura_len) = URA_FIELD;
    let sva = bits::get_bitu(msg, ura_pos, ura_len)? as u8; // src/sbas.c:243
    let mut state = [0.0_f64; 9];
    for (value, (pos, len, scale)) in state.iter_mut().zip(STATE_FIELDS) {
        *value = f64::from(bits::get_bits(msg, pos, len)?) * scale; // src/sbas.c:246-254
    }
    let af0 = f64::from(bits::get_bits(msg, AF0_FIELD.0, AF0_FIELD.1)?) * bits::P2_31;
    let af1 = f64::from(bits::get_bits(msg, AF1_FIELD.0, AF1_FIELD.1)?) * bits::P2_39 / AF1_DIVISOR; // src/sbas.c:256-257
    Some(SbasEphemeris {
        satellite,
        t0,
        tof,
        sva,
        svh: u32::from(sva == URA_UNHEALTHY), // src/sbas.c:244
        position: EcefPosition::from_raw([state[0], state[1], state[2]]),
        velocity: [state[3], state[4], state[5]],
        acceleration: [state[6], state[7], state[8]],
        af0,
        af1,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Source: the first SBAS frame of the public log `testdata/raw/ubx_20080526.ubx` and
    // line 1 of the C log `testdata/reference/ubx_20080526.sbs` (made by `convbin -s`).
    // C line 1: `1481 107965 129  2 : 53099FFD...BB9B80`. The values are worked by hand
    // from `src/sbas.c:903-924`.
    const WORDS: [u32; MESSAGE_WORDS] = [
        0x5309_9FFD,
        0xFFDF_FDFF,
        0xC005_FFDF,
        0xFDFF_FFF5,
        0xFFDF_FC00,
        0x5FFF_FBB9,
        0xFBB9_BB9B,
        0x6ED5_5323,
    ];
    const C_LINE_HEX: &str = "53099FFDFFDFFDFFC005FFDFFDFFFFF5FFDFFC005FFFFBB9FBB9BB9B80";

    fn bytes_of(hex: &str) -> [u8; MESSAGE_BYTES] {
        let mut out = [0_u8; MESSAGE_BYTES];
        for (byte, pair) in out.iter_mut().zip(hex.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap();
        }
        out
    }

    fn time(tow: f64) -> Time {
        Time::from_gps_week(1481, tow).unwrap()
    }

    /// Line 1 of the stored C log `ubx_20080526.sbs` (`sbsoutmsg`, `src/sbas.c:593-602`).
    #[test]
    fn log_line_of_c_line_1() {
        let m = SbasMessage::from_words(time(107_964.999), 129, &WORDS).unwrap();
        let mut text = String::new();
        m.write_log_line(&mut text).unwrap();
        assert_eq!(text, format!("1481 107965 129  2 : {C_LINE_HEX}\n"));
    }

    /// Field widths by hand from `src/sbas.c:599-601`: `%4d %6d %3d %2d : `, `%02X`.
    #[test]
    fn log_line_widths_follow_the_c_format() {
        let m = SbasMessage {
            week: 5,
            tow: 7,
            prn: 120,
            msg: [0; MESSAGE_BYTES],
        };
        let mut text = String::new();
        m.write_log_line(&mut text).unwrap();
        assert_eq!(text, format!("   5      7 120  0 : {}\n", "0".repeat(58)));
    }

    /// The PRN ranges of `convsbs`, by hand from `src/convrnx.c:1210-1222`.
    #[test]
    fn satellite_follows_the_prn_ranges_of_c() {
        let of = |prn: u8| {
            let message = SbasMessage {
                week: 1481,
                tow: 0,
                prn,
                msg: [0; MESSAGE_BYTES],
            };
            message.satellite().map(|sat| (sat.system(), sat.prn()))
        };
        assert_eq!(of(119), None);
        assert_eq!(of(120), Some((System::Sbas, 120)));
        assert_eq!(of(158), Some((System::Sbas, 158)));
        assert_eq!(of(159), None);
        assert_eq!(of(182), None);
        assert_eq!(of(183), Some((System::Qzss, 193)));
        assert_eq!(of(191), Some((System::Qzss, 201)));
        assert_eq!(of(192), None);
    }

    /// The words of the first frame of the public log give the bytes of C log line 1.
    #[test]
    fn words_of_the_c_log_give_the_message() {
        let m = SbasMessage::from_words(time(107_964.999), 129, &WORDS).unwrap();
        assert_eq!((m.week, m.tow, m.prn), (1481, 107_965, 129));
        assert_eq!(m.msg, bytes_of(C_LINE_HEX));
        assert_eq!(m.message_type(), 2);
    }

    /// The CRC test (`src/sbas.c:923`): a changed CRC bit gives `None`.
    #[test]
    fn crc_failure_gives_none() {
        let mut words = WORDS;
        words[MESSAGE_WORDS - 1] = 0x6ED5_5322;
        assert_eq!(
            SbasMessage::from_words(time(107_964.999), 129, &words),
            None
        );
    }

    /// `(int)(tow+DTTOL)` (`src/sbas.c:914`): 99.98 + 0.025 gives 100, 99.97 + 0.025 gives
    /// 99.
    #[test]
    fn tow_takes_dttol() {
        let tow = |t| SbasMessage::from_words(time(t), 129, &WORDS).unwrap().tow;
        assert_eq!(tow(99.98), 100);
        assert_eq!(tow(99.97), 99);
    }

    // Source: the messages of type 9 of the C log `testdata/reference/ubx_20080526.sbs`,
    // in file order, as `(week, tow, prn, hex)`. The expected records are the `S` records
    // of `testdata/reference/ubx_20080526_304.nav` (`outrnxhnavb`, `src/rinex.c:3058-3086`),
    // printed with 12 digits, so each value is checked within half a print step.
    pub(crate) const TYPE_9: [(i32, i32, u8, &str); 6] = [
        (
            1481,
            108_024,
            137,
            "C626CCA88D3219858A4019DD9FFF4CDFBEF7F393FE1B00809003F78280",
        ),
        (
            1481,
            108_028,
            129,
            "5326A0A88D3F36BCF2848B507FDA7DCFBC5FEB97FFFC00008017E1FD00",
        ),
        (
            1481,
            108_102,
            129,
            "C626A0A88D3F36BCF2848B507FDA7DCFBC5FEB97FFFC00008017E1FD00",
        ),
        (
            1481,
            108_107,
            137,
            "9A26CCA88D3219858A4019DD9FFF4CDFBEF7F393FE1B00809003F78280",
        ),
        (
            1481,
            108_203,
            129,
            "9A26A4AA8D3F3635A2848A0EDFDA7EBFBC67EC20001100408017E07C80",
        ),
        (
            1481,
            108_203,
            137,
            "9A26D0AA8D321903BA40191C5FFEFF3FBF5FF44FFE1C00C0A003F8C280",
        ),
    ];

    pub(crate) fn message((week, tow, prn, hex): (i32, i32, u8, &str)) -> SbasMessage {
        SbasMessage {
            week,
            tow,
            prn,
            msg: bytes_of(hex),
        }
    }

    fn tow_of(time: Time) -> f64 {
        time - Time::from_gps_week(1481, 0.0).unwrap()
    }

    /// The six type 9 messages of the C log: the first and the third of each PRN give
    /// records, the second of each PRN has the `t0` of the first and gives none. The
    /// first record equals the first `S` record of the file; the order of `records()` is
    /// the C array order.
    #[test]
    fn c_log_type_9_messages_give_the_c_records() {
        let mut nav = SbasNav::new();
        let got: Vec<Option<SbasEphemeris>> =
            TYPE_9.iter().map(|m| nav.push(&message(*m))).collect();
        let some: Vec<bool> = got.iter().map(Option::is_some).collect();
        assert_eq!(some, [true, true, false, false, true, true]);
        let first = got[0].as_ref().unwrap();
        assert_eq!(first.satellite, Satellite::new(System::Sbas, 137).unwrap());
        assert_eq!(tow_of(first.t0), 107_968.0);
        assert_eq!(tow_of(first.tof), 108_024.0);
        assert_eq!((first.sva, first.svh), (6, 0));
        assert!((first.af0 - -0.158324837685e-7).abs() < 0.51e-19);
        assert!((first.af1 - 0.909494701773e-11).abs() < 0.51e-23);
        assert!((first.position.as_array()[0] / 1E3 - -0.345443391200e5).abs() < 0.51e-7);
        assert!((first.velocity[0] / 1E3 - -0.130125000000e-2).abs() < 0.51e-14);
        assert!((first.acceleration[0] / 1E3 - 0.250000000000e-7).abs() < 0.51e-19);
        let order: Vec<(u8, f64)> = nav
            .records()
            .map(|r| (r.satellite.prn(), tow_of(r.t0)))
            .collect();
        assert_eq!(
            order,
            [
                (129, 108_224.0),
                (137, 108_224.0),
                (129, 107_968.0),
                (137, 107_968.0)
            ]
        );
    }

    /// The URA index 15 gives the health 1, the index 14 the health 0 (`src/sbas.c:243-244`),
    /// by hand with made-up messages.
    #[test]
    fn ura_index_15_is_unhealthy() {
        for (ura, svh) in [(15, 1), (14, 0)] {
            let mut m = message(TYPE_9[0]);
            bits::set_bitu(&mut m.msg, 35, 4, ura).unwrap();
            let record = SbasNav::new().push(&m).unwrap();
            assert_eq!((u32::from(record.sva), record.svh), (ura, svh), "ura {ura}");
        }
    }

    /// A message of week 0 (`src/sbas.c:432`) and a message of another type give no
    /// record.
    #[test]
    fn week_0_and_other_types_give_none() {
        let mut nav = SbasNav::new();
        let mut week_0 = message(TYPE_9[0]);
        week_0.week = 0;
        assert_eq!(nav.push(&week_0), None);
        let type_2 = SbasMessage::from_words(time(107_964.999), 129, &WORDS).unwrap();
        assert_eq!(nav.push(&type_2), None);
        assert_eq!(nav.records().count(), 0);
    }

    /// A PRN with no satellite (`src/sbas.c:233-236`) gives no record.
    #[test]
    fn prn_without_satellite_gives_none() {
        let mut nav = SbasNav::new();
        for prn in [119, 159] {
            let mut m = message(TYPE_9[0]);
            m.prn = prn;
            assert_eq!(nav.push(&m), None, "prn {prn}");
        }
    }

    /// The wrap of `t` at half a day (`src/sbas.c:237-239`), by hand with made-up
    /// messages: `(tow, field, t0 - week start)`.
    #[test]
    fn t_wraps_at_half_a_day() {
        for (tow, field, expected) in [
            (100, 5399, -16.0),
            (86_300, 0, 86_400.0),
            (0, 2700, 43_200.0),
            (43_200, 0, 86_400.0),
        ] {
            let mut m = message(TYPE_9[0]);
            m.tow = tow;
            bits::set_bitu(&mut m.msg, 8, 6, 9).unwrap();
            bits::set_bitu(&mut m.msg, 22, 13, field).unwrap();
            let record = SbasNav::new().push(&m).unwrap();
            assert_eq!(tow_of(record.t0), expected, "tow {tow} field {field}");
        }
    }
}
