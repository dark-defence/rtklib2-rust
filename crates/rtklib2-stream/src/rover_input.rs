// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! What the live sessions share: the input of a u-blox receiver and the navigation store.

use rtklib2_core::ephemeris::{LiveNavigation, LiveNavigationError, Navigation};
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::SbasNav;
use rtklib2_formats::raw::RawEvent;
use rtklib2_formats::ubx::decoder::UbxDecoder;
use rtklib2_formats::ubx::{FRAME_OVERHEAD, Frame, FrameReader, MAX_PAYLOAD};

use crate::session::SessionStats;

/// One maximum frame per feed piece; no unbounded caller chunk stays in the reader.
pub(crate) const FEED_LIMIT: usize = MAX_PAYLOAD + FRAME_OVERHEAD;

/// The frame reader and the decoder of a u-blox byte stream.
#[derive(Clone, Debug)]
pub(crate) struct UbxInput {
    reader: FrameReader,
    decoder: UbxDecoder,
}

impl UbxInput {
    pub(crate) fn new() -> UbxInput {
        UbxInput {
            reader: FrameReader::new(),
            decoder: UbxDecoder::new(),
        }
    }

    /// Takes a piece of at most [`FEED_LIMIT`] bytes; take all frames before the next.
    pub(crate) fn push(&mut self, piece: &[u8]) {
        self.reader.push(piece);
    }

    pub(crate) fn next_frame(&mut self) -> Option<Frame> {
        self.reader.next_frame()
    }

    /// The events of one frame.
    pub(crate) fn decode(&mut self, frame: &Frame) -> Vec<RawEvent> {
        let mut raw = Vec::new();
        self.decoder.push_frame(frame, &mut raw);
        raw
    }

    pub(crate) fn stats(&self) -> SessionStats {
        let stats = self.decoder.stats();
        SessionStats {
            reader: self.reader.stats(),
            bad_messages: stats.bad_messages,
            rawx_without_epoch: stats.rawx_without_epoch,
            dropped_subframes: stats.dropped_subframes,
            rxm_raw_without_epoch: stats.rxm_raw_without_epoch,
        }
    }
}

/// What one navigation event changed in the store.
pub(crate) enum Stored {
    Ephemeris(Satellite),
    Klobuchar,
    QzssKlobuchar,
}

/// The navigation data of a live session.
#[derive(Clone, Debug)]
pub(crate) struct NavStore {
    live: LiveNavigation,
    sbas: SbasNav,
}

impl NavStore {
    pub(crate) fn new() -> NavStore {
        NavStore {
            live: LiveNavigation::new(),
            sbas: SbasNav::new(),
        }
    }

    /// Whether an empty store takes `event`. An error of the store is final, so a record
    /// that the store refuses for what it is must not reach the store of a session.
    pub(crate) fn takes(event: &NavEvent) -> bool {
        NavStore::new().store_nav_event(event.clone()).is_ok()
    }

    /// Puts the result of a navigation decoder into the store (the one `match` on
    /// [`NavEvent`] of the library outside the decoders). `None`: nothing to report.
    pub(crate) fn store_nav_event(
        &mut self,
        event: NavEvent,
    ) -> Result<Option<Stored>, LiveNavigationError> {
        let stored = match event {
            NavEvent::Ephemeris(ephemeris) => {
                let satellite = ephemeris.satellite;
                self.live.insert(ephemeris)?;
                Stored::Ephemeris(satellite)
            }
            NavEvent::Klobuchar(klobuchar) => {
                self.live.set_klobuchar(klobuchar)?;
                Stored::Klobuchar
            }
            NavEvent::QzssKlobuchar(klobuchar) => {
                self.live.set_qzss_klobuchar(klobuchar)?;
                Stored::QzssKlobuchar
            }
            NavEvent::GlonassEphemeris(ephemeris) => {
                let satellite = ephemeris.satellite;
                self.live.insert_glonass(ephemeris)?;
                Stored::Ephemeris(satellite)
            }
            NavEvent::SbasMessage(message) => {
                let Some(satellite) = self.sbas.push(&message).map(|record| record.satellite)
                else {
                    return Ok(None);
                };
                self.live.replace_sbas(self.sbas.records().cloned())?;
                Stored::Ephemeris(satellite)
            }
            // `NavEvent` is `#[non_exhaustive]` and lives in another crate, so the match
            // needs this arm. A variant that is added later is ignored until an arm for
            // it is added here.
            _ => return Ok(None),
        };
        Ok(Some(stored))
    }

    /// The check before a solve: see [`LiveNavigation::set_epoch`].
    pub(crate) fn set_epoch(
        &mut self,
        time: Time,
        satellites: impl IntoIterator<Item = Satellite>,
    ) -> Result<(), LiveNavigationError> {
        self.live.set_epoch(time, satellites)
    }

    pub(crate) fn navigation(&self) -> &Navigation {
        self.live.navigation()
    }

    pub(crate) fn stopped(&self) -> Option<LiveNavigationError> {
        self.live.stopped()
    }
}
