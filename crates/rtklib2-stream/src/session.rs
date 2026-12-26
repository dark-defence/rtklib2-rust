// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! A live SPP session for the byte stream of a u-blox receiver.
//!
//! [`UbxSppSession`] takes the bytes (or the frames) of a receiver as they come. For each
//! epoch (RXM-RAWX or RXM-RAW) it gives the result of the SPP engine ([`Spp`]) with the
//! navigation data that came before: a [`Solution`], or the typed reason why there is none.
//! The session does no input or output itself: the caller reads a port and pushes the bytes.
//!
//! It joins the owners [`UbxDecoder`], [`SbasNav`], [`LiveNavigation`] and [`Spp`] and adds no
//! decoding or positioning logic.
//! Decoder source selection reaches the engine unchanged: final primary slots count,
//! including empty slots; raw extra codes never fill them.

//!
//! # Events
//!
//! Each push appends [`SessionEvent`] values to a list of the caller, in the order of the
//! frames. The navigation events of a frame come before the epoch event that uses them.
//!
//! # Routing
//!
//! Frame routing, counters and the queue of early subframe messages are those of
//! [`UbxDecoder`] (module doc of `ubx::decoder` in `rtklib2-formats`). The session adds:
//!
//! * An epoch is solved at once; the result goes into [`SessionEvent::Epoch`] unchanged,
//!   also an error. Before the solve, the satellites of the epoch are sorted by
//!   [`Satellite`] (the order of the satellite numbers of RTKLIB-EX), as the real-time
//!   server of RTKLIB-EX does. RTKLIB-EX also removes a satellite that comes twice; the
//!   decoder never gives one. One [`Spp`] lives until [`UbxSppSession::set_options`], so
//!   it starts each epoch at the last converged position.
//! * A navigation result of a kind that this version does not know is ignored.
//! * A time mark event (UBX-TIM-TM2) is ignored: the session solves epochs and keeps no
//!   event records.
//!
//! [`LiveNavigation`] keeps at most 64 candidate Kepler or GLONASS records plus an
//! expired first per satellite. The newest observed epoch sets the age window. The
//! sorted first still supplies group delay and GLONASS channel. The store keeps every
//! system, also when options use GPS only. SBAS follows [`SbasNav`]: current and previous
//! record of each PRN, at most 78, in decoder order.
//!
//! Before solving, [`LiveNavigation::set_epoch`] checks the satellites requested by
//! [`Spp::state_satellites`] against discarded history. Unsafe rollback or full history
//! gives one [`SessionEvent::Stopped`]. Invalid live input also stops. The failing frame
//! finishes decoding, so its decoder counters are included. Events after the failure
//! within that frame are ignored; subsequent frames and pushes change nothing. Start a
//! new session to resume; no automatic restart. Ordinary [`Spp`] errors stay unchanged.
//!
//! The retained [`Navigation`] view contains active records, each sorted first and
//! current SBAS records. It stays readable after a stop; do not use it to solve then.
//! See [`LiveNavigation`] for record and allocation bounds, including `no_std` use.
//! This session needs `std`. `size_of::<UbxSppSession>()` includes [`SbasNav`]'s 78
//! optional record slots, decoder state and collection headers. Add the core store's
//! allocation bound and the stream buffers separately. Input pieces are at most `F` bytes,
//! where `F` is `MAX_PAYLOAD + FRAME_OVERHEAD`. After a nonterminal scan fewer than `F`
//! unread bytes remain. The reader's backing length is less than `2*F` before parsing,
//! also when a stop leaves a chunk tail. Its retained vector capacity and old/new
//! allocations during growth are separate from these length counts. Let `Q` be
//! `EARLY_SUBFRAME_LIMIT`. The decoder's queue has at most `Q` messages, plus one incoming
//! message: each SFRBX holds at most `u8::MAX` words of `u32` (`numWords`),
//! each RXM-SFRB ten words. Count queue capacity and each word vector capacity too.
//! A complete frame and its decoded events and observations live for one frame.
//! Caller input, options, owned snapshots and the output list are outside the bound.
//!
//! The rules of the routing are those of the test oracle `decode_ubx_log` of the tests of
//! `rtklib2-formats` (the input loop of the C program `convbin`), except the limit of the
//! waiting queue, the sort of the satellites before the solve, and RXM-RAW and RXM-SFRB,
//! which the oracle skips.
//!
//! # C and the known differences
//!
//! RTKLIB-EX: the real-time server decodes the raw bytes of the receiver. For each
//! rover epoch it copies at most 192 observations (twice the 96 that one epoch holds)
//! and runs the RTK engine. It writes a solution only when the status is not "none".
//! The store of the server keeps a current and a previous record of each satellite and
//! copies the ionosphere parameters at each message. It sorts the observations of each
//! epoch by satellite. RAWX with week 0 gives no epoch, RXM-RAW too; SFRBX goes to the
//! decoder of its system, GPS RXM-SFRB goes to the subframe store. For an SBAS message
//! it updates the correction store of the server, which holds 78 records, for every PRN
//! when the SBAS satellite selection is 0 (the default).
//!
//! Known differences from the real-time server of RTKLIB-EX:
//!
//! * LD1 The GPS week of a subframe comes from the receiver time. RTKLIB-EX gets it
//!   from the computer clock.
//! * LD2 Same as KD-UD1 of [`UbxDecoder`] (its live session case). For SBAS this
//!   reaches the solution: a message of type 9 that waits for the first time gives a
//!   record here; C decodes it with time 0 and gets no record that its selection step
//!   takes, so with SBAS in the systems an epoch here can use that satellite before the
//!   next message of type 9 of its PRN, and C cannot.
//! * LD3 The store keeps up to 64 candidates and one expired sorted first per satellite.
//!   C keeps a current and a previous record. Selection can use older records that C
//!   dropped; missing history or full storage stops this session.
//! * LD4 The group delay is the one of the first record in stable sorted order. A late
//!   earlier record can replace it. C takes the current record's delay. For GLONASS it
//!   is the same: C takes the delay of the current record of the slot, on the server
//!   store.
//! * LD5 There is no limit of 192 observations.
//! * LD6 There is an event for every epoch, also without a solution. C writes a solution
//!   only when the status is not "none", and a null solution at most once a second when
//!   there is none.
//! * LD7 The session does not set the computer clock.
//! * LD9 An epoch uses only the navigation data of the frames before it. C decodes all
//!   bytes of one read first and then solves the epochs of that read, so it also uses
//!   navigation data that came after the epoch in the same read.
//!
//! Same as the real-time server of RTKLIB-EX, different from `rnx2rtkp`: the inputs
//! are not rounded.
//!
//! Known difference LD3: an earlier epoch (a receiver reset) is solved when its requested
//! states need no lost record. Otherwise the session stops. C has no time check of an
//! epoch.
//!
//! # Example
//!
//! ```
//! use rtklib2_core::spp::SppOptions;
//! use rtklib2_stream::session::UbxSppSession;
//!
//! let mut session = UbxSppSession::new(SppOptions::default());
//! let mut events = Vec::new();
//! session.push_bytes(&[], &mut events);
//! assert!(events.is_empty());
//! ```

use rtklib2_core::Error;
pub use rtklib2_core::ephemeris::LiveNavigationError;
use rtklib2_core::ephemeris::{LiveNavigation, Navigation};
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::SbasNav;
use rtklib2_formats::raw::RawEvent;
pub use rtklib2_formats::ubx::decoder::EARLY_SUBFRAME_LIMIT;
use rtklib2_formats::ubx::decoder::UbxDecoder;
use rtklib2_formats::ubx::{FRAME_OVERHEAD, Frame, FrameReader, MAX_PAYLOAD, ReaderStats};

/// One maximum frame per feed piece; no unbounded caller chunk stays in the reader.
const FEED_LIMIT: usize = MAX_PAYLOAD + FRAME_OVERHEAD;

/// One result of the session. See the module documentation for the order.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "an event is moved once to the caller; a Box would add one allocation per epoch"
)]
pub enum SessionEvent {
    /// The navigation decoder gave a new ephemeris record of this satellite. The store
    /// applies the checked rules of [`LiveNavigation`]: duplicates and expired records
    /// need not remain in the view. For SBAS the event comes when [`SbasNav::push`] gives
    /// a new record of message type 9.
    Ephemeris {
        /// The satellite of the record.
        satellite: Satellite,
    },
    /// New Klobuchar values of GPS replaced the old ones.
    Klobuchar,
    /// New Klobuchar values of QZSS replaced the old ones
    /// ([`Navigation::qzss_klobuchar`](rtklib2_core::ephemeris::Navigation::qzss_klobuchar)).
    /// The engine uses them only with `SppIonosphere::BroadcastQzss` of
    /// [`SppOptions::ionosphere`].
    QzssKlobuchar,
    /// One epoch (RAWX or RXM-RAW): its time and the result of [`Spp::solve`].
    Epoch {
        /// The time of the epoch (the receiver time of the message).
        time: Time,
        /// The solution, or the reason why the epoch gives none.
        result: Result<Solution, Error>,
    },
    /// Terminal navigation failure. Start a new session to resume calculation.
    Stopped {
        /// Why calculation stopped. This is separate from ordinary solve errors.
        error: LiveNavigationError,
    },
}

/// Counters of a [`UbxSppSession`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionStats {
    /// Counters of the reader of `push_bytes` (zero when only `push_frame` is used).
    pub reader: ReaderStats,
    /// The messages that the decoder counts in `bad_messages` (see [`UbxDecoder::stats`]).
    pub bad_messages: u64,
    /// RAWX messages that give no epoch (week 0, a time that is not valid).
    pub rawx_without_epoch: u64,
    /// SFRBX and RXM-SFRB messages that waited for the first time and were dropped (the
    /// queue was full).
    pub dropped_subframes: u64,
    /// RXM-RAW messages that give no epoch (week 0, a time that is not valid).
    pub rxm_raw_without_epoch: u64,
}

/// The live SPP session of a u-blox receiver. See the module documentation.
///
/// A clone is independent: what one of the two takes does not reach the other.
#[derive(Clone, Debug)]
pub struct UbxSppSession {
    reader: FrameReader,
    decoder: UbxDecoder,
    navigation: LiveNavigation,
    sbas: SbasNav,
    spp: Spp,
}

impl UbxSppSession {
    /// A session with an empty store. `options` go to the [`Spp`] of the session.
    pub fn new(options: SppOptions) -> UbxSppSession {
        UbxSppSession {
            reader: FrameReader::new(),
            decoder: UbxDecoder::new(),
            navigation: LiveNavigation::new(),
            sbas: SbasNav::new(),
            spp: Spp::new(options),
        }
    }

    /// Solves the following epochs with `options`.
    ///
    /// The navigation data, the SBAS records, the decoder with its waiting subframes,
    /// the bytes of the reader and the counters stay. The engine is new, so the first
    /// epoch after the call starts from no position, as in a new session. The call
    /// gives no event. A stopped session stays stopped.
    pub fn set_options(&mut self, options: SppOptions) {
        self.spp = Spp::new(options);
    }

    /// Appends the events of the frames that are complete now to `out`; `out` is not
    /// cleared. The result does not depend on how the stream is split into pieces.
    pub fn push_bytes(&mut self, bytes: &[u8], out: &mut Vec<SessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        for piece in bytes.chunks(FEED_LIMIT) {
            self.reader.push(piece);
            while let Some(frame) = self.reader.next_frame() {
                self.push_frame(&frame, out);
                if self.stopped().is_some() {
                    return;
                }
            }
        }
    }

    /// Appends the events of one frame to `out`. For a caller that cuts the frames itself.
    /// The routing is that of [`UbxDecoder::push_frame`].
    pub fn push_frame(&mut self, frame: &Frame, out: &mut Vec<SessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        let mut raw = Vec::new();
        self.decoder.push_frame(frame, &mut raw);
        self.apply_raw_events(raw, out);
    }

    /// Retained navigation data: active records, sorted first records and current SBAS.
    pub fn navigation(&self) -> &Navigation {
        self.navigation.navigation()
    }

    /// Terminal failure, if calculation stopped. A new session is required to resume.
    pub fn stopped(&self) -> Option<LiveNavigationError> {
        self.navigation.stopped()
    }

    /// The counters of the session.
    pub fn stats(&self) -> SessionStats {
        let stats = self.decoder.stats();
        SessionStats {
            reader: self.reader.stats(),
            bad_messages: stats.bad_messages,
            rawx_without_epoch: stats.rawx_without_epoch,
            dropped_subframes: stats.dropped_subframes,
            rxm_raw_without_epoch: stats.rxm_raw_without_epoch,
        }
    }

    /// Applies the events of the decoder in order: a navigation event goes into the
    /// store, an epoch is solved with the store as it is then.
    fn apply_raw_events(&mut self, raw: Vec<RawEvent>, out: &mut Vec<SessionEvent>) {
        for event in raw {
            if self.stopped().is_some() {
                break;
            }
            match event {
                RawEvent::Epoch(epoch) => self.solve_epoch(epoch, out),
                RawEvent::Navigation(event) => self.apply_nav_event(event, out),
                // `RawEvent` is `#[non_exhaustive]` and lives in another crate. A variant
                // that is added later is ignored until an arm for it is added here.
                _ => {}
            }
        }
    }

    /// Puts the result of a navigation decoder into the store (the one `match` on
    /// [`NavEvent`] of the library outside the decoders).
    fn apply_nav_event(&mut self, event: NavEvent, out: &mut Vec<SessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        let result = match event {
            NavEvent::Ephemeris(ephemeris) => {
                let satellite = ephemeris.satellite;
                self.navigation
                    .insert(ephemeris)
                    .map(|()| SessionEvent::Ephemeris { satellite })
            }
            NavEvent::Klobuchar(klobuchar) => self
                .navigation
                .set_klobuchar(klobuchar)
                .map(|()| SessionEvent::Klobuchar),
            NavEvent::QzssKlobuchar(klobuchar) => self
                .navigation
                .set_qzss_klobuchar(klobuchar)
                .map(|()| SessionEvent::QzssKlobuchar),
            NavEvent::GlonassEphemeris(ephemeris) => {
                let satellite = ephemeris.satellite;
                self.navigation
                    .insert_glonass(ephemeris)
                    .map(|()| SessionEvent::Ephemeris { satellite })
            }
            NavEvent::SbasMessage(message) => {
                let Some(satellite) = self.sbas.push(&message).map(|record| record.satellite)
                else {
                    return;
                };
                self.navigation
                    .replace_sbas(self.sbas.records().cloned())
                    .map(|()| SessionEvent::Ephemeris { satellite })
            }
            // `NavEvent` is `#[non_exhaustive]` and lives in another crate, so the match
            // needs this arm. A variant that is added later is ignored until an arm for
            // it is added here.
            _ => return,
        };
        match result {
            Ok(event) => out.push(event),
            Err(error) => out.push(SessionEvent::Stopped { error }),
        }
    }

    /// Solves one epoch with the store and appends the event.
    fn solve_epoch(&mut self, mut epoch: ObsEpoch, out: &mut Vec<SessionEvent>) {
        if self.stopped().is_some() {
            return;
        }
        sort_satellites(&mut epoch);
        if let Err(error) = self
            .navigation
            .set_epoch(epoch.time, self.spp.state_satellites(&epoch))
        {
            out.push(SessionEvent::Stopped { error });
            return;
        }
        let result = self.spp.solve(&epoch, self.navigation.navigation());
        out.push(SessionEvent::Epoch {
            time: epoch.time,
            result,
        });
    }
}

/// Sorts the satellites of an epoch by [`Satellite`], the order of the satellite numbers
/// of RTKLIB-EX. The satellites of a decoder epoch are unique, so an unstable sort gives
/// one order.
fn sort_satellites(epoch: &mut ObsEpoch) {
    epoch.satellites.sort_unstable_by_key(|obs| obs.satellite);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rtklib2_core::ephemeris::Ephemeris;
    use rtklib2_core::obs::{SatObs, SignalObs};
    use rtklib2_core::sat::System;
    use rtklib2_core::signal::Code;
    use rtklib2_formats::raw::RawDecoder;
    use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
    use rtklib2_formats::ubx::nav_time::{NavSol, NavTimeGps};
    use rtklib2_formats::ubx::rawx::Rawx;
    use rtklib2_formats::ubx::rxm_raw::RxmRaw;
    use rtklib2_formats::ubx::rxm_sfrb::RxmSfrb;
    use rtklib2_formats::ubx::sfrbx::Sfrbx;
    use rtklib2_formats::ubx::{FrameReader, Message};

    use super::*;

    // The made-up frames use the public `Frame::new`. Sources of the payloads: the
    // layout of UBX-RXM-RAWX is 3.17.6 and the one of UBX-RXM-SFRBX is 3.17.9.1 of
    // UBX-22008968 R01. The rules of the routing are the module documentation.

    /// Size of the RAWX header: rcvTow (8), week (2), leapS (1), numMeas (1), recStat
    /// (1), version (1), reserved (2) (3.17.6).
    const RAWX_HEADER_LEN: usize = 16;
    /// Byte offset of `week` in the RAWX payload (3.17.6).
    const RAWX_WEEK_AT: usize = 8;
    /// Size of the SFRBX header before the words (3.17.9.1).
    const SFRBX_HEADER_LEN: usize = 8;
    /// Byte offset of `numWords` in the SFRBX payload (3.17.9.1).
    const SFRBX_NUM_WORDS_AT: usize = 4;
    /// `gnssId` of GPS (UBX-22008968 R01, section 1.5.4).
    const GNSS_GPS: u8 = 0;
    /// GPS words of one subframe (10 words).
    const SUBFRAME_WORDS: usize = 10;
    /// A GPS week of the made-up RAWX messages.
    const TEST_WEEK: u16 = 1 << 10;
    /// A time of week of the made-up RAWX messages (s).
    const TEST_TOW: f64 = 1e3;
    /// Size of the RXM-RAW header: iTOW (4), week (2), numSV (1), reserved (1).
    const RXM_RAW_HEADER_LEN: usize = 8;
    /// Size of a short RXM-SFRB payload: one byte below the 42 bytes of chn, svid and 10
    /// words.
    const RXM_SFRB_SHORT_LEN: usize = 41;
    /// A class that is not RXM, for a frame that the session must ignore.
    const OTHER_CLASS: u8 = 0x01;
    /// The piece sizes: 1, 7, 10 * 10 and 1 << 12 bytes.
    const PIECE_SIZES: [usize; 4] = [1, 7, 10 * 10, 1 << 12];

    fn rawx_frame(week: u16, tow: f64) -> Frame {
        let mut payload = vec![0u8; RAWX_HEADER_LEN];
        payload[..RAWX_WEEK_AT].copy_from_slice(&tow.to_le_bytes());
        payload[RAWX_WEEK_AT..RAWX_WEEK_AT + 2].copy_from_slice(&week.to_le_bytes());
        Frame::new(Rawx::CLASS, Rawx::ID, payload).unwrap()
    }

    fn rawx_frame_bad_length() -> Frame {
        Frame::new(Rawx::CLASS, Rawx::ID, vec![0u8; 4]).unwrap()
    }

    fn sfrbx_frame(words: usize) -> Frame {
        let mut payload = vec![0u8; SFRBX_HEADER_LEN + 4 * words];
        payload[0] = GNSS_GPS;
        payload[1] = 1;
        payload[SFRBX_NUM_WORDS_AT] = u8::try_from(words).unwrap();
        Frame::new(Sfrbx::CLASS, Sfrbx::ID, payload).unwrap()
    }

    fn other_frame() -> Frame {
        Frame::new(OTHER_CLASS, 0, vec![0u8; 4]).unwrap()
    }

    fn t1() -> Time {
        Time::from_gps_week(i32::from(TEST_WEEK), TEST_TOW).unwrap()
    }

    fn epoch_event(time: Time) -> SessionEvent {
        SessionEvent::Epoch {
            time,
            result: Err(Error::NoObservations),
        }
    }

    fn testdata(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("testdata")
            .join("rinex")
            .join(name)
    }

    /// The frames of C3 and the bytes that start them.
    fn c3_frames() -> Vec<Frame> {
        vec![
            sfrbx_frame(SUBFRAME_WORDS - 1),
            sfrbx_frame(SUBFRAME_WORDS),
            rawx_frame(0, TEST_TOW),
            rawx_frame(TEST_WEEK, TEST_TOW),
            rawx_frame_bad_length(),
            sfrbx_frame(SUBFRAME_WORDS - 1),
            other_frame(),
            rawx_frame(TEST_WEEK, TEST_TOW + 1.0),
        ]
    }

    /// Three bytes that are no frame (no 0xb5), then the frames of C3.
    fn c3_bytes() -> Vec<u8> {
        let mut bytes = vec![1u8, 2, 3];
        for frame in c3_frames() {
            bytes.extend_from_slice(&frame.to_bytes());
        }
        bytes
    }

    fn c3_events() -> Vec<SessionEvent> {
        vec![epoch_event(t1()), epoch_event(t1() + 1.0)]
    }

    /// C1 and C2: the epochs follow the store, and the store holds the records given.
    /// Expected values: a second loop with a new `Spp` and `Navigation::new` of the records
    /// given before each epoch (rule of `Navigation::insert`, doc of `ephemeris.rs`: a chain
    /// of `insert` calls gives the list of `new`), on the public files `07590920.05o` and
    /// `07590920.05n`.
    #[test]
    fn c1_c2_epochs_and_store_follow_the_records() {
        let obs = read_obs_file(testdata("07590920.05o")).unwrap();
        let nav = read_nav_file(testdata("07590920.05n")).unwrap();
        let records: Vec<Ephemeris> = nav.ephemerides().to_vec();
        let klobuchar = nav.klobuchar().copied();
        assert!(klobuchar.is_some());

        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        let mut expected = Vec::new();
        let mut oracle_spp = Spp::new(SppOptions::default());
        let mut given_records: Vec<Ephemeris> = Vec::new();
        let mut given = vec![false; records.len()];
        let mut given_klobuchar = None;
        let mut first_ok = None;
        let mut given_after_ok = 0;
        let (mut errors, mut oks) = (0, 0);
        for (k, epoch) in obs.epochs.iter().enumerate() {
            if k >= 1 {
                if given_klobuchar.is_none() {
                    given_klobuchar = klobuchar;
                    session.apply_nav_event(NavEvent::Klobuchar(klobuchar.unwrap()), &mut events);
                    expected.push(SessionEvent::Klobuchar);
                }
                for (n, record) in records.iter().enumerate() {
                    if !given[n] && record.ttr <= epoch.time {
                        given[n] = true;
                        given_records.push(record.clone());
                        session.apply_nav_event(NavEvent::Ephemeris(record.clone()), &mut events);
                        expected.push(SessionEvent::Ephemeris {
                            satellite: record.satellite,
                        });
                        if first_ok.is_some_and(|first| k > first) {
                            given_after_ok += 1;
                        }
                    }
                }
            }
            session.solve_epoch(epoch.clone(), &mut events);
            let oracle_nav = Navigation::new(given_records.clone(), given_klobuchar);
            let result = oracle_spp.solve(epoch, &oracle_nav);
            if result.is_ok() {
                oks += 1;
                first_ok.get_or_insert(k);
            } else {
                errors += 1;
            }
            expected.push(SessionEvent::Epoch {
                time: epoch.time,
                result,
            });
        }
        assert!(errors >= 1, "premise: an epoch without a solution");
        assert!(oks >= 1, "premise: an epoch with a solution");
        assert!(given_after_ok >= 1, "premise: a record after the first Ok");
        assert_eq!(events, expected);

        // C2: the store after C1.
        let all = Navigation::new(given_records, None);
        assert_eq!(session.navigation().ephemerides(), all.ephemerides());
        assert_eq!(session.navigation().klobuchar().copied(), given_klobuchar);
    }

    /// C3: the routing and the counters. Sources: week 0 gives no epoch, the decoder
    /// rejects fewer than 10 words (both RTKLIB-EX source, read), subframe id 0 gives no
    /// event, an epoch with no measurement gives `Error::NoObservations` (doc of
    /// `Spp::solve`).
    #[test]
    fn c3_routing_and_counters() {
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        session.push_bytes(&c3_bytes(), &mut events);
        assert_eq!(events, c3_events());
        let stats = session.stats();
        assert_eq!(stats.bad_messages, 3);
        assert_eq!(stats.rawx_without_epoch, 1);
        assert_eq!(stats.dropped_subframes, 0);
        assert_eq!(stats.reader.frames, 8);
        assert_eq!(stats.reader.skipped_bytes, 3);
    }

    /// C4: the pieces do not change the result (doc of `FrameReader`).
    #[test]
    fn c4_pieces_give_the_same_result() {
        let bytes = c3_bytes();
        let mut whole = UbxSppSession::new(SppOptions::default());
        let mut whole_events = Vec::new();
        whole.push_bytes(&bytes, &mut whole_events);
        for size in PIECE_SIZES {
            let mut session = UbxSppSession::new(SppOptions::default());
            let mut events = Vec::new();
            for piece in bytes.chunks(size) {
                session.push_bytes(piece, &mut events);
            }
            assert_eq!(events, whole_events, "piece size {size}");
            assert_eq!(session.stats(), whole.stats(), "piece size {size}");
        }
    }

    /// C5: frames cut by the caller give the events of `push_bytes`.
    #[test]
    fn c5_frames_give_the_same_events() {
        let mut reader = FrameReader::new();
        reader.push(&c3_bytes());
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        while let Some(frame) = reader.next_frame() {
            session.push_frame(&frame, &mut events);
        }
        assert_eq!(events, c3_events());
        let mut bytes_session = UbxSppSession::new(SppOptions::default());
        bytes_session.push_bytes(&c3_bytes(), &mut Vec::new());
        let expected = SessionStats {
            reader: ReaderStats::default(),
            ..bytes_session.stats()
        };
        assert_eq!(session.stats(), expected);
    }

    fn run_waiting(extra: usize) -> UbxSppSession {
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        session.push_frame(&sfrbx_frame(SUBFRAME_WORDS - 1), &mut events);
        for _ in 0..EARLY_SUBFRAME_LIMIT - 1 + extra {
            session.push_frame(&sfrbx_frame(SUBFRAME_WORDS), &mut events);
        }
        assert!(events.is_empty());
        assert_eq!(session.stats().bad_messages, 0);
        session.push_frame(&rawx_frame(TEST_WEEK, TEST_TOW), &mut events);
        assert_eq!(events, vec![epoch_event(t1())]);
        session
    }

    /// C6: the waiting queue. The oldest message is the one with 9 words, which the decoder
    /// rejects: it counts as bad when it is kept, and as dropped when the queue is one
    /// message too long.
    #[test]
    fn c6_waiting_queue_has_a_limit() {
        let kept = run_waiting(0).stats();
        assert_eq!((kept.bad_messages, kept.dropped_subframes), (1, 0));
        let dropped = run_waiting(1).stats();
        assert_eq!((dropped.bad_messages, dropped.dropped_subframes), (0, 1));
    }

    /// C7: RAWX only. No SFRBX gives an empty store and an error for each epoch.
    /// Checks known difference LD6 of `rtklib2_stream::session`: an event for every epoch,
    /// also without a solution. This is the rule of rtklib2.
    #[test]
    fn c7_rawx_only() {
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        for n in 0..3 {
            session.push_frame(&rawx_frame(TEST_WEEK, TEST_TOW + f64::from(n)), &mut events);
        }
        assert_eq!(
            events,
            vec![
                epoch_event(t1()),
                epoch_event(t1() + 1.0),
                epoch_event(t1() + 2.0)
            ]
        );
        assert!(session.navigation().ephemerides().is_empty());
        assert!(session.navigation().klobuchar().is_none());
    }

    /// The session copies the two counters of RXM-RAW and RXM-SFRB from the decoder. By
    /// hand from RTKLIB-EX (source, read): a RXM-RAW payload of 8 zero bytes is week 0
    /// and numSV 0, so no epoch. An RXM-SFRB payload of 41 bytes is below the 42 bytes
    /// of `chn`, `svid` and 10 words and counts as a bad message (KD-U6-2 of
    /// `rtklib2_formats::ubx::rxm_sfrb`; RTKLIB-EX compares 42 with the payload length
    /// plus 8, and takes it). The short frame is pushed twice, so the counts differ (1,
    /// 2) and a swap of the two fields fails.
    #[test]
    fn rxm_counters_are_copied() {
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        let raw = Frame::new(RxmRaw::CLASS, RxmRaw::ID, vec![0u8; RXM_RAW_HEADER_LEN]).unwrap();
        let payload = vec![0u8; RXM_SFRB_SHORT_LEN];
        let sfrb = Frame::new(RxmSfrb::CLASS, RxmSfrb::ID, payload).unwrap();
        session.push_frame(&raw, &mut events);
        session.push_frame(&sfrb, &mut events);
        session.push_frame(&sfrb, &mut events);
        assert!(events.is_empty());
        let stats = session.stats();
        assert_eq!((stats.rxm_raw_without_epoch, stats.bad_messages), (1, 2));
    }

    /// RAWX measurement layout: UBX-22008968 R01, 3.17.6.
    const RAWX_MEASUREMENT_LEN: usize = 32;
    const RAWX_NUM_MEAS_AT: usize = 11;
    const RAWX_VERSION_AT: usize = RAWX_NUM_MEAS_AT + 2;
    const RAWX_GNSS_AT: usize = RAWX_HEADER_LEN + 20;
    const RAWX_TRACK_AT: usize = RAWX_HEADER_LEN + 30;
    /// Made-up finite range, in metres; no accuracy claim.
    const RANGE_M: f64 = 2.0e7;
    /// GPS selection window, including margin: `Navigation::select`.
    const GPS_WINDOW: f64 = 7201.0;
    /// Fixed candidate limit of `LiveNavigation`.
    const HISTORY_LIMIT: usize = 64;
    /// GPS `sigId` values, UBX-22008968 R01, 1.5.4, table 4.
    const GPS_L1C: u8 = 0;
    const GPS_L2L: u8 = 3;
    const GPS_L2S: u8 = 4;

    fn rawx_range_frame(tow: f64, sig_id: u8, valid_range: bool) -> Frame {
        let mut payload = rawx_frame(TEST_WEEK, tow).payload().to_vec();
        payload.resize(RAWX_HEADER_LEN + RAWX_MEASUREMENT_LEN, 0);
        payload[RAWX_NUM_MEAS_AT] = 1;
        payload[RAWX_VERSION_AT] = 1;
        payload[RAWX_HEADER_LEN..RAWX_HEADER_LEN + 8].copy_from_slice(&RANGE_M.to_le_bytes());
        payload[RAWX_GNSS_AT] = GNSS_GPS;
        payload[RAWX_GNSS_AT + 1] = 1;
        payload[RAWX_GNSS_AT + 2] = sig_id;
        payload[RAWX_TRACK_AT] = u8::from(valid_range);
        Frame::new(Rawx::CLASS, Rawx::ID, payload).unwrap()
    }

    fn rollback_session(options: SppOptions) -> UbxSppSession {
        let mut session = UbxSppSession::new(options);
        let mut record = read_nav_file(testdata("07590920.05n"))
            .unwrap()
            .ephemerides()[0]
            .clone();
        record.satellite = "G01".parse().unwrap();
        record.toe = t1() - 1.0;
        record.toc = record.toe;
        record.ttr = record.toe;
        record.iode = 0;
        let mut events = Vec::new();
        session.apply_nav_event(NavEvent::Ephemeris(record.clone()), &mut events);
        record.toe = t1();
        record.toc = t1();
        record.ttr = t1();
        record.iode = 1;
        session.apply_nav_event(NavEvent::Ephemeris(record), &mut events);
        assert_eq!(session.stopped(), None);
        session
    }

    fn full_session(record: &Ephemeris) -> UbxSppSession {
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        for id in 0..HISTORY_LIMIT {
            let mut future = record.clone();
            future.iode = id as i32;
            let (week, tow) = record.toe.to_gps_week();
            future.toe = Time::from_gps_week(week + 1, tow + id as f64).unwrap();
            let (week, tow) = record.ttr.to_gps_week();
            future.ttr = Time::from_gps_week(week - 1, tow).unwrap();
            session.apply_nav_event(NavEvent::Ephemeris(future), &mut events);
        }
        assert_eq!(session.stopped(), None);
        session
    }

    /// Public receiver frames supply the upload; copies with made-up future toes fill capacity.
    fn capacity_prefix() -> (Vec<Frame>, Ephemeris) {
        let bytes = std::fs::read(testdata("../raw/ubx_20080526.ubx")).unwrap();
        let mut reader = FrameReader::new();
        reader.push(&bytes);
        let mut decoder = UbxDecoder::new();
        let mut frames = Vec::new();
        let mut latest = None;
        while let Some(frame) = reader.next_frame() {
            let mut raw = Vec::new();
            decoder.push_frame(&frame, &mut raw);
            frames.push(frame);
            for event in raw {
                match event {
                    RawEvent::Epoch(epoch) => latest = Some(epoch.time),
                    RawEvent::Navigation(NavEvent::Ephemeris(record))
                        if record.satellite.system() == System::Gps
                            && latest.is_none_or(|time| record.toe - time >= -GPS_WINDOW) =>
                    {
                        return (frames, record);
                    }
                    _ => {}
                }
            }
        }
        panic!("public fixture has a nonexpired GPS upload");
    }

    fn terminal_paths(
        prepare: impl Fn() -> UbxSppSession,
        frames: &[Frame],
        before_stop: usize,
        error: LiveNavigationError,
    ) -> Vec<SessionEvent> {
        let mut framed = prepare();
        let mut expected = vec![SessionEvent::Klobuchar];
        for frame in frames {
            framed.push_frame(frame, &mut expected);
        }
        assert_eq!(expected.first(), Some(&SessionEvent::Klobuchar));
        assert_eq!(expected.last(), Some(&SessionEvent::Stopped { error }));
        assert_eq!(
            expected
                .iter()
                .filter(|event| matches!(event, SessionEvent::Stopped { .. }))
                .count(),
            1
        );
        assert_eq!(framed.stopped(), Some(error));
        // Independent unchanged decoder sees the complete failing frame, no later one.
        let mut decoder = UbxDecoder::new();
        for frame in &frames[..before_stop] {
            decoder.push_frame(frame, &mut Vec::new());
        }
        let decoded = decoder.stats();
        let mut stats = SessionStats {
            reader: ReaderStats::default(),
            bad_messages: decoded.bad_messages,
            rawx_without_epoch: decoded.rawx_without_epoch,
            dropped_subframes: decoded.dropped_subframes,
            rxm_raw_without_epoch: decoded.rxm_raw_without_epoch,
        };
        assert_eq!(framed.stats(), stats);
        stats.reader.frames = before_stop as u64;
        let bytes: Vec<_> = frames.iter().flat_map(Frame::to_bytes).collect();
        for piece in PIECE_SIZES.into_iter().chain([bytes.len()]) {
            let mut session = prepare();
            let mut events = vec![SessionEvent::Klobuchar];
            for bytes in bytes.chunks(piece) {
                session.push_bytes(bytes, &mut events);
            }
            assert_eq!(events, expected);
            assert_eq!(session.stats(), stats);
            assert_eq!(session.navigation(), framed.navigation());
            let nav = session.navigation().clone();
            session.push_bytes(&rawx_frame_bad_length().to_bytes(), &mut events);
            session.push_frame(&rawx_frame(TEST_WEEK, TEST_TOW), &mut events);
            assert_eq!(events, expected);
            assert_eq!(session.stats(), stats);
            assert_eq!(session.navigation(), &nav);
        }
        let mut fresh = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        fresh.push_frame(&rawx_frame(TEST_WEEK, TEST_TOW), &mut events);
        assert_eq!(fresh.stopped(), None);
        assert_eq!(events, vec![epoch_event(t1())]);
        expected
    }

    #[test]
    fn terminal_rollback_has_identical_byte_frame_and_chunk_boundaries() {
        let frames = [
            rawx_range_frame(TEST_TOW + GPS_WINDOW + 1.0, GPS_L1C, true),
            rawx_range_frame(TEST_TOW + 0.5, GPS_L1C, true),
            rawx_frame_bad_length(),
        ];
        let events = terminal_paths(
            || rollback_session(SppOptions::default()),
            &frames,
            2,
            LiveNavigationError::MissingHistory {
                satellite: "G01".parse().unwrap(),
            },
        );
        // The first one-satellite epoch has no valid state: both records are beyond
        // the GPS window. SPP keeps the enabled record but uses zero rows
        // (`spp/position.rs`), so this ordinary error must precede the terminal one.
        assert_eq!(
            events,
            vec![
                SessionEvent::Klobuchar,
                SessionEvent::Epoch {
                    time: t1() + GPS_WINDOW + 1.0,
                    result: Err(Error::TooFewSatellites { used: 0 }),
                },
                SessionEvent::Stopped {
                    error: LiveNavigationError::MissingHistory {
                        satellite: "G01".parse().unwrap(),
                    },
                },
            ]
        );
    }

    // Checks known difference LD3 of `rtklib2_stream::session`: a full store stops this
    // session, whatever the cut of the input. This is the rule of rtklib2.
    #[test]
    fn terminal_capacity_has_identical_byte_frame_and_chunk_boundaries() {
        let (mut frames, record) = capacity_prefix();
        let before_stop = frames.len();
        frames.push(rawx_frame_bad_length());
        terminal_paths(
            || full_session(&record),
            &frames,
            before_stop,
            LiveNavigationError::HistoryFull {
                satellite: record.satellite,
            },
        );
    }

    // Checks known difference LD3 of `rtklib2_stream::session`: a full store stops this
    // session. This is the rule of rtklib2.
    #[test]
    fn nav_time_without_observations_keeps_uploads_until_capacity() {
        // Full payload lengths of the `rtklib2_formats::ubx::nav_time` protocol tests.
        const NAV_SOL_LEN: usize = 52;
        const NAV_TIMEGPS_LEN: usize = 16;
        // Time masks and milliseconds per second of the UBX frame.
        const NAV_SOL_TIME: u8 = 0x0C;
        const NAV_TIMEGPS_TIME: u8 = 0x03;
        const MS_PER_SECOND: f64 = 1e3;
        let (mut prefix, record) = capacity_prefix();
        prefix.retain(|frame| {
            frame.decode::<RxmSfrb>().is_some_and(|message| {
                message.is_ok_and(|message| message.satellite() == Some(record.satellite))
            })
        });
        assert!(prefix.len() > 2 && prefix.len() < EARLY_SUBFRAME_LIMIT);
        let (week, tow) = record.toe.to_gps_week();
        // Made-up time two weeks later: even all prefilled records are old by then.
        // No observation is supplied, so none may expire from this time alone.
        let time = Time::from_gps_week(week + 2, tow).unwrap();
        let retained = full_session(&record).navigation().ephemerides().to_vec();
        assert_eq!(retained.len(), HISTORY_LIMIT);
        assert!(retained.iter().all(|held| time - held.toe > GPS_WINDOW));
        for (class, id, len, flags) in [
            (NavSol::CLASS, NavSol::ID, NAV_SOL_LEN, NAV_SOL_TIME),
            (
                NavTimeGps::CLASS,
                NavTimeGps::ID,
                NAV_TIMEGPS_LEN,
                NAV_TIMEGPS_TIME,
            ),
        ] {
            // UBX offsets: iTOW U4, fTOW I4, week U2, unused byte, flags at 11. Only
            // time fields are set.
            let mut payload = Vec::from(((tow * MS_PER_SECOND) as u32).to_le_bytes());
            payload.extend(0_i32.to_le_bytes());
            payload.extend(u16::try_from(week + 2).unwrap().to_le_bytes());
            payload.extend([0, flags]);
            payload.resize(len, 0);
            let seed = Frame::new(class, id, payload).unwrap();
            for at in [1, prefix.len() - 1] {
                let mut frames = prefix.clone();
                frames.insert(at, seed.clone());
                let bytes: Vec<_> = frames.iter().flat_map(Frame::to_bytes).collect();
                let pieces = PIECE_SIZES.into_iter().chain([bytes.len()]).map(Some);
                for piece in core::iter::once(None).chain(pieces) {
                    let mut session = UbxSppSession::new(SppOptions::default());
                    let mut events = Vec::new();
                    if let Some(piece) = piece {
                        for bytes in bytes.chunks(piece) {
                            session.push_bytes(bytes, &mut events);
                        }
                    } else {
                        for frame in &frames {
                            session.push_frame(frame, &mut events);
                        }
                    }
                    assert_eq!(session.stopped(), None);
                    assert_eq!(
                        session.navigation().ephemerides(),
                        std::slice::from_ref(&record)
                    );
                    assert!(epoch_results(&events).is_empty());
                    assert_eq!(
                        events
                            .iter()
                            .filter(|event| matches!(
                                event, SessionEvent::Ephemeris { satellite }
                                    if *satellite == record.satellite
                            ))
                            .count(),
                        1
                    );
                    let mut stats = SessionStats::default();
                    if piece.is_some() {
                        stats.reader.frames = frames.len() as u64;
                    }
                    assert_eq!(session.stats(), stats);
                }
                let before_stop = frames.len();
                frames.push(rawx_frame_bad_length());
                let events = terminal_paths(
                    || full_session(&record),
                    &frames,
                    before_stop,
                    LiveNavigationError::HistoryFull {
                        satellite: record.satellite,
                    },
                );
                assert!(epoch_results(&events).is_empty());
                assert!(
                    !events
                        .iter()
                        .any(|event| matches!(event, SessionEvent::Ephemeris { .. }))
                );
                let mut session = full_session(&record);
                for frame in &frames {
                    session.push_frame(frame, &mut Vec::new());
                }
                assert_eq!(session.navigation().ephemerides(), retained);
                assert!(session.navigation().glonass_ephemerides().is_empty());
                assert!(session.navigation().sbas_ephemerides().is_empty());
            }
        }
    }

    // Checks known difference LD3 of `rtklib2_stream::session`: a full store stops this
    // session. This is the rule of rtklib2.
    #[test]
    fn terminal_frame_finishes_decoder_counters_and_skips_later_events() {
        let (prefix, record) = capacity_prefix();
        let target = record.satellite;
        let mut frames: Vec<_> = prefix
            .into_iter()
            .filter(|frame| {
                frame.decode::<RxmSfrb>().is_some_and(|message| {
                    message.is_ok_and(|message| message.satellite() == Some(target))
                }) || frame.decode::<Sfrbx>().is_some_and(|message| {
                    message.is_ok_and(|message| {
                        message.gnss_id == GNSS_GPS && message.sv_id == target.prn()
                    })
                })
            })
            .collect();
        assert!(
            frames.len() + 1 < EARLY_SUBFRAME_LIMIT,
            "waiting fixture stays below its queue bound"
        );
        // Malformed GPS words wait too. Their decoder error follows the fatal upload.
        frames.push(sfrbx_frame(0));
        let (week, tow) = record.toc.to_gps_week();
        frames.push(rawx_frame(u16::try_from(week).unwrap(), tow));
        let before_stop = frames.len();
        frames.push(rawx_frame_bad_length());
        terminal_paths(
            || full_session(&record),
            &frames,
            before_stop,
            LiveNavigationError::HistoryFull { satellite: target },
        );
        let mut session = full_session(&record);
        let mut events = Vec::new();
        for frame in &frames {
            session.push_frame(frame, &mut events);
        }
        assert_eq!(
            session.stats().bad_messages,
            1,
            "failing frame decoded its full queue; tail frame ignored"
        );
        assert!(
            epoch_results(&events).is_empty(),
            "the first epoch follows the fatal upload in its frame"
        );
    }

    #[test]
    fn rollback_guard_uses_enabled_primary_state_requests() {
        // UBX GPS signals (1.5.4): 0 L1C; 3 L2L is primary; 4 L2S is extra.
        for (systems, signal, range, stops) in [
            (vec![System::Galileo], GPS_L1C, true, false),
            (vec![System::Gps], GPS_L1C, false, false),
            (vec![System::Gps], GPS_L2S, true, false),
            (vec![System::Gps], GPS_L2L, true, true),
        ] {
            let mut options = SppOptions::default();
            options.systems = systems;
            let mut session = rollback_session(options);
            let mut events = Vec::new();
            session.push_frame(
                &rawx_range_frame(TEST_TOW + GPS_WINDOW + 1.0, GPS_L1C, true),
                &mut events,
            );
            assert_eq!(session.stopped(), None);
            events.clear();
            session.push_frame(
                &rawx_range_frame(TEST_TOW + 0.5, signal, range),
                &mut events,
            );
            assert_eq!(session.stopped().is_some(), stops);
            if stops {
                assert!(matches!(
                    events.as_slice(),
                    [SessionEvent::Stopped {
                        error: LiveNavigationError::MissingHistory { .. }
                    }]
                ));
            } else {
                assert!(matches!(
                    events.as_slice(),
                    [SessionEvent::Epoch { result: Err(_), .. }]
                ));
            }
        }
    }

    /// A made-up satellite observation with one signal (the values are not used).
    fn made_up_obs(id: &str) -> SatObs {
        SatObs {
            satellite: id.parse().unwrap(),
            signals: vec![SignalObs {
                source_slot: None,
                code: Code::L1C,
                pseudorange: Some(2.0e7),
                phase: None,
                doppler: None,
                snr: None,
                lli: 0,
                ..SignalObs::new(Code::L1C)
            }],
        }
    }

    /// The sort gives the order of the C satellite numbers. The expected list is written by
    /// hand from the satellite numbering of RTKLIB-EX: GPS, GLONASS, Galileo, QZSS, BeiDou,
    /// NavIC, then SBAS (this build has no LEO). The test does not sort to make it.
    #[test]
    fn sort_follows_the_c_satellite_numbers() {
        let mut epoch = ObsEpoch {
            time: t1(),
            satellites: ["S20", "C11", "J01", "E03", "R01", "G05", "I02", "G02"]
                .into_iter()
                .map(made_up_obs)
                .collect(),
            code_selection: None,
        };
        sort_satellites(&mut epoch);
        let expected: Vec<Satellite> = ["G02", "G05", "R01", "E03", "J01", "C11", "I02", "S20"]
            .into_iter()
            .map(|id| id.parse().unwrap())
            .collect();
        let sorted: Vec<Satellite> = epoch.satellites.iter().map(|obs| obs.satellite).collect();
        assert_eq!(sorted, expected);
    }

    /// The systems of the run `-sys G,R,E,J,C`.
    const RUN_5_SYSTEMS: [System; 5] = [
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::Qzss,
        System::BeiDou,
    ];
    /// Public STR1 fixture: one hour sampled every 30 s, hence 120 epochs.
    const HOUR_EPOCHS: usize = 120;

    fn epoch_results(events: &[SessionEvent]) -> Vec<Result<Solution, Error>> {
        events
            .iter()
            .filter_map(|event| match event {
                SessionEvent::Epoch { result, .. } => Some(result.clone()),
                _ => None,
            })
            .collect()
    }

    /// Fixed fixture boundary: RTKLIB-EX skips a Galileo record with toe at or after time.
    /// Later toe cannot serve this hour. Keep every sorted first and all other systems.
    /// With `None`, load the full day.
    fn daily_navigation(
        nav: &Navigation,
        options: SppOptions,
        through: Option<Time>,
    ) -> (UbxSppSession, Vec<SessionEvent>) {
        let mut session = UbxSppSession::new(options);
        let mut events = Vec::new();
        if let Some(klobuchar) = nav.klobuchar().copied() {
            session.apply_nav_event(NavEvent::Klobuchar(klobuchar), &mut events);
        }
        let mut firsts = std::collections::BTreeSet::new();
        for record in nav.ephemerides() {
            let first = firsts.insert(record.satellite);
            if through.is_none_or(|last| {
                first || record.satellite.system() != System::Galileo || record.toe <= last
            }) {
                session.apply_nav_event(NavEvent::Ephemeris(record.clone()), &mut events);
            }
        }
        for record in nav.glonass_ephemerides() {
            session.apply_nav_event(NavEvent::GlonassEphemeris(record.clone()), &mut events);
        }
        (session, events)
    }

    /// New options act from the next epoch and keep the navigation data. Expected values:
    /// an own `Spp` with the new options on the same epochs and the store of the session,
    /// on the public files of the station STR1.
    #[test]
    fn set_options_keeps_the_store_and_starts_a_new_engine() {
        let obs = read_obs_file(testdata("STR100AUS_R_20263000000_01H_30S_MO.rnx")).unwrap();
        let nav = read_nav_file(testdata("STR100AUS_R_20263000000_01D_MN.rnx")).unwrap();
        let mut old = SppOptions::default();
        old.systems = RUN_5_SYSTEMS.to_vec();
        let mut new = old.clone();
        new.snr_error = 0.01;

        let last_time = obs.epochs.last().unwrap().time;
        let (mut session, mut events) = daily_navigation(&nav, old.clone(), Some(last_time));
        assert_eq!(session.stopped(), None);
        events.clear();
        let (first, second) = obs.epochs.split_at(HOUR_EPOCHS / 2);
        for epoch in first {
            session.solve_epoch(epoch.clone(), &mut events);
        }
        assert!(epoch_results(&events).iter().any(Result::is_ok), "premise");

        let store = session.navigation().clone();
        let stats = session.stats();
        events.clear();
        session.set_options(new.clone());
        assert!(events.is_empty());
        assert_eq!(session.navigation(), &store);
        assert_eq!(session.stats(), stats);

        let mut own = Spp::new(new);
        let mut unchanged = Spp::new(old);
        let (mut expected, mut without_change) = (Vec::new(), Vec::new());
        for epoch in second {
            session.solve_epoch(epoch.clone(), &mut events);
            let mut sorted = epoch.clone();
            sort_satellites(&mut sorted);
            expected.push(own.solve(&sorted, session.navigation()));
            without_change.push(unchanged.solve(&sorted, session.navigation()));
        }
        assert!(expected.iter().any(Result::is_ok), "premise");
        assert_ne!(expected, without_change, "premise: the options matter");
        assert_eq!(epoch_results(&events), expected);
    }

    /// The values of QZSS go into the store, apart from those of GPS; a stopped session
    /// takes none.
    #[test]
    fn values_of_qzss_go_into_the_store() {
        let values = rtklib2_core::atmos::Klobuchar::DEFAULT;
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        session.apply_nav_event(NavEvent::QzssKlobuchar(values), &mut events);
        assert_eq!(events, [SessionEvent::QzssKlobuchar]);
        assert_eq!(session.navigation().qzss_klobuchar(), Some(&values));
        assert_eq!(session.navigation().klobuchar(), None);

        let mut bad = values;
        bad.alpha[0] = f64::NAN;
        session.apply_nav_event(NavEvent::QzssKlobuchar(bad), &mut events);
        let error = LiveNavigationError::InvalidKlobuchar;
        assert_eq!(session.stopped(), Some(error));
        events.clear();
        let mut other = values;
        other.alpha[0] = 0.0;
        session.apply_nav_event(NavEvent::QzssKlobuchar(other), &mut events);
        assert!(events.is_empty());
        assert_eq!(session.navigation().qzss_klobuchar(), Some(&values));
    }

    /// A stopped session stays stopped with new options.
    #[test]
    fn set_options_does_not_resume_a_stopped_session() {
        let nav = read_nav_file(testdata("STR100AUS_R_20263000000_01D_MN.rnx")).unwrap();
        let mut options = SppOptions::default();
        options.systems = RUN_5_SYSTEMS.to_vec();
        let (mut session, mut events) = daily_navigation(&nav, options.clone(), None);
        let error = session.stopped().expect("premise: full storage");
        let store = session.navigation().clone();
        let before = events.clone();
        options.snr_error = 0.01;
        session.set_options(options);
        session.push_frame(&rawx_frame(TEST_WEEK, TEST_TOW), &mut events);
        assert_eq!(events, before);
        assert_eq!(session.stopped(), Some(error));
        assert_eq!(session.navigation(), &store);
    }

    // Checks known difference LD3 of `rtklib2_stream::session`: full storage stops this
    // session; C keeps a current and a previous record. This is the rule of rtklib2.
    #[test]
    fn full_daily_preload_stops_and_never_resumes_automatically() {
        let obs = read_obs_file(testdata("STR100AUS_R_20263000000_01H_30S_MO.rnx")).unwrap();
        assert_eq!(obs.epochs.len(), HOUR_EPOCHS);
        let nav = read_nav_file(testdata("STR100AUS_R_20263000000_01D_MN.rnx")).unwrap();
        let mut options = SppOptions::default();
        options.systems = RUN_5_SYSTEMS.to_vec();
        let (mut session, mut events) = daily_navigation(&nav, options, None);
        let error = session
            .stopped()
            .expect("full daily preload exceeds candidate capacity");
        assert!(matches!(error, LiveNavigationError::HistoryFull { .. }));
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, SessionEvent::Stopped { .. }))
                .count(),
            1
        );
        assert!(epoch_results(&events).is_empty());
        let before = events.clone();
        let retained = session.navigation().clone();
        let stats = session.stats();
        for epoch in obs.epochs {
            session.solve_epoch(epoch, &mut events);
        }
        let frame = rawx_frame(TEST_WEEK, TEST_TOW);
        session.push_frame(&frame, &mut events);
        session.push_bytes(&frame.to_bytes(), &mut events);
        session.apply_nav_event(
            NavEvent::Klobuchar(rtklib2_core::atmos::Klobuchar::DEFAULT),
            &mut events,
        );
        assert_eq!(events, before);
        assert_eq!(session.navigation(), &retained);
        assert_eq!(session.stats(), stats);
        assert_eq!(session.stopped(), Some(error));
    }

    /// A2: the session solves an epoch with reversed satellites as it solves the sorted
    /// epoch (RTKLIB-EX sorts before it solves). Data: the public files of the
    /// station STR1. Premise A2P: the engine alone gives another result for the reversed
    /// epochs in at least one epoch, so the data can see a missing sort.
    #[test]
    fn reversed_epoch_gives_the_result_of_the_sorted_epoch() {
        let obs = read_obs_file(testdata("STR100AUS_R_20263000000_01H_30S_MO.rnx")).unwrap();
        let nav = read_nav_file(testdata("STR100AUS_R_20263000000_01D_MN.rnx")).unwrap();
        let mut options = SppOptions::default();
        options.systems = RUN_5_SYSTEMS.to_vec();

        let last_time = obs.epochs.last().unwrap().time;
        let (mut session, mut events) = daily_navigation(&nav, options.clone(), Some(last_time));
        assert_eq!(
            session.stopped(),
            None,
            "navigation fixture fits live history"
        );
        let initial_navigation = session.navigation.clone();
        let reversed: Vec<ObsEpoch> = obs
            .epochs
            .iter()
            .map(|epoch| {
                let mut epoch = epoch.clone();
                epoch.satellites.reverse();
                epoch
            })
            .collect();
        events.clear();
        for epoch in &reversed {
            session.solve_epoch(epoch.clone(), &mut events);
        }
        let from_session = epoch_results(&events);

        let mut sorted_spp = Spp::new(options.clone());
        let sorted: Vec<_> = obs
            .epochs
            .iter()
            .map(|epoch| sorted_spp.solve(epoch, &nav))
            .collect();
        let mut reversed_spp = Spp::new(options.clone());
        let unsorted: Vec<_> = reversed
            .iter()
            .map(|epoch| reversed_spp.solve(epoch, &nav))
            .collect();

        assert_eq!(from_session.len(), obs.epochs.len());
        assert_eq!(from_session.len(), HOUR_EPOCHS);
        assert_eq!(session.stopped(), None);
        assert!(sorted.iter().any(Result::is_ok), "premise: a result Ok");
        assert!(
            sorted != unsorted,
            "premise A2P: the order changes a result"
        );
        assert_eq!(from_session, sorted);

        // Controlled source slots on real public fields/navigation. Move every primary
        // range to an extra slot: source mode must fail while explicit best mode solves.
        let mut source = obs
            .epochs
            .iter()
            .find_map(|epoch| {
                let mut best = epoch.clone();
                best.code_selection = None;
                Spp::new(options.clone())
                    .solve(&best, &nav)
                    .is_ok()
                    .then_some(best)
            })
            .expect("public fields give a standalone best-code solution");
        let best_result = Spp::new(options.clone()).solve(&source, &nav);
        for satellite in &mut source.satellites {
            let system = satellite.satellite.system();
            for signal in &mut satellite.signals {
                signal.source_slot = match signal.code.frequency_index(system) {
                    Some(0) => Some(4),
                    Some(slot) if slot < rtklib2_core::obs::CodeSelection::FREQUENCY_INDEXES => {
                        Some(slot)
                    }
                    _ => None,
                };
            }
        }
        source.code_selection = Some(rtklib2_core::obs::CodeSelection::decoder_slots());
        let source_result = Spp::new(options.clone()).solve(&source, &nav);
        assert!(source_result.is_err());
        assert!(best_result.is_ok());
        let mut source_session = UbxSppSession::new(options);
        source_session.navigation = initial_navigation;
        events.clear();
        source_session.solve_epoch(source, &mut events);
        assert_eq!(epoch_results(&events), [source_result]);
    }

    // Public byte replay, no receiver I/O. Same synthetic C input as formats tests.
    #[test]
    fn decoder_slots_reach_session_epoch_events() {
        let bytes = include_bytes!("../../../testdata/raw/rawx_decoder_slots.ubx");
        let mut decoder = UbxDecoder::new();
        let mut raw = Vec::new();
        decoder.push_bytes(bytes, &mut raw);
        let epochs: Vec<_> = raw
            .into_iter()
            .filter_map(|event| match event {
                RawEvent::Epoch(epoch) => Some(epoch),
                _ => None,
            })
            .collect();
        assert_eq!(epochs.len(), 2);
        assert!(epochs[0].satellites.iter().all(|sat| {
            sat.transmission_pseudorange(epochs[0].code_selection.as_ref())
                .is_none()
        }));
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        session.push_bytes(bytes, &mut events);
        let mut engine = Spp::new(SppOptions::default());
        let expected: Vec<_> = epochs
            .iter()
            .map(|epoch| engine.solve(epoch, session.navigation()))
            .collect();
        assert_eq!(epoch_results(&events), expected);
        assert_eq!(events.len(), 2);
        assert!(epoch_results(&events).iter().all(Result::is_err));
    }

    // Two sessions that go on from one state with the same frames give the same
    // events, and what one of them takes does not reach the other.
    #[test]
    fn a_clone_goes_on_as_the_session_and_apart_from_it() {
        let bytes = std::fs::read(testdata("../raw/ubx_20080526.ubx")).unwrap();
        let mut reader = FrameReader::new();
        reader.push(&bytes);
        let frames: Vec<Frame> = std::iter::from_fn(|| reader.next_frame()).collect();
        let (first, rest) = frames.split_at(frames.len() / 2);
        let mut session = UbxSppSession::new(SppOptions::default());
        let mut events = Vec::new();
        for frame in first {
            session.push_frame(frame, &mut events);
        }
        let mut copy = session.clone();
        let stats = session.stats();
        let (mut of_session, mut of_copy) = (Vec::new(), Vec::new());
        for frame in rest {
            copy.push_frame(frame, &mut of_copy);
        }
        assert_eq!(session.stats(), stats, "the copy reached the session");
        for frame in rest {
            session.push_frame(frame, &mut of_session);
        }
        assert!(of_session.len() > 100, "{}", of_session.len());
        assert_eq!(of_session, of_copy);
        assert_eq!(session.stats(), copy.stats());
    }
}
