// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Decoder of the BeiDou D1 and D2 navigation messages.
//!
//! [`BeidouNav`] keeps the subframes of every BeiDou satellite. [`BeidouNav::push`] takes the
//! ten words of one subframe (30 bits each) as a receiver delivers them and gives a
//! [`NavEvent::Ephemeris`] when the last subframe of a new ephemeris arrives, and a
//! [`NavEvent::BeiDouKlobuchar`] for a D1 subframe 5 with the page 10 (KB3). The satellites
//! of the IGSO and MEO orbits send the message D1, the GEO satellites send D2
//! (`is_geo`). The signals B1I and B2I carry the same data, and the decoder does not ask
//! which signal a subframe came from.
//!
//! It ports these functions of the reference commit (RTKLIB-EX `62d4677`):
//!
//! - `decode_cnav` (`src/rcv/ublox.c:1047-1108`): the ten words go, 30 bits each, into a
//!   buffer of 38 bytes (`src/rcv/ublox.c:1058-1060`); the subframe id (3 bits at bit 15)
//!   must be 1 to 5 (`src/rcv/ublox.c:1061-1065`). A satellite with the PRN 6 to 58 sends D1
//!   (`src/rcv/ublox.c:1068`): subframes 1 to 3 are stored in the row `id - 1` of the buffer
//!   of the satellite and subframe 3 starts the decoder (`src/rcv/ublox.c:1069-1073`). Any
//!   other satellite is a GEO and sends D2 (`src/rcv/ublox.c:1082-1099`): a subframe 1 holds
//!   the page number (4 bits at bit 42); it must be 1 to 10, the subframe is stored in the
//!   row `page - 1`, and only the page 10 starts the decoder. A new record is made only when
//!   its `toe` differs from the `toe` of the last record of the satellite
//!   (`src/rcv/ublox.c:1100-1107`, C without the receiver option `-EPHALL`);
//! - `decode_bds_d1_ion` (`src/rcvraw.c:625-643`): the eight ionosphere values of the D1
//!   subframe 1 row, see KB3 (`decode_d1_ionosphere`);
//! - `decode_bds_d1_eph` (`src/rcvraw.c:551-623`) and `decode_bds_d2_eph`
//!   (`src/rcvraw.c:694-811`): the fields, the checks and the times. The readers of split
//!   fields are `get_bitu_parts` and `get_bits_parts` of the module `bits`, which port
//!   `getbitu2`, `getbitu3`, `getbits2`, `getbits3`, `merge_two_u` and `merge_two_s`
//!   (`src/rcvraw.c:73-108`).
//!
//! `SfrbxDecoder` also takes the signals of BeiDou in C order: `sigId` 6 (B-CNAV1) and 8
//! (B-CNAV2) give nothing (`src/rcv/ublox.c:1231-1240`), every other `sigId` goes here
//! (`src/rcv/ublox.c:1241`). The message UBX-TRK-SFRBX (`src/rcv/ublox.c:1270`) has no
//! decoder in this library.
//!
//! # Sources of the layout
//!
//! The layout is the one of the C code (`src/rcvraw.c:551-623` and `694-811`, the table of
//! the unit tests cites the line of each field). The BeiDou interface control document was
//! not read for this decoder: a layout error that C and this port share is not found by a
//! check, and the section and table numbers of the document are `unknown`.
//!
//! # Differences from C
//!
//! - KB1: the week of `toe`. When `toes` and the time of week of the transmission `sow1`
//!   are more than half a week apart, C gives `week - 1` where this port gives `week + 1`
//!   (and the other way): C adds a week when `toes>sow1+302400.0` and subtracts one when
//!   `toes<sow1-302400.0` (`src/rcvraw.c:615-616`, `803-804`), the opposite of its own GPS
//!   rule (`src/rcvraw.c:1086-1087`). Example: `sow1` 604000 and `toes` 0: the toe is 800 s
//!   after the transmission, in the next week; the GPS rule and this port give `week + 1`, C
//!   gives `week - 1`. `toe`, `toc` and `week` then differ by two weeks, `ttr` is equal
//!   (C makes `ttr` from the week of the message before the change, `src/rcvraw.c:614`,
//!   `802`). The port follows the time: it uses the one function `week_of_toe` of the module
//!   `bits`, as GPS, QZSS and Galileo do.
//! - KB2: the eccentricity of D2 is read as an unsigned number. C reads its high part signed
//!   (`src/rcvraw.c:736`) and joins it with `merge_two_s` (`src/rcvraw.c:796`), while D1 reads
//!   it unsigned (`src/rcvraw.c:578`). The two differ only when the top bit of the 32 bits is
//!   set, that is for an eccentricity of 0.25 or more (`2^31` times `2^-33`), which no
//!   satellite has.
//! - KB3: UTC parameters not given (`src/rcvraw.c:645-665`, `src/rcvraw.c:813-834`): no
//!   [`NavEvent`] carries BeiDou UTC values. D1 ionosphere values are given (see
//!   `decode_bds_d1_ion`, `src/rcvraw.c:625-643`) as [`NavEvent::BeiDouKlobuchar`], for D1
//!   subframe 5 with page 10 when subframe 1 is stored (C `decode_bds_d1` with `ion` and
//!   `utc` both asked, `src/rcv/ublox.c:1075`, so page test of `decode_bds_d1_utc` also
//!   holds, `src/rcvraw.c:651-654`). D1 subframe 4 and every D2 subframe 5 give `None`; D1
//!   subframes 4 and 5 are not stored. C stores them (`src/rcv/ublox.c:1069`), and for D2
//!   page 102 writes 38 bytes past end of row of the satellite (`src/rcv/ublox.c:1093`; row
//!   has 380 bytes, `src/rtklib.h:1259`), into row 0 of next satellite number. Not ported.
//!   Effect: page 102 of GEO PRN 5 puts a subframe with id 5 into row 0 (subframe 1) of
//!   PRN 6 (D1). Until PRN 6 sends next subframe 1, C gives no ephemeris of PRN 6
//!   (`src/rcvraw.c:600`) and stores no ionosphere from its subframe 5 page 10 (guard
//!   `src/rcvraw.c:632`, return 0 at `src/rcv/ublox.c:1075`; `ion_cmp` keeps older value);
//!   this port gives both. Page 102 of GEO PRN 1 to 4 lands in row 0 (D2 page 1) of PRN 2
//!   to 5.
//! - KB4: a subframe id outside 1 to 5 gives `None` here (`Ok(None)` in `SfrbxDecoder`). C
//!   returns -1, an error (`src/rcv/ublox.c:1062-1065`). `convbin` skips both.
//!
//! Public [`BeidouNav::push`] suppresses records with unchanged `toe`, also when other
//! fields changed. UBX callers can emit every completed record with [all ephemerides][all].
//!
//! [all]: crate::ubx::decoder::UbxDecoder::set_all_ephemerides
//!
//! Not a difference: the subframes of B1I and B2I of one satellite share one buffer (C has one
//! row set for each satellite); the new-record rule uses the `toe` only (the GPS rule uses more
//! values); C never reads the row of the D1 subframe 4, and reads the row of the subframe 5
//! only right after it stores it: the page test (`src/rcvraw.c:654`; the port reads the same
//! bits from the words that came in) and the UTC values (`src/rcvraw.c:656-662`, KB3).
//!
//! # Time
//!
//! The decoder needs no receiver time: the BeiDou week of the message has 13 bits and needs no
//! rollover. `week` of the record is the BeiDou week of `toe` (as the core type says) and
//! `toes` is the time of week in BDT. `ttr`, `toe` and `toc` are GPS times: the BDT value plus
//! 14 s (`bdt2gpst`, `src/rtkcmn.c:1958-1961`).
//!
//! # Memory
//!
//! For each BeiDou satellite that sent a message the decoder keeps a buffer of 380 bytes (ten
//! rows of 38 bytes, as the C row `src/rtklib.h:1259`), the last record, and one node of a
//! `BTreeMap`. There are at most 50 BeiDou satellites.
//!
//! # Example
//!
//! ```
//! use rtklib2_core::sat::{Satellite, System};
//! use rtklib2_formats::navmsg::beidou::{BeidouNav, WORDS_PER_SUBFRAME};
//!
//! let mut decoder = BeidouNav::new();
//! let sat = Satellite::new(System::BeiDou, 8)?;
//! // Ten words that are all zero: the subframe id is 0, so nothing is made.
//! assert!(decoder.push(sat, &[0; WORDS_PER_SUBFRAME]).is_none());
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

use alloc::collections::BTreeMap;

use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::ephemeris::{Ephemeris, GroupDelay};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::NavEvent;
use super::bits::{
    P2_6, P2_19, P2_24, P2_27, P2_30, P2_31, P2_33, P2_43, P2_50, P2_66_RCVRAW, P2P11, P2P14,
    P2P16, SC2RAD, get_bits_parts, get_bitu, get_bitu_parts, set_bitu, week_of_toe,
};

/// Number of words of a subframe (C: the loop `i<10`, `src/rcv/ublox.c:1058`; the length test
/// `raw->len<48+off`, `src/rcv/ublox.c:1054`).
pub const WORDS_PER_SUBFRAME: usize = 10;

/// Number of bits of a word of the subframe that the buffer keeps: 30 (C:
/// `setbitu(buff,30*i,30,U4(p))`, `src/rcv/ublox.c:1059`). The two top bits of the 32-bit word
/// of the message are not kept.
const PACKED_WORD_BITS: usize = 30;

/// Number of bytes of the subframe buffer and of a row of the satellite buffer (C: `buff[38]`,
/// `src/rcv/ublox.c:1051`; `(id-1)*38`, `src/rcv/ublox.c:1069`).
const ROW_BYTES: usize = 38;

/// Number of bits of a row (C: `i=8*38*k`, `src/rcvraw.c:558`).
const ROW_BITS: usize = 8 * ROW_BYTES;

/// Number of rows of the buffer of a satellite: the D2 pages 1 to 10 (C: the page number is
/// at most 10, `src/rcv/ublox.c:1085`; the row of the satellite has 380 bytes,
/// `src/rtklib.h:1259`).
const ROW_COUNT: usize = 10;

/// Size of the buffer of a satellite in bytes (380).
const BUFFER_BYTES: usize = ROW_COUNT * ROW_BYTES;

/// The buffer of a satellite: the rows of the D1 subframes 1 to 3 or of the D2 pages 1 to 10.
type Buffer = [u8; BUFFER_BYTES];

/// Bit position and width of the subframe id (C: `getbitu(buff,15,3)`,
/// `src/rcv/ublox.c:1061`).
const SUBFRAME_ID_AT: usize = 15;
const SUBFRAME_ID_BITS: usize = 3;

/// The subframe ids that C accepts (C: `id<1||5<id`, `src/rcv/ublox.c:1062`).
const MIN_SUBFRAME_ID: u32 = 1;
const MAX_SUBFRAME_ID: u32 = 5;

/// The D1 subframe that starts the decoder (C: `id==3`, `src/rcv/ublox.c:1071`). The D1
/// subframes 1 to 3 are stored; this one is also the last stored.
const D1_LAST_ID: u32 = 3;

/// The D1 subframe id that starts the ionosphere decoder (C: `id==5`,
/// `src/rcv/ublox.c:1074`).
const D1_ION_ID: u32 = 5;

/// The page of the D1 subframe 5 that the ionosphere decoder needs: 10 (C: the test of
/// `decode_bds_d1_utc`, `getbitu(buff,i+43,7)!=10`, `src/rcvraw.c:654`).
const D1_ION_PAGE_AT: usize = 43;
const D1_ION_PAGE_BITS: usize = 7;
const D1_ION_PAGE: u32 = 10;

/// The D2 subframe id that holds the pages 1 to 10 (C: `id == 1`, `src/rcv/ublox.c:1083`).
const D2_EPHEMERIS_ID: u32 = 1;

/// Bit position and width of the D2 page number (C: `getbitu(buff, 42, 4)`,
/// `src/rcv/ublox.c:1084`).
const D2_PAGE_AT: usize = 42;
const D2_PAGE_BITS: usize = 4;

/// The pages of D2 that are stored (C: `pgn < 1 || pgn > 10`, `src/rcv/ublox.c:1085`) and the
/// page that starts the decoder (C: `pgn!=10`, `src/rcv/ublox.c:1087`).
const D2_FIRST_PAGE: u32 = 1;
const D2_LAST_PAGE: u32 = 10;

/// A BeiDou satellite with a PRN up to this value is a GEO. C: `prn<=5`,
/// `src/rcv/ublox.c:495`, and `src/ephemeris.c:265`.
const GEO_LAST_LOW_PRN: u8 = 5;

/// A BeiDou satellite with a PRN from this value is a GEO. C: `prn>=59`,
/// `src/rcv/ublox.c:495`, and `src/ephemeris.c:265`.
const GEO_FIRST_HIGH_PRN: u8 = 59;

/// Whether a BeiDou satellite is a GEO (it sends D2) by its PRN. C: `prn<=5||prn>=59`,
/// `src/rcv/ublox.c:495`; its complement, `prn>=6&&prn<=58`, is the test of D1 at
/// `src/rcv/ublox.c:1068`.
///
/// The same rule is in `rtklib2_core::sat::Satellite::is_beidou_geo` (C `src/ephemeris.c:265`).
///
/// The decoder cannot see a PRN above 50, because the PRN range of BeiDou stops there
/// (`src/rtklib.h:210-211`); the upper rule is here for the day that range changes.
pub(crate) fn is_geo(prn: u8) -> bool {
    prn <= GEO_LAST_LOW_PRN || prn >= GEO_FIRST_HIGH_PRN
}

/// A part of a field: the row of the buffer, the bit position in the row and the width.
type Part = (usize, usize, usize);

/// The position of a part in the bits of the buffer.
fn absolute((row, pos, len): Part) -> (usize, usize) {
    (row * ROW_BITS + pos, len)
}

/// A field that is split in `N` parts as an unsigned number, the most significant part first.
fn unsigned<const N: usize>(buff: &Buffer, parts: [Part; N]) -> Option<u32> {
    get_bitu_parts(buff, &parts.map(absolute))
}

/// A field that is split in `N` parts as a two's complement number.
fn signed<const N: usize>(buff: &Buffer, parts: [Part; N]) -> Option<i32> {
    get_bits_parts(buff, &parts.map(absolute))
}

// ----- The rows (C: `i=8*38*k`) -----

/// The rows of the D1 subframes 1, 2 and 3 (`src/rcvraw.c:558`, `572`, `586`).
const D1_SF1: usize = 0;
const D1_SF2: usize = 1;
const D1_SF3: usize = 2;

/// The rows of the D2 pages 1, 3, 4, 5, 6, 7, 8, 9 and 10 (`src/rcvraw.c:705`, `716`, `722`,
/// `730`, `738`, `746`, `754`, `762`, `769`). The page 2 is not read.
const D2_P1: usize = 0;
const D2_P3: usize = 2;
const D2_P4: usize = 3;
const D2_P5: usize = 4;
const D2_P6: usize = 5;
const D2_P7: usize = 6;
const D2_P8: usize = 7;
const D2_P9: usize = 8;
const D2_P10: usize = 9;

// ----- Fields that every D1 subframe and D2 page has -----

/// The time of week of the transmission `sow` (8 and 12 bits) in the row `row`
/// (`src/rcvraw.c:560`, `574`, `588`, `707`, `718`, `724`, `732`, `740`, `748`, `756`, `764`,
/// `771`).
const fn sow_parts(row: usize) -> [Part; 2] {
    [(row, 18, 8), (row, 30, 12)]
}

/// The numbers of the D1 subframes 1, 2 and 3 in the order of the rows (C: `frn1!=1||frn2!=2||
/// frn3!=3`, `src/rcvraw.c:600`).
const D1_FRN: (u32, u32, u32) = (1, 2, 3);

/// The D1 subframe number `frn` (3 bits) in the row `row` (`src/rcvraw.c:559`, `573`, `587`).
const fn frn_part(row: usize) -> [Part; 1] {
    [(row, 15, 3)]
}

/// The D2 page number `pgn` (4 bits) in the row `row` (`src/rcvraw.c:706`, `717`, `723`, `731`,
/// `739`, `747`, `755`, `763`, `770`).
const fn pgn_part(row: usize) -> [Part; 1] {
    [(row, 42, 4)]
}

// ----- D1 fields (C `decode_bds_d1_eph`, `src/rcvraw.c:551-623`) -----

/// D1 subframe 1.
const D1_SVH: [Part; 1] = [(D1_SF1, 42, 1)]; // src/rcvraw.c:561
const D1_AODC: [Part; 1] = [(D1_SF1, 43, 5)]; // src/rcvraw.c:562
const D1_URAI: [Part; 1] = [(D1_SF1, 48, 4)]; // src/rcvraw.c:563
const D1_WEEK: [Part; 1] = [(D1_SF1, 60, 13)]; // src/rcvraw.c:564
const D1_TOC: [Part; 2] = [(D1_SF1, 73, 9), (D1_SF1, 90, 8)]; // src/rcvraw.c:565
const D1_TGD1: [Part; 1] = [(D1_SF1, 98, 10)]; // src/rcvraw.c:566
const D1_TGD2: [Part; 2] = [(D1_SF1, 108, 4), (D1_SF1, 120, 6)]; // src/rcvraw.c:567
const D1_F2: [Part; 1] = [(D1_SF1, 214, 11)]; // src/rcvraw.c:568
const D1_F0: [Part; 2] = [(D1_SF1, 225, 7), (D1_SF1, 240, 17)]; // src/rcvraw.c:569
const D1_F1: [Part; 2] = [(D1_SF1, 257, 5), (D1_SF1, 270, 17)]; // src/rcvraw.c:570

/// D1 subframe 2.
const D1_DELN: [Part; 2] = [(D1_SF2, 42, 10), (D1_SF2, 60, 6)]; // src/rcvraw.c:575
const D1_CUC: [Part; 2] = [(D1_SF2, 66, 16), (D1_SF2, 90, 2)]; // src/rcvraw.c:576
const D1_M0: [Part; 2] = [(D1_SF2, 92, 20), (D1_SF2, 120, 12)]; // src/rcvraw.c:577
const D1_E: [Part; 2] = [(D1_SF2, 132, 10), (D1_SF2, 150, 22)]; // src/rcvraw.c:578
const D1_CUS: [Part; 1] = [(D1_SF2, 180, 18)]; // src/rcvraw.c:579
const D1_CRC: [Part; 2] = [(D1_SF2, 198, 4), (D1_SF2, 210, 14)]; // src/rcvraw.c:580
const D1_CRS: [Part; 2] = [(D1_SF2, 224, 8), (D1_SF2, 240, 10)]; // src/rcvraw.c:581
const D1_SQRT_A: [Part; 2] = [(D1_SF2, 250, 12), (D1_SF2, 270, 20)]; // src/rcvraw.c:582

/// D1 subframe 2 and 3: `toe` is the 2 most significant bits of subframe 2 (`toe1`,
/// `src/rcvraw.c:583`) joined with the 15 least significant bits of subframe 3 (`toe2`,
/// `src/rcvraw.c:589`) by `merge_two_u(toe1,toe2,15)` (`src/rcvraw.c:597`).
const D1_TOE: [Part; 3] = [(D1_SF2, 290, 2), (D1_SF3, 42, 10), (D1_SF3, 60, 5)];

/// D1 subframe 3.
const D1_I0: [Part; 2] = [(D1_SF3, 65, 17), (D1_SF3, 90, 15)]; // src/rcvraw.c:590
const D1_CIC: [Part; 2] = [(D1_SF3, 105, 7), (D1_SF3, 120, 11)]; // src/rcvraw.c:591
const D1_OMGD: [Part; 2] = [(D1_SF3, 131, 11), (D1_SF3, 150, 13)]; // src/rcvraw.c:592
const D1_CIS: [Part; 2] = [(D1_SF3, 163, 9), (D1_SF3, 180, 9)]; // src/rcvraw.c:593
const D1_IDOT: [Part; 2] = [(D1_SF3, 189, 13), (D1_SF3, 210, 1)]; // src/rcvraw.c:594
const D1_OMG0: [Part; 2] = [(D1_SF3, 211, 21), (D1_SF3, 240, 11)]; // src/rcvraw.c:595
const D1_OMG: [Part; 2] = [(D1_SF3, 251, 11), (D1_SF3, 270, 21)]; // src/rcvraw.c:596

/// The ionosphere values of the D1 subframe 1 (C `decode_bds_d1_ion`, `src/rcvraw.c:634-641`):
/// alpha 0 to 3, beta 0 to 3 in the order of `ion[0-7]`.
const D1_ION_ALPHA: [[Part; 1]; 4] = [
    [(D1_SF1, 126, 8)],
    [(D1_SF1, 134, 8)],
    [(D1_SF1, 150, 8)],
    [(D1_SF1, 158, 8)],
];
/// `ion[4]` (6 + 2 bits) and `ion[7]` (4 + 4 bits) are split (`getbits2`, `src/rcvraw.c:638`,
/// `641`); `ion[5]` and `ion[6]` are one part (`src/rcvraw.c:639-640`).
const D1_ION_BETA0: [Part; 2] = [(D1_SF1, 166, 6), (D1_SF1, 180, 2)];
const D1_ION_BETA1: [Part; 1] = [(D1_SF1, 182, 8)];
const D1_ION_BETA2: [Part; 1] = [(D1_SF1, 190, 8)];
const D1_ION_BETA3: [Part; 2] = [(D1_SF1, 198, 4), (D1_SF1, 210, 4)];

/// The step of the time of week from one D1 subframe to the next: 6 s (C: `sow1+6`,
/// `sow2+6`, `src/rcvraw.c:604`).
const D1_SOW_STEP: u32 = 6;

// ----- D2 fields (C `decode_bds_d2_eph`, `src/rcvraw.c:694-811`) -----

/// D2 page 1.
const D2_SVH: [Part; 1] = [(D2_P1, 46, 1)]; // src/rcvraw.c:708
const D2_AODC: [Part; 1] = [(D2_P1, 47, 5)]; // src/rcvraw.c:709
const D2_URAI: [Part; 1] = [(D2_P1, 60, 4)]; // src/rcvraw.c:710
const D2_WEEK: [Part; 1] = [(D2_P1, 64, 13)]; // src/rcvraw.c:711
const D2_TOC: [Part; 2] = [(D2_P1, 77, 5), (D2_P1, 90, 12)]; // src/rcvraw.c:712
const D2_TGD1: [Part; 1] = [(D2_P1, 102, 10)]; // src/rcvraw.c:713
const D2_TGD2: [Part; 1] = [(D2_P1, 120, 10)]; // src/rcvraw.c:714

/// D2 fields that are split over two pages: the first part is the most significant (the
/// `merge_two_s` of `src/rcvraw.c:794-800`, which C joins as `(high<<n)+low`; `e` is read
/// unsigned, KB2), with the C line of the high part and of the low part.
///
/// `f1`: page 3 (`src/rcvraw.c:720`) and page 4 (`src/rcvraw.c:725`), `src/rcvraw.c:794`.
const D2_F1: [Part; 3] = [(D2_P3, 132, 4), (D2_P4, 46, 6), (D2_P4, 60, 12)];
/// `cuc`: page 4 (`src/rcvraw.c:728`) and page 5 (`src/rcvraw.c:733`), `src/rcvraw.c:795`.
const D2_CUC: [Part; 2] = [(D2_P4, 120, 14), (D2_P5, 46, 4)];
/// `e`: page 5 (`src/rcvraw.c:736`) and page 6 (`src/rcvraw.c:741`), `src/rcvraw.c:796`.
const D2_E: [Part; 3] = [(D2_P5, 124, 10), (D2_P6, 46, 6), (D2_P6, 60, 16)];
/// `cic`: page 6 (`src/rcvraw.c:743`) and page 7 (`src/rcvraw.c:749`), `src/rcvraw.c:797`.
const D2_CIC: [Part; 3] = [(D2_P6, 124, 10), (D2_P7, 46, 6), (D2_P7, 60, 2)];
/// `i0`: page 7 (`src/rcvraw.c:752`) and page 8 (`src/rcvraw.c:757`), `src/rcvraw.c:798`.
const D2_I0: [Part; 4] = [
    (D2_P7, 105, 7),
    (D2_P7, 120, 14),
    (D2_P8, 46, 6),
    (D2_P8, 60, 5),
];
/// `OMGd`: page 8 (`src/rcvraw.c:760`) and page 9 (`src/rcvraw.c:765`), `src/rcvraw.c:799`.
const D2_OMGD: [Part; 3] = [(D2_P8, 109, 3), (D2_P8, 120, 16), (D2_P9, 46, 5)];
/// `omg`: page 9 (`src/rcvraw.c:767`) and page 10 (`src/rcvraw.c:772`), `src/rcvraw.c:800`.
const D2_OMG: [Part; 3] = [(D2_P9, 99, 13), (D2_P9, 120, 14), (D2_P10, 46, 5)];

/// D2 fields of one page.
const D2_F0: [Part; 2] = [(D2_P3, 100, 12), (D2_P3, 120, 12)]; // src/rcvraw.c:719
const D2_F2: [Part; 2] = [(D2_P4, 72, 10), (D2_P4, 90, 1)]; // src/rcvraw.c:726
const D2_DELN: [Part; 1] = [(D2_P4, 96, 16)]; // src/rcvraw.c:727
const D2_M0: [Part; 3] = [(D2_P5, 50, 2), (D2_P5, 60, 22), (D2_P5, 90, 8)]; // src/rcvraw.c:734
const D2_CUS: [Part; 2] = [(D2_P5, 98, 14), (D2_P5, 120, 4)]; // src/rcvraw.c:735
const D2_SQRT_A: [Part; 3] = [(D2_P6, 76, 6), (D2_P6, 90, 22), (D2_P6, 120, 4)]; // src/rcvraw.c:742
const D2_CIS: [Part; 1] = [(D2_P7, 62, 18)]; // src/rcvraw.c:750
const D2_TOE: [Part; 2] = [(D2_P7, 80, 2), (D2_P7, 90, 15)]; // src/rcvraw.c:751
const D2_CRC: [Part; 2] = [(D2_P8, 65, 17), (D2_P8, 90, 1)]; // src/rcvraw.c:758
const D2_CRS: [Part; 1] = [(D2_P8, 91, 18)]; // src/rcvraw.c:759
const D2_OMG0: [Part; 3] = [(D2_P9, 51, 1), (D2_P9, 60, 22), (D2_P9, 90, 9)]; // src/rcvraw.c:766
const D2_IDOT: [Part; 2] = [(D2_P10, 51, 1), (D2_P10, 60, 13)]; // src/rcvraw.c:773

/// The step of the time of week from the page 1 to the page 3: 6 s, and from each page to the
/// next one after it: 3 s (C: `sow3!=sow1+6`, `sow4!=sow3+3` and so on, `src/rcvraw.c:782-783`).
const D2_SOW_STEP_FIRST: u32 = 6;
const D2_SOW_STEP: u32 = 3;

/// The pages of D2 after the page 1, in the order of the checks (C: `src/rcvraw.c:776-783`):
/// the row of the page and its number.
const D2_LATER_PAGES: [(usize, u32); 8] = [
    (D2_P3, 3),
    (D2_P4, 4),
    (D2_P5, 5),
    (D2_P6, 6),
    (D2_P7, 7),
    (D2_P8, 8),
    (D2_P9, 9),
    (D2_P10, 10),
];

// ----- Units and scales -----

/// Unit of `toc` and `toe` (s): `*8.0` (C: `src/rcvraw.c:565`, `597`, `712`, `751`).
const TOC_TOE_UNIT_S: u32 = 8;

/// The unit of a raw group delay: 0.1 ns, in the C order `raw*0.1*1E-9` (C:
/// `src/rcvraw.c:566-567`, `713-714`).
const TGD_UNIT_NS: f64 = 0.1;

/// Seconds in a nanosecond (C: `1E-9`, `src/rcvraw.c:566-567`, `713-714`).
const NS_TO_S: f64 = 1E-9;

/// Seconds of `toc` for one step of the issue of data: `iode=((int)(toc_bds/720.0))%240`
/// (C: `src/rcvraw.c:613`, `793`), the step and the modulus.
const IODE_STEP_S: u32 = 720;
const IODE_MODULUS: u32 = 240;

/// The `flag` of a record of D1 (IGSO and MEO: C `eph_bds.flag=1`, `src/rcvraw.c:620`) and of
/// D2 (GEO: C `eph_bds.flag=2`, `src/rcvraw.c:808`).
const FLAG_D1: i32 = 1;
const FLAG_D2: i32 = 2;

/// The `code` of a record: 0, the data source is unknown (C: `src/rcvraw.c:619`, `807`).
const CODE_UNKNOWN: i32 = 0;

/// The `fit` of a record: 0 (C: `eph_bds={0}`, `src/rcvraw.c:553`, `696`).
const FIT_NOT_USED: f64 = 0.0;

/// The raw group delay (an integer of 0.1 ns) in s, in the C order `raw*0.1*1E-9`.
fn group_delay_s(raw: i32) -> f64 {
    f64::from(raw) * TGD_UNIT_NS * NS_TO_S
}

/// The values of a D1 or D2 message that the two decoders read; the rest of the record is
/// made by [`assemble`], so the two messages share the rules of the times.
struct Fields {
    /// `sow1`: the time of week of the first subframe (s).
    sow1: u32,
    /// `week`: the BeiDou week of the message.
    week: u32,
    svh: u32,
    iodc: u32,
    sva: u32,
    /// `toc` and `toe` as raw numbers of 8 s.
    toc_raw: u32,
    toe_raw: u32,
    tgd1: f64,
    tgd2: f64,
    f0: f64,
    f1: f64,
    f2: f64,
    deln: f64,
    cuc: f64,
    m0: f64,
    e: f64,
    cus: f64,
    crc: f64,
    crs: f64,
    sqrt_a: f64,
    i0: f64,
    cic: f64,
    omgd: f64,
    cis: f64,
    idot: f64,
    omg0: f64,
    omg: f64,
    flag: i32,
}

/// Makes the record from the fields: the check of `toc` against `toe`, `iode`, and the times.
///
/// C: `src/rcvraw.c:608-621` (D1) and `788-809` (D2). Gives `None` where C returns 0 (`toc`
/// is not `toe`).
fn assemble(fields: &Fields, satellite: Satellite) -> Option<Ephemeris> {
    // C: `toc_bds!=eph_bds.toes` (`src/rcvraw.c:608`, `788`); both are the raw number times 8.
    if fields.toc_raw != fields.toe_raw {
        return None;
    }
    let toc_s = fields.toc_raw * TOC_TOE_UNIT_S;
    let toes = f64::from(fields.toe_raw * TOC_TOE_UNIT_S);
    // C: `((int)(toc_bds/720.0))%240` (`src/rcvraw.c:613`): `toc` is a whole number of
    // seconds, so the integer division is the same.
    let iode = i32::try_from(toc_s / IODE_STEP_S % IODE_MODULUS).ok()?;
    // C: `ttr` from the week of the message, then the week of `toe` (`src/rcvraw.c:614-618`).
    let week = i32::try_from(fields.week).ok()?;
    let sow1 = f64::from(fields.sow1);
    let ttr = Time::from_bdt_week(week, sow1).ok()?.bdt_to_gps();
    let week = i32::try_from(week_of_toe(i64::from(week), sow1, toes)).ok()?;
    let toe = Time::from_bdt_week(week, toes).ok()?.bdt_to_gps();
    let toc = Time::from_bdt_week(week, f64::from(toc_s))
        .ok()?
        .bdt_to_gps();
    Some(Ephemeris {
        satellite,
        iode,
        iodc: i32::try_from(fields.iodc).ok()?,
        sva: u8::try_from(fields.sva).ok()?,
        svh: fields.svh,
        week,
        code: CODE_UNKNOWN,
        flag: fields.flag,
        toe,
        toc,
        ttr,
        a: fields.sqrt_a * fields.sqrt_a,
        e: fields.e,
        i0: fields.i0,
        omg0: fields.omg0,
        omg: fields.omg,
        m0: fields.m0,
        deln: fields.deln,
        omgd: fields.omgd,
        idot: fields.idot,
        crc: fields.crc,
        crs: fields.crs,
        cuc: fields.cuc,
        cus: fields.cus,
        cic: fields.cic,
        cis: fields.cis,
        toes,
        fit: FIT_NOT_USED,
        f0: fields.f0,
        f1: fields.f1,
        f2: fields.f2,
        group_delay: GroupDelay::BeiDou {
            tgd1: fields.tgd1,
            tgd2: fields.tgd2,
        },
    })
}

/// Reads the D1 subframes 1 to 3 of the buffer and makes the record.
///
/// C: `decode_bds_d1_eph`, `src/rcvraw.c:551-623`. Gives `None` where C returns 0: a
/// subframe number that is not the number of its row (`src/rcvraw.c:600`), a time of week that
/// is not 6 s after the one before (`src/rcvraw.c:604`), and `toc` that is not `toe`.
fn decode_d1(buff: &Buffer, satellite: Satellite) -> Option<Ephemeris> {
    // Subframe 1 (`src/rcvraw.c:558-570`).
    let frn1 = unsigned(buff, frn_part(D1_SF1))?;
    let sow1 = unsigned(buff, sow_parts(D1_SF1))?;
    let svh = unsigned(buff, D1_SVH)?;
    let iodc = unsigned(buff, D1_AODC)?;
    let sva = unsigned(buff, D1_URAI)?;
    let week = unsigned(buff, D1_WEEK)?;
    let toc_raw = unsigned(buff, D1_TOC)?;
    let tgd1 = group_delay_s(signed(buff, D1_TGD1)?);
    let tgd2 = group_delay_s(signed(buff, D1_TGD2)?);
    let f2 = f64::from(signed(buff, D1_F2)?) * P2_66_RCVRAW;
    let f0 = f64::from(signed(buff, D1_F0)?) * P2_33;
    let f1 = f64::from(signed(buff, D1_F1)?) * P2_50;

    // Subframe 2 (`src/rcvraw.c:572-584`).
    let frn2 = unsigned(buff, frn_part(D1_SF2))?;
    let sow2 = unsigned(buff, sow_parts(D1_SF2))?;
    let deln = f64::from(signed(buff, D1_DELN)?) * P2_43 * SC2RAD;
    let cuc = f64::from(signed(buff, D1_CUC)?) * P2_31;
    let m0 = f64::from(signed(buff, D1_M0)?) * P2_31 * SC2RAD;
    let e = f64::from(unsigned(buff, D1_E)?) * P2_33;
    let cus = f64::from(signed(buff, D1_CUS)?) * P2_31;
    let crc = f64::from(signed(buff, D1_CRC)?) * P2_6;
    let crs = f64::from(signed(buff, D1_CRS)?) * P2_6;
    let sqrt_a = f64::from(unsigned(buff, D1_SQRT_A)?) * P2_19;

    // Subframe 3 (`src/rcvraw.c:586-597`).
    let frn3 = unsigned(buff, frn_part(D1_SF3))?;
    let sow3 = unsigned(buff, sow_parts(D1_SF3))?;
    let toe_raw = unsigned(buff, D1_TOE)?;
    let i0 = f64::from(signed(buff, D1_I0)?) * P2_31 * SC2RAD;
    let cic = f64::from(signed(buff, D1_CIC)?) * P2_31;
    let omgd = f64::from(signed(buff, D1_OMGD)?) * P2_43 * SC2RAD;
    let cis = f64::from(signed(buff, D1_CIS)?) * P2_31;
    let idot = f64::from(signed(buff, D1_IDOT)?) * P2_43 * SC2RAD;
    let omg0 = f64::from(signed(buff, D1_OMG0)?) * P2_31 * SC2RAD;
    let omg = f64::from(signed(buff, D1_OMG)?) * P2_31 * SC2RAD;

    // The subframe numbers and the times of week (`src/rcvraw.c:600-607`).
    if (frn1, frn2, frn3) != D1_FRN {
        return None;
    }
    if sow2 != sow1 + D1_SOW_STEP || sow3 != sow2 + D1_SOW_STEP {
        return None;
    }
    assemble(
        &Fields {
            sow1,
            week,
            svh,
            iodc,
            sva,
            toc_raw,
            toe_raw,
            tgd1,
            tgd2,
            f0,
            f1,
            f2,
            deln,
            cuc,
            m0,
            e,
            cus,
            crc,
            crs,
            sqrt_a,
            i0,
            cic,
            omgd,
            cis,
            idot,
            omg0,
            omg,
            flag: FLAG_D1,
        },
        satellite,
    )
}

/// Reads the D2 pages 1 and 3 to 10 of the buffer and makes the record.
///
/// C: `decode_bds_d2_eph`, `src/rcvraw.c:694-811`. Gives `None` where C returns 0: a page
/// number that is not the number of its row (`src/rcvraw.c:776-781`), a time of week that is
/// not 6 s after the page 1 for the page 3 and 3 s after the page before for the others
/// (`src/rcvraw.c:782-787`), and `toc` that is not `toe`. The page 2 is not read.
fn decode_d2(buff: &Buffer, satellite: Satellite) -> Option<Ephemeris> {
    // The page numbers and the times of week (`src/rcvraw.c:776-787`), page 1 first.
    if unsigned(buff, pgn_part(D2_P1))? != D2_FIRST_PAGE {
        return None;
    }
    let sow1 = unsigned(buff, sow_parts(D2_P1))?;
    let mut sow = sow1;
    let mut step = D2_SOW_STEP_FIRST;
    for (row, page) in D2_LATER_PAGES {
        if unsigned(buff, pgn_part(row))? != page {
            return None;
        }
        let next = unsigned(buff, sow_parts(row))?;
        if next != sow + step {
            return None;
        }
        sow = next;
        step = D2_SOW_STEP;
    }

    // Page 1 (`src/rcvraw.c:705-714`).
    let svh = unsigned(buff, D2_SVH)?;
    let iodc = unsigned(buff, D2_AODC)?;
    let sva = unsigned(buff, D2_URAI)?;
    let week = unsigned(buff, D2_WEEK)?;
    let toc_raw = unsigned(buff, D2_TOC)?;
    let tgd1 = group_delay_s(signed(buff, D2_TGD1)?);
    let tgd2 = group_delay_s(signed(buff, D2_TGD2)?);

    // Pages 3 to 10 (`src/rcvraw.c:716-773`), with the joins of `src/rcvraw.c:794-800`.
    let f0 = f64::from(signed(buff, D2_F0)?) * P2_33;
    let f1 = f64::from(signed(buff, D2_F1)?) * P2_50;
    let f2 = f64::from(signed(buff, D2_F2)?) * P2_66_RCVRAW;
    let deln = f64::from(signed(buff, D2_DELN)?) * P2_43 * SC2RAD;
    let cuc = f64::from(signed(buff, D2_CUC)?) * P2_31;
    let m0 = f64::from(signed(buff, D2_M0)?) * P2_31 * SC2RAD;
    let cus = f64::from(signed(buff, D2_CUS)?) * P2_31;
    let e = f64::from(unsigned(buff, D2_E)?) * P2_33;
    let sqrt_a = f64::from(unsigned(buff, D2_SQRT_A)?) * P2_19;
    let cic = f64::from(signed(buff, D2_CIC)?) * P2_31;
    let cis = f64::from(signed(buff, D2_CIS)?) * P2_31;
    let toe_raw = unsigned(buff, D2_TOE)?;
    let i0 = f64::from(signed(buff, D2_I0)?) * P2_31 * SC2RAD;
    let crc = f64::from(signed(buff, D2_CRC)?) * P2_6;
    let crs = f64::from(signed(buff, D2_CRS)?) * P2_6;
    let omgd = f64::from(signed(buff, D2_OMGD)?) * P2_43 * SC2RAD;
    let omg0 = f64::from(signed(buff, D2_OMG0)?) * P2_31 * SC2RAD;
    let omg = f64::from(signed(buff, D2_OMG)?) * P2_31 * SC2RAD;
    let idot = f64::from(signed(buff, D2_IDOT)?) * P2_43 * SC2RAD;
    assemble(
        &Fields {
            sow1,
            week,
            svh,
            iodc,
            sva,
            toc_raw,
            toe_raw,
            tgd1,
            tgd2,
            f0,
            f1,
            f2,
            deln,
            cuc,
            m0,
            e,
            cus,
            crc,
            crs,
            sqrt_a,
            i0,
            cic,
            omgd,
            cis,
            idot,
            omg0,
            omg,
            flag: FLAG_D2,
        },
        satellite,
    )
}

/// Decodes the ionosphere values of the D1 subframe 1 row of the buffer.
///
/// C: `decode_bds_d1_ion`, `src/rcvraw.c:625-643`. The stored subframe 1 must have the
/// subframe id 1 (`src/rcvraw.c:632`), else `None`. The values are `alpha` (`ion[0..4]`) and
/// `beta` (`ion[4..8]`).
fn decode_d1_ionosphere(buff: &Buffer) -> Option<Klobuchar> {
    if unsigned(buff, frn_part(D1_SF1))? != D1_FRN.0 {
        return None;
    }
    let alpha_scale = [P2_30, P2_27, P2_24, P2_24];
    let mut alpha = [0.0; 4];
    for ((value, parts), scale) in alpha.iter_mut().zip(D1_ION_ALPHA).zip(alpha_scale) {
        *value = f64::from(signed(buff, parts)?) * scale;
    }
    let beta = [
        f64::from(signed(buff, D1_ION_BETA0)?) * P2P11,
        f64::from(signed(buff, D1_ION_BETA1)?) * P2P14,
        f64::from(signed(buff, D1_ION_BETA2)?) * P2P16,
        f64::from(signed(buff, D1_ION_BETA3)?) * P2P16,
    ];
    Some(Klobuchar { alpha, beta })
}

/// The state of one satellite: the rows and the last record (C: `raw->subfrm[sat-1]` and
/// `raw->nav.eph[sat-1]`; `None` is the zero `toe` of C that no record has).
#[derive(Clone, Debug)]
struct SatelliteState {
    buffer: Buffer,
    last: Option<Ephemeris>,
}

impl SatelliteState {
    fn new() -> SatelliteState {
        SatelliteState {
            buffer: [0; BUFFER_BYTES],
            last: None,
        }
    }
}

/// Decoder state of the BeiDou D1 and D2 messages: the rows and the last ephemeris of every
/// satellite.
#[derive(Clone, Debug, Default)]
pub struct BeidouNav {
    /// Indexed by the PRN.
    satellites: BTreeMap<u8, SatelliteState>,
}

impl BeidouNav {
    /// A decoder with no data.
    pub fn new() -> BeidouNav {
        BeidouNav::default()
    }

    /// Takes the ten words of one subframe of `satellite`.
    ///
    /// Each word is a 32-bit value as UBX-RXM-SFRBX delivers it: the low 30 bits are the bits
    /// of the message word, the two top bits are not used. C: `decode_cnav`,
    /// `src/rcv/ublox.c:1047-1108`, in this order:
    ///
    /// - `None` for a satellite that is not a BeiDou satellite;
    /// - a subframe id (3 bits at bit 15) outside 1 to 5 gives `None` (KB4);
    /// - a satellite that is not a GEO (`is_geo`) sends D1: the subframes 1 to 3 are stored
    ///   in the row `id - 1`, the subframe 3 can give an ephemeris, the subframe 5 with the
    ///   page 10 (bit 43, 7 bits) gives a [`NavEvent::BeiDouKlobuchar`] when the stored
    ///   subframe 1 has the id 1 (`src/rcv/ublox.c:1074-1078`, KB3), and the subframe 4 and
    ///   the other subframes 5 give `None`; the subframes 4 and 5 are not stored (KB3);
    /// - a GEO satellite sends D2: only the subframe 1 is used, its page number (4 bits at bit
    ///   42) must be 1 to 10 (else `None` and nothing is stored), the subframe is stored in
    ///   the row `page - 1`, and only the page 10 can give a result; the other subframes give
    ///   `None` and are not stored (KB3);
    /// - the result is a [`NavEvent::Ephemeris`] when the subframes or pages are consistent
    ///   (their numbers, their times of week and `toc` equal to `toe`, see the module
    ///   documentation) and the `toe` of the record differs from the `toe` of the last record
    ///   of the satellite (`src/rcv/ublox.c:1100-1107`).
    ///
    /// The rows that no subframe replaced stay in the buffer. This is the C memory of earlier
    /// messages, and the decoder keeps it as C does.
    pub fn push(
        &mut self,
        satellite: Satellite,
        words: &[u32; WORDS_PER_SUBFRAME],
    ) -> Option<NavEvent> {
        self.push_with_all_ephemerides(satellite, words, false)
    }

    pub(crate) fn push_with_all_ephemerides(
        &mut self,
        satellite: Satellite,
        words: &[u32; WORDS_PER_SUBFRAME],
        all_ephemerides: bool,
    ) -> Option<NavEvent> {
        if satellite.system() != System::BeiDou {
            return None;
        }
        // The ten words, 30 bits each (`src/rcv/ublox.c:1058-1060`).
        let mut subframe = [0_u8; ROW_BYTES];
        for (index, word) in words.iter().enumerate() {
            set_bitu(
                &mut subframe,
                PACKED_WORD_BITS * index,
                PACKED_WORD_BITS,
                *word,
            )?;
        }
        let id = get_bitu(&subframe, SUBFRAME_ID_AT, SUBFRAME_ID_BITS)?;
        if !(MIN_SUBFRAME_ID..=MAX_SUBFRAME_ID).contains(&id) {
            return None;
        }
        let geo = is_geo(satellite.prn());
        if !geo && id == D1_ION_ID {
            // C `decode_bds_d1` with `ion` and `utc`: the page 10 test of `decode_bds_d1_utc`
            // (`src/rcvraw.c:654`) reads the subframe that came in.
            if get_bitu(&subframe, D1_ION_PAGE_AT, D1_ION_PAGE_BITS)? != D1_ION_PAGE {
                return None;
            }
            let state = self.satellites.get(&satellite.prn())?;
            return decode_d1_ionosphere(&state.buffer).map(NavEvent::BeiDouKlobuchar);
        }
        // The row of the subframe and whether it starts the decoder.
        let (row, decode) = if geo {
            if id != D2_EPHEMERIS_ID {
                return None;
            }
            let page = get_bitu(&subframe, D2_PAGE_AT, D2_PAGE_BITS)?;
            if !(D2_FIRST_PAGE..=D2_LAST_PAGE).contains(&page) {
                return None;
            }
            (page - D2_FIRST_PAGE, page == D2_LAST_PAGE)
        } else {
            if id > D1_LAST_ID {
                return None;
            }
            (id - MIN_SUBFRAME_ID, id == D1_LAST_ID)
        };
        let at = usize::try_from(row).ok()? * ROW_BYTES;
        let state = self
            .satellites
            .entry(satellite.prn())
            .or_insert_with(SatelliteState::new);
        state.buffer[at..at + ROW_BYTES].copy_from_slice(&subframe);
        if !decode {
            return None;
        }
        let eph = if geo {
            decode_d2(&state.buffer, satellite)?
        } else {
            decode_d1(&state.buffer, satellite)?
        };
        // C: `timediff(eph.toe,raw->nav.eph[sat-1].toe)==0.0` (`src/rcv/ublox.c:1101`).
        if let Some(last) = &state.last
            && !all_ephemerides
            && eph.toe - last.toe == 0.0
        {
            return None;
        }
        state.last = Some(eph.clone());
        Some(NavEvent::Ephemeris(eph))
    }
}

#[cfg(test)]
pub(crate) mod tests;
