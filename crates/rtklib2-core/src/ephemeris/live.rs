use super::*;
use core::fmt;

/// Engineering limit, per satellite, for records that may still be selected.
const CANDIDATE_LIMIT: usize = 64;
/// Current and previous SBAS records per satellite, as in the live decoder.
const SBAS_LIMIT: usize = 2;

/// Terminal failure of a [`LiveNavigation`] run. Start a new store to resume.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveNavigationError {
    /// An observed satellite may need a record that was discarded.
    MissingHistory {
        /// Satellite whose full history is no longer available for this epoch.
        satellite: Satellite,
    },
    /// A satellite has no room for another record without losing a candidate.
    HistoryFull {
        /// Satellite whose record limit was reached.
        satellite: Satellite,
    },
    /// Epoch time has a fraction outside `0..=1`, or a fraction that is not finite.
    InvalidTime,
    /// Wrong system, fractional Kepler or GLONASS `toe`, invalid other time fraction,
    /// nonfinite record field, or [`GroupDelay::Glonass`] in a Kepler record.
    InvalidRecord {
        /// Satellite of the rejected record.
        satellite: Satellite,
    },
    /// A Klobuchar coefficient is not finite.
    InvalidKlobuchar,
}

impl fmt::Display for LiveNavigationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHistory { satellite } => write!(f, "missing live history for {satellite}"),
            Self::HistoryFull { satellite } => write!(f, "live history full for {satellite}"),
            Self::InvalidTime => f.write_str("invalid live epoch time"),
            Self::InvalidRecord { satellite } => write!(f, "invalid live record for {satellite}"),
            Self::InvalidKlobuchar => f.write_str("invalid live Klobuchar values"),
        }
    }
}

impl core::error::Error for LiveNavigationError {}

/// Bounded, indexed navigation store for an ordered live run, with `no_std` and `alloc`.
/// Rust retention policy wraps the C record selection rules of [`Navigation`].
///
/// Call [`Self::set_epoch`] before each solve, with every satellite that may request a
/// state. It checks lost history before changing the store. Retention uses the newest
/// observed epoch, never message or wall time. Kepler and GLONASS `toe` must have
/// fraction 0, as in the live broadcast decoders. Other record times and epoch times
/// may have finite fractions. Arbitrary [`Navigation`] inputs keep their fractions.
///
/// Selection, stable sort and duplicate keys stay those of [`Navigation`]. Discard only
/// when `toe - newest_epoch < -limit`, with the exact subtraction and system window of
/// [`Navigation::select`] or [`Navigation::select_glonass`]. Equality stays. Future
/// records stay. Keep the first sorted record per satellite, also when expired: it
/// supplies group delay and GLONASS channel. A late earlier record can replace it.
/// All members of a duplicate class have the same whole `toe`; a removed class cannot
/// affect a safe epoch. A late member can become first only if it sorts before the
/// retained first, in which case it also wins over every previously removed member.
///
/// Keep the earliest and latest actually discarded `toe` for each satellite. An epoch
/// is safe when all losses are strictly too old, or all strictly too far in the future.
/// For Galileo, a lost `toe >= epoch` is also excluded by its strict selection rule.
/// Within the remaining interval the full answer is unknown, including possible gaps
/// between losses, so stop with [`LiveNavigationError::MissingHistory`]. Satellites
/// absent from the requested state list do not stop the epoch. With no loss, any valid
/// epoch is safe. A full history also stops, including uploads before the first epoch.
/// Every error is latched. Later writes fail with that same error until a new store.
/// The read-only view remains available; it must not be used to solve after an error.
///
/// # Memory
///
/// Fixed limit: 64 potentially selectable records plus one expired first per satellite.
/// This is an engineering limit, not a broadcast rate claim. [`Satellite`] admits 142
/// Kepler satellites and 27 GLONASS satellites: at most `K = 142 * 65` and `G = 27 * 65`
/// records. SBAS replacement keeps given order and at most two records for each of 39
/// PRNs, `S = 78`. No storage is allocated for unused satellites.
///
/// Let `E`, `R`, `B`, `U` be target `size_of` values of [`Ephemeris`],
/// [`GlonassEphemeris`], [`SbasEphemeris`] and `usize`. Let `H` be the private history
/// entry size (satellite, three optional times and a flag), and `N = 169`. Retained
/// buffer layouts need at most `K*E + G*R + S*B + (K+G+S)*U + N*H`, plus
/// `size_of::<LiveNavigation>()`. Vectors use exact reservations, never geometric growth.
/// Pruning and unstable index sorting are in place, without a record scratch copy.
///
/// During one insertion, count one incoming record and at most one extra vector slot.
/// Reallocation can keep old and new buffers at once. A conservative buffer peak is
/// `(2*K+1)*E + (2*G+1)*R + 3*S*B + (2*(K+G+S)+1)*U + 2*N*H`, plus the store and one
/// incoming record of the largest type. SBAS replacement can hold the old list and
/// both buffers of its growing replacement at once. These formulas count requested
/// buffer layouts; allocator overhead and stack frames depend on the target.
/// Caller-owned iterators, input chunks, output and owned clones are outside this
/// bound. A `std` stream also holds its separate `SbasNav` (up to 78 records),
/// pending decoder buffers and its frame reader. Count those buffers, input chunks
/// and caller output separately.
#[derive(Clone, Debug)]
pub struct LiveNavigation {
    navigation: Navigation,
    history: Vec<History>,
    newest_epoch: Option<Time>,
    stopped: Option<LiveNavigationError>,
}

#[derive(Clone, Copy, Debug)]
struct History {
    satellite: Satellite,
    earliest_loss: Option<Time>,
    latest_loss: Option<Time>,
    oldest: Option<Time>,
    seen: bool,
}

impl History {
    fn lose(&mut self, toe: Time) {
        self.earliest_loss = Some(self.earliest_loss.map_or(toe, |held| earlier(held, toe)));
        self.latest_loss = Some(self.latest_loss.map_or(toe, |held| later(held, toe)));
    }

    fn missing_at(&self, time: Time) -> bool {
        match (self.earliest_loss, self.latest_loss) {
            (Some(first), Some(last)) => {
                let future = if self.satellite.system() == System::Galileo {
                    first - time >= 0.0
                } else {
                    first - time > live_limit(self.satellite)
                };
                !future && !expired(self.satellite, last, time)
            }
            _ => false,
        }
    }
}

impl Default for LiveNavigation {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveNavigation {
    /// Empty live store, with no epoch and no allocated record or index buffer.
    pub fn new() -> Self {
        let mut navigation = Navigation::new(Vec::new(), None);
        navigation.index = Some(NavigationIndex::default());
        Self {
            navigation,
            history: Vec::new(),
            newest_epoch: None,
            stopped: None,
        }
    }

    /// Retained records in their source order. No mutable view is exposed.
    /// Check [`Self::stopped`] before using this view for a solve.
    pub fn navigation(&self) -> &Navigation {
        &self.navigation
    }

    /// Latched failure, if the run has stopped.
    pub fn stopped(&self) -> Option<LiveNavigationError> {
        self.stopped
    }

    /// Check the epoch before solving. `satellites` lists all requested state lookups.
    /// A rollback is allowed only when its requested satellites need no lost history.
    /// Time is GPST. Success can prune records against the newest observed epoch.
    /// A successful rollback keeps that newest epoch unchanged.
    ///
    /// # Errors
    ///
    /// [`LiveNavigationError::InvalidTime`] for an invalid fraction, or
    /// [`LiveNavigationError::MissingHistory`] when requested history is uncertain.
    /// Failure leaves retained records unchanged and latches the error. A stopped
    /// store returns its original error. Start [`Self::new`] to resume.
    pub fn set_epoch(
        &mut self,
        time: Time,
        satellites: impl IntoIterator<Item = Satellite>,
    ) -> Result<(), LiveNavigationError> {
        self.check()?;
        if !valid_time(time) {
            return self.finish(Err(LiveNavigationError::InvalidTime));
        }
        for satellite in satellites {
            if self
                .history
                .iter()
                .any(|history| history.satellite == satellite && history.missing_at(time))
            {
                return self.finish(Err(LiveNavigationError::MissingHistory { satellite }));
            }
        }
        if self.newest_epoch.is_none_or(|held| time > held) {
            self.newest_epoch = Some(time);
            if self.history.iter().any(|history| {
                history
                    .oldest
                    .is_some_and(|toe| expired(history.satellite, toe, time))
            }) {
                prune(&mut self.navigation.ephemerides, &mut self.history, time);
                prune(&mut self.navigation.glonass, &mut self.history, time);
                let index = self
                    .navigation
                    .index
                    .get_or_insert_with(NavigationIndex::default);
                reindex(
                    &self.navigation.ephemerides,
                    &mut index.ephemerides,
                    |eph| eph.satellite,
                );
                reindex(&self.navigation.glonass, &mut index.glonass, |eph| {
                    eph.satellite
                });
            }
        }
        Ok(())
    }

    /// Add one checked Kepler record with the order and keys of [`Navigation::insert`].
    /// Success can keep the earlier duplicate or discard an expired incoming record.
    /// The retained first record still supplies group delay. Times are GPST.
    ///
    /// # Errors
    ///
    /// [`LiveNavigationError::InvalidRecord`] for a wrong system, fractional `toe`,
    /// invalid other time fraction, nonfinite orbit, clock or group delay, or a
    /// [`GroupDelay::Glonass`] value. Other finite delay kinds pass this check.
    /// [`LiveNavigationError::HistoryFull`] when another candidate exceeds the limit.
    /// Every error stops the store. A stopped store returns its original error.
    pub fn insert(&mut self, record: Ephemeris) -> Result<(), LiveNavigationError> {
        self.check()?;
        let index = self
            .navigation
            .index
            .get_or_insert_with(NavigationIndex::default);
        let result = insert_live(
            &mut self.navigation.ephemerides,
            &mut index.ephemerides,
            &mut self.history,
            self.newest_epoch,
            record,
        );
        self.finish(result)
    }

    /// Add one checked GLONASS record with the rules of [`Navigation::insert_glonass`].
    /// Duplicate and expired-record outcomes follow [`Self::insert`]. The first record
    /// supplies the channel and group delay. Times are GPST, position is PZ-90 ECEF in m.
    ///
    /// # Errors
    ///
    /// [`LiveNavigationError::InvalidRecord`] for a non-GLONASS satellite, fractional
    /// `toe`, invalid `tof` fraction or nonfinite position, velocity, acceleration,
    /// clock or known delay. [`LiveNavigationError::HistoryFull`] at the candidate limit.
    /// Every error stops the store. A stopped store returns its original error.
    pub fn insert_glonass(&mut self, record: GlonassEphemeris) -> Result<(), LiveNavigationError> {
        self.check()?;
        let index = self
            .navigation
            .index
            .get_or_insert_with(NavigationIndex::default);
        let result = insert_live(
            &mut self.navigation.glonass,
            &mut index.glonass,
            &mut self.history,
            self.newest_epoch,
            record,
        );
        self.finish(result)
    }

    /// The store works and every coefficient is finite; else the store stops.
    fn accept_klobuchar(&mut self, values: &Klobuchar) -> Result<(), LiveNavigationError> {
        self.check()?;
        let mut coefficients = values.alpha.iter().chain(&values.beta);
        if !coefficients.all(|value| value.is_finite()) {
            return self.finish(Err(LiveNavigationError::InvalidKlobuchar));
        }
        Ok(())
    }

    /// Replace the Klobuchar values of GPS. Coefficient units follow [`Klobuchar`].
    ///
    /// # Errors
    ///
    /// [`LiveNavigationError::InvalidKlobuchar`] for a nonfinite coefficient, with the
    /// old values retained. Every error stops the store. A stopped store returns its
    /// original error.
    pub fn set_klobuchar(&mut self, values: Klobuchar) -> Result<(), LiveNavigationError> {
        self.accept_klobuchar(&values)?;
        self.navigation.klobuchar = Some(values);
        Ok(())
    }

    /// Replace the Klobuchar values of QZSS
    /// ([`Navigation::qzss_klobuchar`]). Coefficient units follow [`Klobuchar`].
    ///
    /// # Errors
    ///
    /// Those of [`Self::set_klobuchar`].
    pub fn set_qzss_klobuchar(&mut self, values: Klobuchar) -> Result<(), LiveNavigationError> {
        self.accept_klobuchar(&values)?;
        self.navigation.set_qzss_klobuchar(Some(values));
        Ok(())
    }

    /// Replace SBAS records in given order, without sorting or removing duplicates.
    /// Reject a third record per PRN. Copy no spare capacity from the input iterator.
    /// A rejected replacement leaves the old view intact and stops the run.
    /// An empty input clears the SBAS list. Times are GPST. Position and derivatives
    /// keep the broadcast ECEF frame and units of [`SbasEphemeris`].
    ///
    /// # Errors
    ///
    /// [`LiveNavigationError::InvalidRecord`] for a non-SBAS satellite, invalid time
    /// fraction or nonfinite orbit or clock field. [`LiveNavigationError::HistoryFull`]
    /// for a third record of one satellite. A stopped store returns its original error.
    pub fn replace_sbas(
        &mut self,
        records: impl IntoIterator<Item = SbasEphemeris>,
    ) -> Result<(), LiveNavigationError> {
        self.check()?;
        let mut next: Vec<SbasEphemeris> = Vec::new();
        for record in records {
            let satellite = record.satellite;
            if satellite.system() != System::Sbas
                || !valid_time(record.t0)
                || !valid_time(record.tof)
                || !record
                    .position
                    .as_array()
                    .iter()
                    .chain(&record.velocity)
                    .chain(&record.acceleration)
                    .chain([&record.af0, &record.af1])
                    .all(|value| value.is_finite())
            {
                return self.finish(Err(LiveNavigationError::InvalidRecord { satellite }));
            }
            if next
                .iter()
                .filter(|held| held.satellite == satellite)
                .count()
                == SBAS_LIMIT
            {
                return self.finish(Err(LiveNavigationError::HistoryFull { satellite }));
            }
            next.reserve_exact(1);
            next.push(record);
        }
        self.navigation.sbas = next;
        let index = self
            .navigation
            .index
            .get_or_insert_with(NavigationIndex::default);
        reindex(&self.navigation.sbas, &mut index.sbas, |eph| eph.satellite);
        Ok(())
    }

    fn check(&self) -> Result<(), LiveNavigationError> {
        self.stopped.map_or(Ok(()), Err)
    }

    fn finish(
        &mut self,
        result: Result<(), LiveNavigationError>,
    ) -> Result<(), LiveNavigationError> {
        if let Err(error) = result {
            self.stopped = Some(error);
        }
        result
    }
}

fn valid_time(time: Time) -> bool {
    (0.0..=1.0).contains(&time.frac())
}

fn earlier(a: Time, b: Time) -> Time {
    if a.secs() <= b.secs() { a } else { b }
}

fn later(a: Time, b: Time) -> Time {
    if a.secs() >= b.secs() { a } else { b }
}

fn live_limit(satellite: Satellite) -> f64 {
    kepler_limit(satellite.system()).unwrap_or(MAXDTOE_GLO)
}

fn expired(satellite: Satellite, toe: Time, epoch: Time) -> bool {
    toe - epoch < -live_limit(satellite)
}

fn reindex<T>(records: &[T], index: &mut Vec<usize>, satellite: impl Fn(&T) -> Satellite) {
    index.clear();
    index.reserve_exact(records.len());
    index.extend(0..records.len());
    index.sort_unstable_by_key(|&source| (satellite(&records[source]), source));
}

trait LiveRecord: Sized {
    type Key: PartialEq;
    fn satellite(&self) -> Satellite;
    fn toe(&self) -> Time;
    fn compare(a: &Self, b: &Self) -> Ordering;
    fn key(&self) -> Self::Key;
    fn accepts(satellite: Satellite) -> bool;
    fn valid(&self) -> bool;
}

impl LiveRecord for Ephemeris {
    type Key = (Satellite, i64, i32, bool);
    fn satellite(&self) -> Satellite {
        self.satellite
    }
    fn toe(&self) -> Time {
        self.toe
    }
    fn compare(a: &Self, b: &Self) -> Ordering {
        compare_ephemeris(a, b)
    }
    fn key(&self) -> Self::Key {
        duplicate_key(self)
    }
    fn accepts(satellite: Satellite) -> bool {
        kepler_limit(satellite.system()).is_some()
    }
    fn valid(&self) -> bool {
        Self::accepts(self.satellite)
            && self.toe.frac() == 0.0
            && valid_time(self.toc)
            && valid_time(self.ttr)
            && [
                self.a, self.e, self.i0, self.omg0, self.omg, self.m0, self.deln, self.omgd,
                self.idot, self.crc, self.crs, self.cuc, self.cus, self.cic, self.cis, self.toes,
                self.fit, self.f0, self.f1, self.f2,
            ]
            .iter()
            .all(|value| value.is_finite())
            && match self.group_delay {
                GroupDelay::Glonass { .. } => false,
                delay => delay.to_tgd().iter().all(|value| value.is_finite()),
            }
    }
}

impl LiveRecord for GlonassEphemeris {
    type Key = (Satellite, i64, u32);
    fn satellite(&self) -> Satellite {
        self.satellite
    }
    fn toe(&self) -> Time {
        self.toe
    }
    fn compare(a: &Self, b: &Self) -> Ordering {
        compare_glonass(a, b)
    }
    fn key(&self) -> Self::Key {
        glonass_duplicate_key(self)
    }
    fn accepts(satellite: Satellite) -> bool {
        satellite.system() == System::Glonass
    }
    fn valid(&self) -> bool {
        Self::accepts(self.satellite)
            && self.toe.frac() == 0.0
            && valid_time(self.tof)
            && self
                .position
                .as_array()
                .iter()
                .chain(&self.velocity)
                .chain(&self.acceleration)
                .chain([&self.taun, &self.gamn])
                .all(|value| value.is_finite())
            && self.dtaun.is_none_or(f64::is_finite)
    }
}

fn history_at(history: &mut Vec<History>, satellite: Satellite) -> usize {
    let at = history.partition_point(|held| held.satellite < satellite);
    if history
        .get(at)
        .is_none_or(|held| held.satellite != satellite)
    {
        history.reserve_exact(1);
        history.insert(
            at,
            History {
                satellite,
                earliest_loss: None,
                latest_loss: None,
                oldest: None,
                seen: false,
            },
        );
    }
    at
}

fn insert_live<T: LiveRecord>(
    records: &mut Vec<T>,
    index: &mut Vec<usize>,
    history: &mut Vec<History>,
    newest: Option<Time>,
    record: T,
) -> Result<(), LiveNavigationError> {
    let satellite = record.satellite();
    if !record.valid() {
        return Err(LiveNavigationError::InvalidRecord { satellite });
    }
    let incoming_expired = newest.is_some_and(|time| expired(satellite, record.toe(), time));
    let first = records_for(records, Some(index), satellite, T::satellite).next();
    let duplicate_first = first.is_some_and(|held| held.key() == record.key());
    let duplicate = records_for(records, Some(index), satellite, T::satellite)
        .any(|held| held.key() == record.key());
    let at = history_at(history, satellite);
    if incoming_expired && first.is_some_and(|held| T::compare(held, &record) != Ordering::Greater)
    {
        if !duplicate {
            history[at].lose(record.toe());
        }
        return Ok(());
    }
    let count = records_for(records, Some(index), satellite, T::satellite)
        .filter(|held| newest.is_none_or(|time| !expired(satellite, held.toe(), time)))
        .count();
    if !incoming_expired && !duplicate && count >= CANDIDATE_LIMIT {
        return Err(LiveNavigationError::HistoryFull { satellite });
    }
    let displaced = first.is_some_and(|held| {
        newest.is_some_and(|time| expired(satellite, held.toe(), time))
            && T::compare(held, &record) == Ordering::Greater
    });
    if displaced
        && !duplicate_first
        && let Some(&source) = satellite_indices(records, index, satellite, T::satellite).first()
    {
        history[at].lose(records[source].toe());
        records.remove(source);
    }
    if !duplicate {
        records.reserve_exact(1);
    }
    if !insert_unique(records, record, T::compare, T::key) {
        return Ok(());
    }
    reindex(records, index, T::satellite);
    history[at].oldest = records_for(records, Some(index), satellite, T::satellite)
        .skip(1)
        .map(T::toe)
        .reduce(earlier);
    Ok(())
}

fn prune<T: LiveRecord>(records: &mut Vec<T>, history: &mut [History], time: Time) {
    for held in history.iter_mut().filter(|held| T::accepts(held.satellite)) {
        held.oldest = None;
        held.seen = false;
    }
    records.retain(|record| {
        let satellite = record.satellite();
        let at = history.partition_point(|held| held.satellite < satellite);
        let held = &mut history[at];
        if !held.seen {
            held.seen = true;
            return true;
        }
        if expired(satellite, record.toe(), time) {
            held.lose(record.toe());
            false
        } else {
            held.oldest = Some(
                held.oldest
                    .map_or(record.toe(), |toe| earlier(toe, record.toe())),
            );
            true
        }
    });
}
