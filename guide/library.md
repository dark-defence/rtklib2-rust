# Use the library

This guide is for version 0.3.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [convbin](convbin.md), [rnx2rtkp](rnx2rtkp.md), [str2str](str2str.md), [GUI](gui.md),
[limits and differences](differences.md), [fixed C defects](fixed-c-defects.md).

API docs on docs.rs, latest published version: [rtklib2](https://docs.rs/rtklib2),
[rtklib2-core](https://docs.rs/rtklib2-core),
[rtklib2-formats](https://docs.rs/rtklib2-formats) and
[rtklib2-stream](https://docs.rs/rtklib2-stream).

## Packages

The release has five packages: four library packages and the program package
`rtklib2-cli`. They are listed in dependency order.

1. `rtklib2-core`: time, coordinates, measurements, broadcast satellite states, single
   point positioning (SPP), RTK and PPP.
2. `rtklib2-formats`: RINEX, UBX, RTCM 3, conversion and protocol text.
3. `rtklib2-stream`: serial, files, standard I/O, TCP, UDP, NTRIP, the stream server and
   the live sessions for single point and RTK.
4. `rtklib2`: one public entry to the three libraries above.
5. `rtklib2-cli`: the program `rtklib2` with the commands `convbin`, `str2str` and
   `rnx2rtkp`.

The desktop program `rtklib2-gui` is not part of these packages and is not on crates.io.
Most users add only `rtklib2`. It re-exports the modules of `rtklib2-core` and
`rtklib2-formats`, and the whole `rtklib2-stream` crate as `rtklib2::stream`.

## Add the library to a project

Add the library with this command.

```sh
cargo add rtklib2@0.3.0
```

The three other library packages have the same version number. All versions are listed at
<https://crates.io/crates/rtklib2/versions>.

Without the registry, use a path dependency to a source checkout, or a git dependency on
the repository. A git dependency in `Cargo.toml` looks like this.

```toml
rtklib2 = { git = "https://github.com/dark-defence/rtklib2-rust" }
```

Building the libraries and the program `rtklib2` needs Rust 1.89 or newer.

## Use without the standard library

The full library uses `std`. For `no_std` with `alloc`, use `rtklib2-core` directly.
Turn off its default features and turn on the feature `libm`. The core does no file or
network input or output. The other libraries need `std`.

## First steps

The [crate documentation of `rtklib2`](https://docs.rs/rtklib2) has examples that the
build checks, and file examples that need your own input files. To build and open the
documentation of a source checkout, use these commands.

```sh
cargo doc --locked --no-deps -p rtklib2 --open
cargo doc --locked --no-deps -p rtklib2-core -p rtklib2-formats \
  -p rtklib2-stream -p rtklib2
```

The second command builds all four documentation sets, so the links between them work.
The source of the examples is in the module documentation of [the facade
crate](../crates/rtklib2/src/lib.rs): see the sections "Start here", "Example" and "RTK
example".

A usual file run has these steps.

1. Read the files with `rtklib2::rinex::read_obs_file` and
   `rtklib2::rinex::read_nav_file`.
2. For single point positioning, make one `rtklib2::spp::Spp` for the whole run and call
   `Spp::solve` for each epoch. It keeps the last position as the start of the next
   epoch.
3. For relative positioning, make one `rtklib2::rtk::Rtk` for the whole run and call
   `Rtk::solve` for each rover epoch. You pair the epochs: you choose the base epoch for
   each rover epoch, and you give the base position as an ECEF position in metres.
   With all epochs in memory, `rtklib2::post::process` does steps 2 and 3 for you and
   pairs the epochs. An RTK run goes forward, backward or both ways with one combined
   result; a single point run is always forward. With `PostOptions::one_solution` a static
   run gives one solution in place of one for each epoch; the time of that solution is
   that of the first epoch that the relative step took up; a backward run gives the time
   of the solution.
4. Write the positions with `rtklib2::pos::PosWriter`. It writes the `.pos` text of
   RTKLIB, with velocity columns on request.

Check every solve result. `Rtk::solve` can give these outcomes.

- `Float`: a float solution.
- `Fix`: a solution with fixed integer ambiguities. It comes only when the search is on, as
  it is by default.
- `Dgps`: used when fewer than four satellites have a valid phase, and in the mode
  `RtkMode::Dgps`.
- `Single`: only when the option `output_single` is on, and the relative step ends early
  or its iteration fails. If the single point step was skipped, an earlier status and
  earlier values can remain.
- `Err`: the epoch has no solution. Skip that epoch and go on with the next one.

Check both the result and the status that the solution returns.

With dynamics (`options.dynamics`, on by default) the RTK filter also carries the velocity
and acceleration of the rover. With long epochs RTKLIB-EX can then be wrong by kilometres;
rtklib2 fixes this (KD-RK18 in the [list of fixed defects](fixed-c-defects.md)). In the
stored run with 30 s epochs and surveyed marks, rtklib2 stays within 0.46 m of the
surveyed position. With 300 s or more between the epochs and dynamics on, the precision
of `f64` is at its limit and some epochs can give an error (`Error::SingularMatrix`):
then set `options.dynamics` to `false`.

## From files to a solution file

`rtklib2::stream::post_files` runs a whole run over RINEX files, as the program
`rnx2rtkp` of RTKLIB does. It reads the observation and navigation files, asks you for the
options, solves and writes the `.pos` file.

```rust,ignore
let names = ["rover.obs", "base.obs", "brdc.nav"].map(String::from);
let files = PostFiles::from_arguments(&names)?;
let report = run_to_files(
    &files,
    &PostSpan::default(),
    &BasePosition::Given(base_position),
    &PostOutput::default(),
    "rover.pos",
    &mut |_data, _form| Ok(PostOptions::relative(RtkOptions::default())),
    &mut |_step| ControlFlow::Continue(()),
)?;
println!("{} solutions", report.solutions);
```

- `prepare` (the first closure) gets the data that was read, for example the antenna values
  of the headers. It gives the options and can change the form of the `.pos` file.
  `prepare` can also set `PosOptions::option_lines`; a run writes no option lines by
  itself.
- The observer sees each rover epoch and can stop the run.
- `PostOutput::status` asks for the status file `<name>.stat` of an RTK or single point run.
- `run_to_writer` writes the `.pos` text into a writer and makes no file.
- `read_data` gives the data in memory, for a run with `rtklib2::post::process`.
- When the rover files have time marks (epoch flag 5) in the span, `run_to_files` also
  writes the events file `<name without extension>_events.pos` with the position at each
  mark. `PostReport::marks` has the count. A run without marks leaves an events file of an
  earlier run as it is; `PostReport::earlier_events_file` names it. A writer gets no events
  file: there, give `RinexObs::marks` to `PostInput::marks`, run `rtklib2::post::process`
  and write `PostSolution::marks` with `PosWriter::write_mark` into a second writer.
- No file is made or changed before all inputs are read, the options are checked and the
  base position is found. An output that names an input is refused (on Windows not through
  a hard link).

Both receivers are in memory for the whole run. One receiver of a station with all systems
takes about 60 MB for a day at 30 s and about 1.8 GB for a day at 1 Hz (from the layout of
the types, not measured). For long data at a high rate set `PostSpan::interval` or a time
span.

`BasePosition` says where the base position of a relative run comes from: your own
(`Given`), the header of the base file (`Header`), a station position file
(`StationFile`) or the mean of the single point solutions of the base
(`MeanOfSinglePoints`). In the mode `RtkMode::Fixed` the same values say where the
position of the rover comes from, with `rover_position` in the `prepare` closure. The
[documentation of the module](../crates/rtklib2-stream/src/post_files.rs)
has the rules.

A file name may hold `*`. For names with time keywords (`%Y`, `%n`, `%h` and the others of
`rtklib2::keywords`), with `%r` and `%b` for lists of rovers and base stations, or for
sessions, fill a `PlanTemplate`, call `plan` and then `run_all`:

```rust,ignore
let mut template = PlanTemplate::default();
template.files.rover = vec!["%r%n0.%yo".to_owned()];
template.files.base = vec!["3040%n0.%yo".to_owned()];
template.files.navigation = vec!["brdc%n0.%yn".to_owned()];
template.rovers = vec!["0759".to_owned()];
template.span.start = Some(start);
template.span.end = Some(end);
template.session = Some(3600.0);
template.output = "%r_%Y%m%d%h.pos".to_owned();
let results = run_all(&plan(&template)?, &BasePosition::Header, &output, prepare, observer)?;
```

`plan` gives the names of all runs before a file is read. `run_all` gives one result for
each `.pos` file: the report, or the error of that file. An error of one file does not end
the others, but `PostError::Stopped` from `prepare` does: no further run is started.
`run_planned_to_writer` does one run of the plan into a writer. An output name
without time keywords gets all sessions in one file. `PlannedResult` names the files that
were made, the input files that are not there (`missing_files`) and the sessions that had no
data (`skipped`), also when the result is an error. `prepare` of `run_all` and
`run_planned_to_writer` gets the `PlannedRun` first.

A session ends 0.025 s before the next one starts, and each takes epochs up to 0.025 s
outside its span. An epoch less than 0.025 s before the start of a session is solved in
both, and for some lengths (for example 10 minutes or 24 hours, not 1 hour) one exactly at
the start too. A file of both sessions has one line for it, from the filter that has run
longer: that of the session that ends, and in a backward run that of the new session. When
the preferred session has no line for the epoch, the line of the other one stays
(RTKLIB-EX writes both lines). A time mark there has one line in the events file: a position
when one of the two sessions has one.

## Solution status files

`rtklib2::status::StatusWriter` writes the status file (`.stat`) of RTKLIB: the states of
each epoch, and with the level `Residual` one line for each satellite and frequency. For an
RTK run, call `write_rtk` right after each `Ok` of `Rtk::solve`. In a run of
`rtklib2::post::process`, call it in the observer with the engine of the step
(`PostStep::rtk`).

```rust,ignore
let file = BufWriter::new(File::create("run.pos.stat")?);
let mut writer = StatusWriter::new(file, StatusLevel::Residual);
for (rover, base) in &pairs {
    if let Ok(solution) = rtk.solve(rover, base, &base_position, &nav) {
        writer.write_rtk(&solution, &rtk)?;
    }
}
writer.into_inner().flush()?;
```

For single point positioning, solve each epoch with `Spp::solve_with_satellites` and give
both results to `write_single`. In a run of `rtklib2::post::process`, call it in the
observer with the satellites of the step (`PostStep::satellites`).

```rust,ignore
for epoch in &epochs {
    if let Ok((solution, satellites)) = spp.solve_with_satellites(epoch, &nav) {
        writer.write_single(&solution, &satellites)?;
    }
}
```

The [documentation of the module](../crates/rtklib2-formats/src/status.rs) lists each
line with its fields and units.

With the GLONASS mode auto calibration the file has the receiver bias lines (`$HWBIAS`),
and with the mode fix-and-hold each satellite line has the channel bias that the holds
learned.

## Modes `Dgps` and `Fixed`

`RtkMode::Dgps` uses the code measurements only. There are no phase bias states and no
integer search, and a solved epoch has the status `Dgps`.

`RtkMode::Fixed` takes the position of the rover as known: set `options.rover_position`.
`Rtk::new` gives `Error::RoverPositionUnknown` when it is `None` or three zeros. The
position of each solution is that value; the other states, such as the ambiguities and the
atmosphere, are estimated, so the mode is a check of the data against a known place. A
fixed solution (Q=1) can differ from it by a very small amount. Over files,
`rtklib2_stream::post_files::rover_position` finds the position in the same sources as the
base position.

## Precise point positioning

`rtklib2_core::ppp::Ppp` computes a position from the carrier phases and the pseudoranges
of one receiver, without a base. It takes the ionosphere-free combination of two
frequencies, or each of 1 to 4 frequencies with an estimated or the broadcast ionosphere,
with broadcast or precise orbits and clocks. With broadcast ones the position of a stored
hour of one station is about 1 m from the one in the file header. The commands and the
option files do not have it. The default ionosphere option is the one of RTKLIB-EX,
`PppIonosphere::Broadcast`; this example takes the combination.

```rust,no_run
use rtklib2::ppp::{Ppp, PppIonosphere, PppMode, PppOptions, PppTroposphere};
use rtklib2::rinex::{read_nav_file, read_obs_file};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rover = read_obs_file("rover.obs")?;
    let nav = read_nav_file("nav.rnx")?;
    let mut options = PppOptions::default();
    options.ionosphere = PppIonosphere::IonoFree;
    options.troposphere = PppTroposphere::EstimateZenith;
    options.mode = PppMode::Static;
    let mut ppp = Ppp::new(options)?;
    for epoch in &rover.epochs {
        match ppp.solve(epoch, &nav) {
            Ok(solution) => println!("{:?}", solution.position),
            Err(error) => println!("no solution: {error}"),
        }
    }
    Ok(())
}
```

`PppMode::Fixed` takes the position as known and estimates the other states.
With `PppIonosphere::Estimate` the engine has one vertical ionosphere delay for each
satellite; with `PppIonosphere::Broadcast` it takes the model of the navigation file, which
also works with 1 frequency. The start of a delay of `Estimate` needs the codes of slot 0
and of the second slot of the combination (slot index 2 with 1 or with 3 and more
frequencies, slot 1 for GLONASS and with 2 frequencies), so L1/L2 data needs `frequencies`
2, as in RTKLIB-EX.
`Ppp::states` gives the clocks, the ionosphere delays, the zenith delay and the gradients of the troposphere,
`Ppp::satellites` the residuals and the phase biases, and `Ppp::events` the cycle slips and
the rejected satellites of the last epoch. To process backward, give the epochs from the
last to the first.

### Precise orbits and clocks

Set `ephemeris` to `EphemerisSource::Precise` and give the orbits and clocks to the
navigation data ([precise orbits and clocks](#precise-orbits-and-clocks)). The broadcast
navigation file is still needed: for the single point position of each epoch and for the
GLONASS channels. These switches are off by default; each name in brackets is the option of
RTKLIB-EX:

- `satellite_variation` (`pos1-posopt1`): the variation of the satellite antennas of
  `PreciseProducts::antennas`. Their offsets apply to precise orbits without it.
- `antenna_variation` (`pos1-posopt2`): the variation of `antenna_rover`.
- `phase_windup` (`pos1-posopt3`): the turn of the carrier phase.
- `exclude_eclipsed` (`pos1-posopt4`): leave out a satellite in the shadow of the Earth
  whose antenna type is `BLOCK IIA` or not known. Without satellite antennas every type is
  not known.
- `day_boundary_reset` (`pos1-posopt6`): start the phase biases again at the first
  observation of a day.
- `tides` and `ocean_loading_rover` (`pos1-tidecorr`): the tides, as [below](#tides). The
  Earth orientation values are those of `TideOptions::earth_orientation`.

```rust,no_run
use std::fs::File;
use std::io::BufReader;

use rtklib2::antex::{read_antenna_file, set_up_antenna};
use rtklib2::blq::find_ocean_loading;
use rtklib2::coord::EnuVector;
use rtklib2::earth::EarthOrientationTable;
use rtklib2::ephemeris::EphemerisSource;
use rtklib2::erp::read_erp;
use rtklib2::ppp::{Ppp, PppIonosphere, PppMode, PppOptions, PppTroposphere};
use rtklib2::precise::PreciseProducts;
use rtklib2::rinex::{read_clock, read_nav_file, read_obs_file};
use rtklib2::sp3::read_sp3;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rover = read_obs_file("rover.obs")?;
    let first = rover.epochs.first().ok_or("no observations")?.time;
    let antennas = read_antenna_file("igs20.atx")?;

    let mut products = PreciseProducts::default();
    products
        .orbits
        .add(read_sp3(BufReader::new(File::open("orbit.sp3")?))?)?;
    products
        .clocks
        .add(read_clock(BufReader::new(File::open("clock.clk")?))?)?;
    products.antennas = antennas.satellite_antennas(first);
    let mut nav = read_nav_file("nav.rnx")?;
    nav.set_precise(Some(products));

    let mut options = PppOptions::default();
    options.ionosphere = PppIonosphere::IonoFree;
    options.troposphere = PppTroposphere::EstimateZenith;
    options.mode = PppMode::Static;
    options.ephemeris = EphemerisSource::Precise;
    // the antenna and the delta of the observation file header
    let delta = EnuVector::from_raw([0.0; 3]);
    options.antenna_rover = set_up_antenna("*", delta, &rover.station, &antennas).antenna;
    options.antenna_variation = true;
    options.satellite_variation = true;
    options.phase_windup = true;
    options.exclude_eclipsed = true;
    let records = read_erp(BufReader::new(File::open("earth.erp")?))?;
    options.tides.earth_orientation = EarthOrientationTable::try_new(records)?;
    options.tides.solid = true;
    options.tides.pole = true;
    let loading = BufReader::new(File::open("loading.blq")?);
    options.ocean_loading_rover = find_ocean_loading(loading, &rover.station.marker_name)?;
    options.tides.ocean = true;

    let mut ppp = Ppp::new(options)?;
    for epoch in &rover.epochs {
        if let Ok(solution) = ppp.solve(epoch, &nav) {
            println!("{:?}", solution.position);
        }
    }
    Ok(())
}
```

The standard deviations of the clocks in the products enter the variance of every phase and
code, as in RTKLIB-EX. Products whose values are large make the solution converge slowly.
The experimental rapid product of Geoscience Australia that the tests take gives 1.27 m for
every satellite clock: after one hour of one station the position is then 1.3 m from the
reference. The same files without that value give 0.09 m; such a clock file is a changed
copy, made to show the effect. The engine keeps the rule of RTKLIB-EX.

## Fixed ambiguities

The integer ambiguity search of RTK is on by default, as in RTKLIB-EX: the options of
`RtkOptions::default()` search and hold the integers (`AmbiguityMode::FixAndHold`, GLONASS
with `GlonassAmbiguity::FixAndHold`). So the status of a fixed epoch is `Fix`: code that
takes only `Float` solutions must take `Fix` ones too. A fixed solution is no proof that
the integers are right. To switch the search off, set `options.ambiguity.mode` to
`AmbiguityMode::Off`; then every relative solution is float. The modes are these, set in
`options.ambiguity.mode`; the [RTK example](../crates/rtklib2/src/lib.rs) takes the
default.

- `AmbiguityMode::Continuous`: the filter carries the float ambiguities from epoch to
  epoch, and each epoch searches their integers.
- `AmbiguityMode::Instantaneous`: the ambiguities start new in each epoch, from the data
  of that epoch alone.
- `AmbiguityMode::FixAndHold`: as continuous, and after
  `options.ambiguity.min_fixed_epochs` fixed epochs in a row the integers go back into the
  filter and reach the later epochs. A wrong integer is held in the same way.

With `RtkMode::StaticStart` in `options.mode` the rover is static until
`options.ambiguity.min_fixed_epochs` epochs in a row are fixed, and kinematic after
that. More than 300 s without rover data lead back to the static phase. `Rtk::mode`
gives the phase.

A `Fix` solution has the position of the fixed integers. `Solution::ratio` is the ratio of
the second best integer candidate over the best one; it is also there in a float epoch whose
ratio was below the threshold. `Rtk::ambiguity_attempts` gives each search of the last
call: its satellite pairs, ratio, threshold and outcome. `Rtk::events` says why a search
did not run or did not pass; with the ionosphere-free combination there is no such
event.

An epoch stays float, for example:

- when the mean position variance is above `options.position_variance_limit` (default
  0.25 m^2). In kinematic mode without dynamics with the instantaneous search, the
  variance of one epoch alone can be above it, so no search runs;
- when there are fewer satellite pairs than `options.ambiguity.min_fixed_satellites`
  minus 1;
- when the ratio is below the threshold (default 3).

A fixed solution can be wrong: the ratio test is no proof that the integers are right.

By default GLONASS is `GlonassAmbiguity::FixAndHold` (below): its satellites enter the
search after the first hold. With `GlonassAmbiguity::On` they are searched from the start,
and no bias between the GLONASS channels is estimated, so this is right only when both
receivers have the same bias, as two receivers of one type mostly have. Two modes are for
receivers of different types.

With `GlonassAmbiguity::AutoCalibration` the filter estimates one bias between the
channels for each of the first two frequencies, and `Rtk::states` shows it
(`glonass_bias`, m for each step of the channel number). It runs also without the
integer search. With the default start variance
(`options.ambiguity.glonass_bias_variance`, 1e-9 m^2) the bias moves by less than
0.001 m in one hour, while the bias of two receivers of different types was about 0.006
m in a trial run. So set the start value (`glonass_bias`) and a start variance that lets
it move. With a very large start variance (0.01 m^2 in a trial run) the code
measurements pull the bias far off, and no epoch is fixed.

With `GlonassAmbiguity::FixAndHold` and `AmbiguityMode::FixAndHold`, GLONASS enters the
search after the first hold, and each hold moves a part (`options.ambiguity.hold_gain`,
default 0.01) of the fraction of the GLONASS and SBAS phase biases into channel biases
of the first two GLONASS frequencies and of SBAS. `GlonassAmbiguity::Off` leaves GLONASS
float. BeiDou satellites stay float unless `options.ambiguity.beidou` is on, which is
off by default as in RTKLIB-EX. With the ionosphere-free combination no search runs: a
run that asks for both stays float.

## Integer least squares for your own filter

`rtklib2::lambda` gives the integer least squares step of carrier phase ambiguities alone
(LAMBDA with the MLAMBDA search), for a program with its own filter. Give it the float
ambiguities and their covariance to `integer_least_squares`; it gives the best integer
vectors with their squared norms. The values carry small rounding errors: round them before
you convert them to an integer type. The ratio test on the two best norms is the work of the
caller. The RTK engine uses this module for its own search. Its full documentation is the
rustdoc of `rtklib2::lambda`.

## Correct receiver antennas

The RTK engine applies the antenna of each receiver to its ranges: the offset of the phase
center, the delta from the station mark and, when `antenna_variation` is on, the phase
center variation. The calibration comes from an antenna file (ANTEX or NGS). The name `*`
takes the antenna type and the delta from the observation header.

```rust
use rtklib2::antex::{read_antenna_file, set_up_antenna};
use rtklib2::coord::EnuVector;
use rtklib2::rinex::read_obs_file;
use rtklib2::rtk::RtkOptions;

let file = read_antenna_file("igs14.atx")?;
let rover = read_obs_file("rover.obs")?.station;
let base = read_obs_file("base.obs")?.station;
let delta = EnuVector::try_new(0.0, 0.0, 0.0)?;
let setups = [rover, base].map(|station| set_up_antenna("*", delta, &station, &file));
for setup in &setups {
    if setup.matched.is_none() {
        println!("no calibration of {}: only the antenna delta is used", setup.asked);
    }
}
let mut options = RtkOptions::default();
options.antenna_variation = true;
[options.antenna_rover, options.antenna_base] = setups.map(|setup| setup.antenna);
```

- With a delta, the solution is that of the station mark, and the base position must be
  that of the mark of the base. The single point positions, also those of `out-outsingle`
  and the base position of `ant2-postype=single`, have no antenna term: they are positions
  of the antenna phase center.
- A frequency with no calibration gets the delta only. So does an antenna that is not in
  the file: the library prints nothing, and `matched` is `None`.
- For an option set, `rtk_options_with_antennas` does both set-ups from
  `ant1-anttype`, `ant2-anttype`, the antenna deltas and the two headers.

## Earth rotation, sun and moon

`rtklib2::earth` gives the sidereal time, the matrix from inertial to Earth-fixed axes and
the positions of the sun and the moon. The pole, UT1-UTC and the length of day come from
ERP records: build a table of them, also of several files, and ask for a time (GPS time).
The positions take UTC. These functions read no file. The RTK engine takes ERP records
for its [tides](#tides).

This program prints the position of the sun.

```rust
use rtklib2::earth::{EarthOrientationTable, sun_moon_positions};
use rtklib2::erp::read_erp;
use rtklib2::time::{CalendarFields, Time};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let text = "version 2\n\
                MJD X Y UT1-UTC LOD\n\
                56228.50 145507 311622 3469742 10253\n\
                56229.50 144461 311497 3460025 9177\n";
    let table = EarthOrientationTable::try_new(read_erp(text.as_bytes())?)?;
    let utc = Time::from_calendar(CalendarFields::try_new(2012, 10, 29, 0, 0, 0.0)?)?;
    let orientation = table.at(utc.utc_to_gps()).unwrap_or_default();
    let bodies = sun_moon_positions(utc, &orientation);
    println!("{:?}", bodies.sun);
    Ok(())
}
```

## Tides

The ground under a mark moves with the sun and the moon (solid earth tide), with the
weight of the ocean tides (ocean loading) and with the motion of the pole (pole tide).
`rtklib2::tides::TideOptions` says which of these three to compute.

- The PPP engine takes them from `PppOptions::tides` and
  `PppOptions::ocean_loading_rover` and moves the receiver by them in its residuals. The
  position of the solution stays that of the mark without tides. They are off by default.
- The RTK engine takes them from `RtkOptions::tides`, with the ocean loading values in
  `RtkOptions::ocean_loading_rover` and `ocean_loading_base`. It moves rover and base by
  their tides in its residuals. The positions of the solutions stay those of the marks
  without tides. `post::process` and `RtkSession` run the same engine. All tides are off by
  default, and the single point engine has none.
- The pole and UT1-UTC come from `TideOptions::earth_orientation`: ERP records of
  `rtklib2::erp::read_erp`, or of the files of a path with
  `rtklib2::stream::product_files::read_earth_orientation`.
  Without records UT1-UTC is 0 and there is no pole tide.
- The ocean loading values of a station come from `rtklib2::blq::find_ocean_loading`.
  Without them a station has no ocean part.
- An option set gives the three flags from `pos1-tidecorr`. It reads neither
  `file-eopfile` nor `file-blqfile`: put their values into the options yourself. The
  command [`rtklib2 rnx2rtkp`](rnx2rtkp.md#tides) reads both.
- `TideOptions::displacement` gives the sum of the parts that are on (ECEF, m) at a GPS
  time. Add it to the position of the mark.

This program prints the solid earth tide of a station.

```rust
use rtklib2::coord::EcefPosition;
use rtklib2::tides::TideOptions;
use rtklib2::time::{CalendarFields, Time};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut tides = TideOptions::default();
    tides.solid = true;
    let mark = EcefPosition::try_new(-3_978_242.437, 3_382_841.172, 3_649_902.767)?;
    let time = Time::from_calendar(CalendarFields::try_new(2026, 10, 27, 0, 0, 0.0)?)?;
    let displacement = tides.displacement(time, mark, None);
    println!("{:?}", displacement);
    Ok(())
}
```

The sources of the solid tide and of ocean loading are derived from software of the IERS
Conventions Center, under the IERS Conventions Software License. A program with this code
must come with the source of the three files `solid.rs`, `ocean.rs` and `constituents.rs`
of `crates/rtklib2-core/src/tides/`: see the file `LICENSE`.

## Precise orbits and clocks

Single point positioning and RTK can take the satellite states from precise products
instead of the broadcast ephemeris. `rtklib2::sp3::read_sp3` reads an orbit file (SP3) and
`rtklib2::rinex::read_clock` a RINEX clock file. Add the epochs of each file to
`rtklib2::precise::PreciseProducts`, one call for each file in the order of the files, give
the products to the navigation data and set the option `ephemeris`:

```rust,no_run
use std::fs::File;
use std::io::BufReader;

use rtklib2::ephemeris::EphemerisSource;
use rtklib2::precise::PreciseProducts;
use rtklib2::rinex::{read_clock, read_nav_file, read_obs_file};
use rtklib2::sp3::read_sp3;
use rtklib2::spp::{Spp, SppOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut products = PreciseProducts::default();
    products
        .orbits
        .add(read_sp3(BufReader::new(File::open("orbit.sp3")?))?)?;
    products
        .clocks
        .add(read_clock(BufReader::new(File::open("clock.clk")?))?)?;

    // The broadcast records stay in use: for the group delay and the GLONASS channels.
    let mut nav = read_nav_file("base.nav")?;
    nav.set_precise(Some(products));

    let mut options = SppOptions::default();
    options.ephemeris = EphemerisSource::Precise;
    let mut spp = Spp::new(options);
    for epoch in &read_obs_file("rover.obs")?.epochs {
        if let Ok(solution) = spp.solve(epoch, &nav) {
            println!("{:?}", solution.position);
        }
    }
    Ok(())
}
```

`RtkOptions` has the same field, and `OptionSet` sets it from `pos1-sateph` `precise`. A
satellite without a precise clock is left out. The health flags of the broadcast ephemeris
are not looked at, and its group delay is still applied. The receiver channel of a GLONASS
satellite comes from a broadcast record, so GLONASS needs one. The orbits are those of the
centres of mass: give the antennas of the satellites in `PreciseProducts::antennas` (next
section), or none for orbits that are at the antenna.
`Navigation::satellite_state_from` gives the state of one satellite.

## Satellite antennas and phase wind-up

`rtklib2::antex::read_antex` also reads the satellite antennas of an ANTEX file.
`satellite_antennas` gives those that hold at one time, as a run of RTKLIB-EX chooses them
at its first rover epoch. With them in `PreciseProducts::antennas`, the positions of
precise states are those of the antennas. Two more corrections are yours to add to the
phases and codes of your own method, such as precise point positioning:
`range_corrections` of an antenna gives the variation with the nadir angle (m, one value
for each frequency slot), and `rtklib2::attitude::phase_windup` the turn of the carrier
phase (cycles).

```rust,no_run
use rtklib2::antex::read_antenna_file;
use rtklib2::attitude::phase_windup;
use rtklib2::coord::EcefPosition;
use rtklib2::precise::PreciseProducts;
use rtklib2::sat::{Satellite, System};
use rtklib2::time::Time;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let time = Time::from_gps_week(2442, 172_800.0)?;
    let mut products = PreciseProducts::default();
    products.antennas = read_antenna_file("igs14.atx")?.satellite_antennas(time);

    // The position and the velocity of a satellite, from your state of it.
    let satellite = Satellite::new(System::Gps, 5)?;
    let position = EcefPosition::try_new(15_000_000.0, 10_000_000.0, 19_000_000.0)?;
    let velocity = [-2000.0, 1000.0, 1100.0];
    let receiver = EcefPosition::try_new(3_000_000.0, 3_000_000.0, 4_500_000.0)?;

    if let Some((_, antenna)) = products.antennas.iter().find(|(s, _)| *s == satellite) {
        let metres = antenna.range_corrections(position, receiver);
        println!("{} L1: {:.4} m", antenna.satellite_type, metres[0]);
    }
    // Give each call the result of the epoch before, 0 at the start.
    let cycles = phase_windup(time, position, velocity, receiver, 0.0);
    println!("{cycles:?}");
    Ok(())
}
```

## Corrections from a stream

A real-time service can send corrections of the satellite orbits and clocks, of code and
phase biases and of the ionosphere (state space representation, SSR). The RTCM 3 decoder
reads the messages 1057 to 1068, 1240 to 1270 and 4076 of the IGS. Each gives one
`rtklib2::rtcm3::SsrMessage`, and `rtklib2::corrections::Corrections` keeps the last
correction of each kind for each satellite. Set the time of the decoder first: a message
holds only the time of week or of day.

```rust
use rtklib2::corrections::Corrections;
use rtklib2::raw::{RawDecoder, RawEvent};
use rtklib2::rtcm3::Rtcm3Decoder;
use rtklib2::sat::{Satellite, System};
use rtklib2::time::Time;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // One frame of message 1058: the clock correction of G05.
    let bytes = [
        0xD3, 0x00, 0x12, 0x42, 0x22, 0xAA, 0x08, 0x20, 0x80, 0x00, 0x00, 0x22, 0x80, 0x27,
        0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x4B, 0x3C, 0xDE,
    ];
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2442, 174_600.0)?);
    let mut events = Vec::new();
    decoder.push_bytes(&bytes, &mut events);
    let mut store = Corrections::default();
    for event in &events {
        if let RawEvent::Corrections(message) = event {
            message.apply(&mut store);
        }
    }
    let satellite = Satellite::new(System::Gps, 5)?;
    let clock = store.satellite(satellite).and_then(|entry| entry.clock.as_ref());
    assert_eq!(clock.map(|clock| clock.polynomial), Some([0.5, 0.0, 0.0]));
    Ok(())
}
```

The offset of an orbit correction is subtracted from the broadcast position, in the radial,
along-track and cross-track axes. A clock correction is a range that is added to the
broadcast clock. Another source of corrections can fill the same store with
`Corrections::apply`.

### Use the corrections in a solution

Single point positioning and RTK can take the broadcast records with the corrections of
orbit and clock. Put the messages into the store of the navigation data and set the option
`ephemeris`. `CorrectedAntenna` is for orbit corrections that refer to the antenna of the
satellite, `CorrectedMass` for those that refer to its centre of mass; the second one adds
the antennas of `PreciseProducts::antennas`. Which of the two is right is a fact of the
service.

```rust,no_run
use rtklib2::ephemeris::{EphemerisSource, Navigation};
use rtklib2::obs::ObsEpoch;
use rtklib2::raw::{RawDecoder, RawEvent};
use rtklib2::rinex::{read_nav_file, read_obs_file};
use rtklib2::rtcm3::Rtcm3Decoder;
use rtklib2::spp::{Spp, SppOptions};

/// One epoch of observations, with the bytes of the correction stream up to it.
fn solve(
    spp: &mut Spp,
    decoder: &mut Rtcm3Decoder,
    nav: &mut Navigation,
    bytes: &[u8],
    epoch: &ObsEpoch,
) {
    let mut events = Vec::new();
    decoder.push_bytes(bytes, &mut events);
    for event in &events {
        if let RawEvent::Corrections(message) = event {
            message.apply(nav.corrections_mut());
        }
    }
    if let Ok(solution) = spp.solve(epoch, nav) {
        println!("{:?}", solution.position);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = SppOptions::default();
    options.ephemeris = EphemerisSource::CorrectedAntenna;
    let mut spp = Spp::new(options);
    let mut nav = read_nav_file("base.nav")?;
    let epochs = read_obs_file("rover.obs")?.epochs;
    let mut decoder = Rtcm3Decoder::new();
    if let Some(first) = epochs.first() {
        decoder.set_time(first.time);
    }
    for epoch in &epochs {
        // Put the bytes of your stream up to this epoch here.
        let bytes: &[u8] = &[];
        solve(&mut spp, &mut decoder, &mut nav, bytes, epoch);
    }
    Ok(())
}
```

- `RtkOptions` has the same field, and `OptionSet` sets it from `pos1-sateph`
  `brdc+ssrapc` and `brdc+ssrcom`. Rover and base use the same store.
- The navigation data holds the broadcast records as before. A correction names one of
  them by its issue number.
- A satellite without a usable orbit and clock correction, or without that record, is left
  out. See [corrections of orbit and clock](differences.md#corrections-of-orbit-and-clock)
  for the limits.
- The store holds one state. For a run over a file, put in the messages of each epoch
  before you solve it. `rtklib2::post::process` takes one state for the whole run, and the
  command `rnx2rtkp`, the sessions of live positioning and `LiveNavigation` take no
  corrections.

## What the libraries read and write

Antenna files: read ANTEX (`.atx`) and NGS files for receiver antennas, and the satellite
antennas of an ANTEX file. Values that depend on the azimuth are not read.

RINEX files:

- Read RINEX 2.00 to 2.99 and 3.00 to 3.05 observation and navigation files.
- Write observation and navigation files for versions 2.10 to 2.12 and 3.00 to 3.05.
  This depends on the constellation and the file kind. RINEX 2 has one navigation file
  for each system: GPS, GLONASS, SBAS, and Galileo from 2.12; its QZSS, BeiDou and NavIC
  files stay empty. RINEX 3 has a mixed file and one file for each system.

Positioning:

- Single point position from code, with optional RAIM checks, and velocity from Doppler.
  The checks against RTKLIB-EX cover GPS, GLONASS, Galileo, BeiDou and QZSS. SBAS type 9
  broadcast records can supply the positions of SBAS satellites. SBAS corrections are
  not applied.
- Relative positioning with a fixed base: static, kinematic, static start, DGPS with code
  only, or a check against a known rover position, on one to four frequencies, over stored
  epochs forward, backward or combined. An integer ambiguity search in each epoch,
  continuous, instantaneous or fix-and-hold (the default), can fix the solution. Options
  include base interpolation, cycle slip checks, a baseline length constraint, an
  estimated ionosphere or the ionosphere-free combination, and a troposphere model or
  estimation with gradients.

Receiver data:

- Observation and navigation input from UBX covers RXM-RAWX, RXM-RAW, RXM-SFRBX,
  RXM-SFRB, NAV-SOL, NAV-TIMEGPS and TIM-TM2. The module `rtklib2::ubx` also decodes
  other messages, among them NAV-PVT, NAV-HPPOSLLH, NAV-DOP, NAV-SAT, NAV-SIG, NAV-SVIN,
  MON-VER, MON-RF, CFG-VALGET answers and ACK. Navigation messages cover GPS and QZSS
  LNAV, GLONASS, Galileo I/NAV, BeiDou D1 and D2, and SBAS type 9. Galileo F/NAV comes
  through RTCM 1045, not through UBX.
- RTCM 3 decoding and encoding cover different message sets.

| Data | Decode | Encode |
| --- | --- | --- |
| Station | 1005, 1006, 1007, 1008, 1033, 1230 | Same six messages |
| Ephemeris | 1019, 1020, 1042, 1044, 1045, 1046 | Same six messages |
| Legacy observations | Measurements from 1002, 1004, 1010, 1012 | 1001 to 1004 for GPS and SBAS, 1009 to 1012 for GLONASS |
| MSM observations | MSM4 to MSM7 for GPS, GLONASS, Galileo, SBAS, QZSS, BeiDou, NavIC | MSM1 to MSM7 for GPS, GLONASS, Galileo, QZSS, BeiDou |
| State space corrections | 1057 to 1068, 1240 to 1270, 4076 | None |

Messages 1001, 1003, 1009, 1011 and MSM1 to MSM3 are read for their headers only. Such a
message can finish an epoch without adding measurements. The encoder has 55 message
numbers. That count does not mean that all these messages can be decoded.

Other protocol parts: NMEA sentences RMC, GGA, GST, GSA and GSV (`rtklib2::nmea`), time
tag files (`rtklib2::timetag`), path keywords (`rtklib2::keywords::replace_keywords`) and
receiver command files (`rtklib2::stream::command`). A GGA sentence whose
`geoid_separation` is `None` takes it from the built-in geoid model, so its altitude is
above the geoid; `Some(x)` gives an own separation.

`rtklib2::geoid::geoid_height` gives the height of the geoid above the ellipsoid from the
built-in model, EGM96 on a grid of 1 degree. There are no other models and no model files.

Earth rotation and tide files: `rtklib2::erp::read_erp` reads IGS ERP files (version 2) and
`rtklib2::blq::find_ocean_loading` the ocean tide loading values of one station from a BLQ
file. The library writes neither. See [Earth rotation, sun and moon](#earth-rotation-sun-and-moon)
and [Tides](#tides).

### NMEA output

`PosOptions::form` `PosForm::Nmea` makes `PosWriter` write sentences and no header.
`PosWriter::write` writes RMC, GGA and GST of a solution, at the interval
`PosOptions::nmea_interval` (s; 0 every solution, below 0 none).
`PosWriter::write_satellites` writes GSA and GSV of its satellites, at
`PosOptions::nmea_satellite_interval`; GSA names at most 12 satellites of each group of
systems, as RTKLIB-EX does. The course of RMC below 1 m/s is that of the last faster
solution of the writer.

Solution files:

- Write the `.pos` text of RTKLIB with `rtklib2::pos::PosWriter`: latitude and longitude
  in degrees or degrees-minutes-seconds, XYZ, or east, north and up from a base station;
  GPST, UTC or JST; week or date and time; 0 to 20 decimals; any separator; the header on
  or off; velocity columns (with east, north and up they are in the frame of the base
  station, where RTKLIB-EX writes their names and no numbers); a limit of the standard
  deviation, above which a solution gives no line.
- Read a `.pos` file record by record with `rtklib2::pos::PosReader`: latitude, longitude
  and height, XYZ, or east, north and up from a base station, with velocity columns, in
  GPST, UTC or JST. GSI daily coordinate files are read too; their time of day minus 12
  hours is taken as GPS time, as RTKLIB-EX does, and only made-up lines check this form.
  NMEA sentences and solution status lines give an error.

`PosWriter::new` gives the default form of `rnx2rtkp`. `PosWriter::with_options` takes
`PosOptions` for the others. `PosOptions::height` chooses heights above the ellipsoid or
above the geoid, as `out-height` does. A baseline needs the base station; an error tells
when it is missing. A separator that holds a digit, a sign, a point, `/`, `:`, a letter or
a line end can give a file that no reader can read back.

This program writes an XYZ file and a file of east, north and up from a base station.

```rust
use rtklib2::coord::EcefPosition;
use rtklib2::pos::{PosForm, PosOptions, PosWriter};

fn main() -> Result<(), rtklib2::FormatsError> {
    let base = EcefPosition::from_raw([-3_978_242.4, 3_382_841.2, 3_649_902.8]);
    for form in [PosForm::Ecef, PosForm::Baseline] {
        let mut options = PosOptions::default();
        options.form = form;
        options.base = Some(base);
        let writer = PosWriter::with_options(Vec::new(), None, &options)?;
        print!("{}", String::from_utf8_lossy(&writer.into_inner()));
    }
    Ok(())
}
```

This program prints the status and the position of each record.

```rust
use rtklib2::pos::PosReader;

fn main() -> Result<(), rtklib2::FormatsError> {
    for record in PosReader::open("rover.pos")? {
        let record = record?;
        println!("{:?} {:?}", record.status(), record.position);
    }
    Ok(())
}
```

The memory does not grow with the file. `?` stops at the first line that cannot be read;
use `filter_map` to skip such lines.

## Convert receiver logs

`rtklib2::convert::scan::scan` reads the inputs and collects the header values.
`rtklib2::convert::write::write_rinex` then writes the records. This is the two pass
method of the command `convbin`. The inputs are repeatable: both passes read them. The
library opens no receiver. See [convbin](convbin.md) for the program.

To turn a log into RINEX files, use `rtklib2::stream::rinex_files`. It gives the default
file names, opens the files and writes them as the command does; see
[the module](../crates/rtklib2-stream/src/rinex_files.rs).

## Streams and the stream server

`rtklib2::stream` reads and writes byte streams: serial ports, files, standard input and
output, TCP, UDP and NTRIP. Parse a stream path with
`rtklib2::stream::path::parse_stream`. `rtklib2::stream::server::StreamServer` relays
one input to up to four outputs. Each output can convert UBX or RTCM 3 to RTCM 3 with
its own message list and station data. See [str2str](str2str.md) for the program and for
the rules about queues, stop and file names, which hold for the library server too.

## Live single point positioning

`rtklib2::stream::session::UbxSppSession` takes u-blox bytes and computes live single
point positions. It keeps a bounded navigation history for each satellite. When required
history is missing, when storage is full and nothing can be removed safely, or when the
live input is invalid, the calculation stops with a visible reason. Read
`UbxSppSession::stopped`, and start a fresh `UbxSppSession` to go on. Ordinary
positioning errors are separate from this stop.

`UbxSppSession::set_options` changes the options of a running session. The navigation data
stays, and the next epoch starts from no position. A stopped session stays stopped.

## Live RTK positioning

`rtklib2::stream::rtk_session::RtkSession` takes the data of a rover and of a base as they
come and gives one RTK result for each rover epoch. It opens nothing: the caller reads the
two inputs.

- In: u-blox bytes, frames or decoded events of the rover, and RTCM 3 bytes, frames or
  decoded events of the base.
- Out: events. The main one has the time of the rover epoch, the solution or the reason
  why there is none, and the time of the base epoch that was used.
- Order: push the base data first. A rover epoch uses the last complete base epoch that
  was pushed before it.
- Base position: from the station messages 1005 and 1006, or a fixed position from
  `RtkSessionOptions::base_position`. The antenna height of message 1006 is not added.
- Time: base observations need the time of a rover epoch, or a time from
  `RtkSession::set_base_time`. When this time jumps by more than half a day, or the base
  is silent for more than half a day, the session starts a new RTCM decoder, and the
  filter starts again with the first base epoch of the new decoder. Base data as decoded
  events do not start the filter again.
- `clear_base` drops all data of the base, for a change of the base station. The filter
  starts again.
- The navigation history is that of the live single point session. After a stop, which
  `stopped` shows, start a fresh session.
- Do not run the base for hours without rover epochs, or make a new session: the records
  of the base alone can fill the history.

The session says nothing about accuracy. See [limits and differences](differences.md).

## Read an option file

`rtklib2::options` reads and writes the option files (`.conf`) of RTKLIB. The set keeps
all 128 keys under their RTKLIB names, also the keys that this library does not use.
A value keeps the unit of the file: `pos1-elmask` is in degrees, while `elevation_mask`
of the engine options is in radians.

```rust
use rtklib2::options::read_options_file;
use std::fs::File;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut set, notes) = read_options_file("survey.conf")?;
    for note in &notes {
        eprintln!("survey.conf: {note}");
    }
    if let Some(mask) = set.get("pos1-elmask") {
        println!("elevation mask: {mask} deg");
    }
    set.set("pos1-elmask", "10")?;
    set.write(File::create("again.conf")?, "my program")?;
    Ok(())
}
```

The set also gives the options of the positioning engines. `post_options` gives the
engine of `pos1-posmode` with its options and the direction of `pos1-soltype`, for
`rtklib2::post::process`. `rtk_options` and `spp_options` give the options of one engine.
`pos_options` gives the options of `PosWriter` from the `out-` keys, and `writes_header`
says whether the file has a header. With the options comes the list of the values that the
library cannot do. Look at it: a run with the options alone does not do what such a value
asks.

```rust
use rtklib2::options::read_options_file;
use rtklib2::pos::{PosHeader, PosWriter};
use rtklib2::post::{PostInput, process};
use rtklib2::rinex::{read_nav_file, read_obs_file};
use std::fs::File;
use std::ops::ControlFlow;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (set, _notes) = read_options_file("survey.conf")?;
    let unsupported = set.unsupported();
    for option in &unsupported {
        eprintln!("survey.conf: not supported: {option}");
    }
    if !unsupported.is_empty() {
        return Err("the run would not do what the file asks".into());
    }

    // A relative run: rover, base and navigation file, and the position of the base.
    let rover = read_obs_file("rover.obs")?.epochs;
    let base = read_obs_file("base.obs")?.epochs;
    let navigation = read_nav_file("base.nav")?;
    let base_position = set.base_position().ok_or("no base position")?;
    let input = PostInput::relative(&rover, &base, base_position, &navigation);
    let (options, _) = set.post_options();
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(()))?;

    let (mut solution_options, _) = set.pos_options();
    solution_options.base = Some(base_position);
    if set.writes_option_lines() {
        solution_options.option_lines = set.option_lines(None);
    }
    let (first, last) = rover.first().zip(rover.last()).ok_or("no rover epoch")?;
    let header = set.writes_header().then(|| PosHeader {
        program: "my program".to_owned(),
        inputs: vec!["rover.obs".into(), "base.obs".into(), "base.nav".into()],
        first_epoch: first.time,
        last_epoch: last.time,
    });
    let file = File::create("survey.pos")?;
    let mut writer = PosWriter::with_options(file, header.as_ref(), &solution_options)?;
    for solution in &result.solutions {
        writer.write(solution)?;
    }
    Ok(())
}
```

- A key that the file does not have counts with its RTKLIB default. So a file without
  `pos2-armode` or `pos2-gloarmode` asks for `fix-and-hold`.
- `pos1-navsys` 0 gives an empty list of systems, and a run then has no solution. The
  program `rnx2rtkp` takes GPS, GLONASS, Galileo and BeiDou in its place.
- `unsupported` is the list of a whole file: that of `post_options` and that of
  `pos_options`.
- `pos_options` leaves the base station and the option lines empty: the program sets
  them. With `out-outopt` `on` (`writes_option_lines`), `option_lines` gives the lines
  of the processing options of RTKLIB; it takes the two antenna set-ups of
  `rtk_options_with_antennas`, or `None` when no antenna type is named. The lines say
  what the set holds, also a value that the engines cannot do.
- A file of east, north and up needs the base station. RTKLIB writes the `ref pos`
  line for relative runs with a fixed base only, so leave the base empty for a single
  point file.
- What is in the list is under [option values that are not
  supported](#option-values-that-are-not-supported).
- Notes: the reader takes a value as RTKLIB-EX takes it. Where it guesses or ignores
  something, it gives a note with the line number. Only a file that cannot be read is an
  error. A note never holds the value of an unknown key: an option file can hold
  passwords.
- `set` is stricter than the reader: it takes the whole key and an exact value only.
- Writing: all 128 keys are written, in the order of RTKLIB-EX. This library reads the
  file back into the same set. RTKLIB-EX reads at most 2047 bytes of a line and shorter
  texts; the documentation of `OptionSet::write` names the limits.
- Differences: see [option files](differences.md#option-files) and the
  [fixed C defects](fixed-c-defects.md#option-files).

### Write the options of a program as a file

`set_rtk_options` and `set_spp_options` put the options of an engine into a set, and
`set_base_position` the position of the base. `write` then makes an option file.

```rust
use rtklib2::coord::EcefPosition;
use rtklib2::options::OptionSet;
use rtklib2::rtk::RtkOptions;
use std::fs::File;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut options = RtkOptions::default();
    options.elevation_mask = 10.0_f64.to_radians();
    let base = EcefPosition::try_new(-3_978_242.437, 3_382_841.172, 3_649_902.767)?;

    let mut set = OptionSet::default();
    set.set_rtk_options(&options);
    set.set_base_position(&base);
    set.write(File::create("survey.conf")?, "my program")?;
    Ok(())
}
```

- Start from a set that you read to keep the other keys of a file. The keys that the
  engine options do not have, such as those of the solution file, stay as they are.
- There is no method that takes `PosOptions` back into a set. Set those keys with `set`,
  for example `set("out-solformat", "xyz")`.
- A key with no field that decides what an engine can do is set to what the engine
  does: for example `pos1-soltype` `forward` and empty antenna types (a file cannot hold
  phase centers; the antenna deltas are written). Change
  `pos1-soltype` with `set` for a backward or combined run.
- `set_spp_options` sets `pos1-posmode` to `single`.
- The way back keeps what the engines do, not each detail of the values; the
  documentation of `OptionSet::set_rtk_options` names the limits.

### Option values that are not supported

The set keeps every value. The engines and the position writer cannot do the values
below; the methods that give options list them.

- `pos1-posmode`: `movingbase` and the three PPP modes (`rtk_options` also `single`).
- `pos1-soltype`, for `rtk_options` only: `backward`, `combined` and
  `combined-nophasereset`, because the engine alone runs forward. `post_options` takes each
  of them.
- Antenna types (`ant1-anttype`, `ant2-anttype`) for `rtk_options` and `post_options`: a
  type needs an antenna file. `rtk_options_with_antennas` takes it; the antenna deltas and
  `pos1-posopt2` are in the options of each method.
- A base position from RTCM (`ant2-postype` `rtcm`), and in the mode `fixed` a rover
  position from it (`ant1-postype`). For the engine alone (`rtk_options`), each of these
  keys but `llh` and `xyz`: it takes no position from data.
- SBAS corrections (`pos1-sateph`), receiver
  options (`misc-rnxopt1`, `misc-rnxopt2`) and code bias files (`file-dcbfile`). The
  engine options take `pos1-sateph` `precise` and the two values for SSR corrections; the
  list of `unsupported` names them too, because the programs read no precise products and
  no corrections.
- For the single point solution: an ionosphere other than `brdc` and `qzs-brdc`, and
  the troposphere `off` and `sbas`.
- A latitude or longitude out of range in a position, and a negative count.
- Keys of the solution file: where the file has heights above the geoid (`out-height`
  `geodetic`, or `out-solformat` `nmea`), every `out-geoid` but `internal`, because only the
  built-in geoid model is there. `pos_options` and `unsupported` list them.

The list does not name `out-outstat`, and no method takes it into options. A program that
wants a status file reads the key with `get` and writes the file with
`rtklib2::status::StatusWriter` (see [solution status files](#solution-status-files)).
The command `rtklib2 rnx2rtkp` reads the key; its option `-y` sets it.

Nor does the list name `out-outopt`: `pos_options` leaves the lines of the processing
options out. When `writes_option_lines` is true, put `option_lines` into
`PosOptions::option_lines`.

## Choose weights and satellites

The single point solution and the RTK engine weight each pseudorange with error terms.
Both can also leave satellites out by their signal strength (C/N0) or by their id, and can
force satellites in. The defaults are those of RTKLIB-EX. The signal strength weight, the
receiver error term, the SNR mask and both satellite lists are off.

| RTKLIB-EX option | `SppOptions` | `RtkOptions` | Unit | Default |
| --- | --- | --- | --- | --- |
| `stats-errphase` | `phase_error` | `phase_error` | m | 0.003 |
| `stats-errphaseel` | `phase_error_elevation` | `phase_error_elevation` | m | 0.003 |
| `stats-eratio1` | `error_ratio` | `error_ratio[0]` | none | 300 |
| `stats-snrmax` | `snr_max` | `snr_max` | dB-Hz | 52 |
| `stats-errsnr` | `snr_error` | `snr_error` | m | 0 (off) |
| `stats-errrcv` | `receiver_error` | `receiver_error` | none | 0 (off) |
| `pos1-snrmask_r` | `snr_mask` is `Some` | `snr_mask_rover` | none | off |
| `pos1-snrmask_b` | no field | `snr_mask_base` | none | off |
| `pos1-snrmask_L1` to `_L6` | `snr_mask` (only `_L1` used) | `snr_mask` | dB-Hz | all 0 |
| `pos1-exclsats` (ids) | `excluded_satellites` | `excluded_satellites` | none | empty |
| `pos1-exclsats` (ids with `+`) | `included_satellites` | `included_satellites` | none | empty |
| `stats-errdoppler` | `doppler_error` | `doppler_error` | Hz | 1 |
| `pos1-ionoopt` | `ionosphere` (`qzs-brdc` is `BroadcastQzss`) | no field | none | `Broadcast` (`brdc`) |

The Doppler error weights the velocity estimate. The RTK engine uses it for the single
point position of the rover. With 0 or below each range rate has the same deviation,
1 m/s. With `BroadcastQzss` the single point solution takes the ionosphere values that
QZSS sends; without QZSS values the ionosphere delay counts as 0.

The RTK engine uses the weight, the receiver error term, the mask of the rover and both
lists also for the single point position of the rover. It has one mask table for both
receivers, with a switch for each. A frequency below the mask gives no residual, and the
other frequencies of the satellite stay. With the ionosphere-free combination a masked
frequency of the combination removes the satellite. Set the same fields of `RtkOptions` as
of `SppOptions` in the next example, and set `snr_mask_rover` or `snr_mask_base` for the
mask.

To turn the signal strength weight on, set `snr_error` above 0. The next example does
that, sets a mask of 35 dB-Hz on the first frequency, leaves E33 out and forces E14 in:

```rust
use rtklib2::sat::Satellite;
use rtklib2::spp::{SnrMask, SppOptions};

let mut options = SppOptions::default();
// Weight by signal strength: a weak signal gets a larger variance.
options.snr_error = 0.003;
// SNR mask: at every elevation at least 35 dB-Hz on the first frequency.
let mut levels = [[0.0; 9]; 4];
levels[0] = [35.0; 9];
options.snr_mask = Some(SnrMask::try_new(levels)?);
// Leave E33 out, and use E14 although its ephemeris says that it is not healthy.
options.excluded_satellites = vec!["E33".parse::<Satellite>()?];
options.included_satellites = vec!["E14".parse::<Satellite>()?];
```

With the weight on or a mask above 0, a record without a signal strength counts as 0
dB-Hz: it gets a large variance, and a level above 0 rejects it. A satellite in both lists
is excluded. A forced satellite skips only the health and variance tests: the elevation
mask, the SNR mask and a missing ephemeris still remove it.

The receiver error term adds the square of `receiver_error` times the standard deviation
of the record: `SignalObs::pseudorange_std` in m, and for the phase of the RTK engine also
`SignalObs::phase_std` in cycles times 0.2. The RTK engine reads the record of the rover
only. A record without a deviation gets no term. A file holds real deviations when its
writer put them in the digit after a value, as RTKLIB-EX `convbin` does with the option
`-RCVSTDS`. Ordinary RINEX files hold the signal strength indicator there, and the reader
reads it as a deviation (a digit 7 after a pseudorange gives 40.96 m), so leave the factor
at 0 for them.

## Changes in version 0.3.0

These notes are for code that used version 0.2.0. No public item is removed or renamed.

### Code and results that change

- `rtklib2::nmea::gga` with `geoid_separation: None` takes the separation from the
  built-in geoid model. The altitude is then above the geoid. Version 0.2.0 wrote the
  height above the ellipsoid and a separation of 0. `Some(0.0)` gives these numbers, and
  `Some(x)` your own separation. `StreamServer` writes its GGA sentence with `None`.
- The seventh decimal of the minutes in a GGA sentence can differ by one. It is now
  rounded as in RTKLIB-EX.
- `OptionSet` gives engine and writer options for `pos1-posmode` `dgps` and `fixed`,
  `out-solformat` `nmea` and `out-height` `geodetic`. They are no longer in the lists of
  unsupported options. Code that ignored these lists gets other results with such a file.
  `out-nmeaintv1` and `out-nmeaintv2` now set the intervals of NMEA output. New in the
  lists: `out-geoid` other than `internal` when the file has heights above the geoid, and
  `ant1-postype` `rtcm` in the mode `fixed` (for `rtk_options` each value but `llh` and
  `xyz`).
- `SolutionStatus::Dgps` is also the status of the solutions of the mode `RtkMode::Dgps`;
  with `output_single` a solution can be `Single`.

### New parts

- `rtklib2::stream::rtk_session` computes live RTK from a rover and a base: `RtkSession`
  with `RtkSessionOptions`, `BasePosition`, `NavigationSource`, `RtkSessionEvent` and
  `RtkSessionStats`. See [Live RTK positioning](#live-rtk-positioning).
- `RtkMode::Dgps` and `RtkMode::Fixed`, with the field `RtkOptions::rover_position`. See
  [Modes `Dgps` and `Fixed`](#modes-dgps-and-fixed).
  `rtklib2::stream::post_files::rover_position` finds the rover position over files, and
  `PostError::NoRoverSinglePoint` says that the data give none.
- `rtklib2::nmea` writes RMC (`RmcWriter`, and `rmc_empty` for no solution), GST (`gst`),
  GSA (`gsa`) and GSV (`gsv`, both from `NmeaSatellite`). `GgaFix::from_solution` makes
  the input of `gga` from a solution.
- `PosForm::Nmea` writes a solution file of NMEA sentences, at the intervals
  `PosOptions::nmea_interval` and `nmea_satellite_interval`. `PosWriter::write_satellites`
  writes GSA and GSV. `PosWriter::course` and `set_course` carry the course of RMC from
  one writer to the next. See [NMEA output](#nmea-output).
- `rtklib2::geoid::geoid_height` gives the height of the geoid above the ellipsoid, and
  `PosOptions::height` with `PosHeight::Geodetic` writes heights above the geoid.
- `rtklib2::ubx::cfg::keys::NAVSPG_CONSTR_DGNSSTO` names the receiver setting for the
  greatest age of corrections. It is not in the list `ALL`.

## Changes in version 0.2.0

These notes are for code that used version 0.1.1.

### Code and results that change

- `RtkOptions::default()` now searches and holds the integers, as RTKLIB-EX does
  (`AmbiguityMode::FixAndHold`, `GlonassAmbiguity::FixAndHold`). A fixed epoch is `Fix`,
  no longer `Float`: code that takes only `Float` must take `Fix` too. A fixed solution is
  no proof of right integers. To keep every solution float, set `ambiguity.mode` to
  `AmbiguityMode::Off`.
- `Rtk` computes the covariance after a measurement update in another form (KD-RK18 in
  the [list of fixed defects](fixed-c-defects.md)). With dynamics on (the default) and
  long epochs, positions and deviations change, and float RTK of 0.1.0 and 0.1.1 can give
  wrong positions from 15 s between the epochs on. In the stored runs of one direction
  without dynamics, deviations change by at most 0.006 m. A matrix that is not positive
  definite gives `Error::SingularMatrix`.
- The field `RtkOptions::acceleration_variance_limit` is now `position_variance_limit`,
  with the same default. It also limits the integer search.
- `SignalObs` has the two new public fields `pseudorange_std` and `phase_std`. A full
  literal or a full pattern of `SignalObs` does not compile. End a literal with
  `..SignalObs::new(code)`, and a pattern with `..`.
- A `SignalObs` that the RINEX reader gives can hold deviations, from the digit after a
  pseudorange or phase value. A comparison with `==` against a record of a receiver
  decoder can then be false where it was true before. RINEX names that digit the signal
  strength indicator, and ordinary files hold that indicator there. RTKLIB-EX reads it as
  a deviation, and so does rtklib2: a digit 7 after a pseudorange gives 40.96 m. The
  column holds real deviations in files that RTKLIB-EX `convbin` writes with the option
  `-RCVSTDS`.
- `RinexObs` has the new public field `station` (`ObsStation`: antenna type and antenna
  delta of the header, marker name and approximate position) and the new field `marks`
  (the times of epoch flag 5). A comparison of two `RinexObs` with `==` compares them too.
- `Navigation` keeps the ionosphere values of QZSS (`qzss_klobuchar`), and a comparison of
  two `Navigation` with `==` compares them too. A value in a `QZSA` or `QZSB` header line
  that does not parse gives `Error::Header`; the reader ignored these lines before.
- The RINEX reader drops the last epoch of an observation file that is cut inside the
  record of its last satellite (KD-PP17 in the [list of fixed
  defects](fixed-c-defects.md)); version 0.1.1 kept it.
- `Rtk` with a non-default `phase_error`, `phase_error_elevation`, `error_ratio[0]`,
  `snr_max` or `snr_error` uses these values in its single point position too. With the
  default values of these options this changes nothing.

### New parts

- `rtklib2::post` runs an engine over all epochs that are in memory (RTK forward,
  backward or combined, single point forward). `post::mean_position` gives the mean single
  point position of a receiver, and `RtkOptions::single_point_options` the single point
  options of a run. `rtklib2::lambda` solves integer least squares for ambiguities.
- `Rtk` searches integer ambiguities and has the mode `RtkMode::StaticStart`;
  `Rtk::ambiguity_attempts` gives each search: see [Fixed ambiguities](#fixed-ambiguities).
- `SppOptions` and `RtkOptions` have new fields for weights, a signal strength mask and
  satellite lists: see [Choose weights and satellites](#choose-weights-and-satellites).
- `rtklib2::antenna` corrects ranges for a receiver antenna, and `rtklib2::antex` reads
  antenna calibration files (ANTEX and NGS). The RTK engine uses them through the new
  fields `antenna_rover`, `antenna_base` and `antenna_variation` of `RtkOptions`; results
  change only when they are set. `AntennaFile::find` gives the entry of an antenna type and
  radome, and `set_up_antenna` gives the antenna of one receiver from a name, a delta, the
  header of the observation file and an antenna file. The name `*` takes the type and the
  delta of the header. When no entry fits there is only the delta, and `matched` is
  `None`. An entry of another antenna type is never taken (KD-AN1 in the [list of fixed
  defects](fixed-c-defects.md)).
- `rtklib2::options` reads and writes option files of RTKLIB, gives the options of the
  engines and of the position writer from them and writes engine options back into them.
  `OptionSet::rtk_options_with_antennas` gives the engine options with both antennas set
  up. `OptionSet::option_lines` gives the lines of the processing options for
  `PosOptions::option_lines`; with `out-outopt` `on`, look at
  `OptionSet::writes_option_lines` and set the lines yourself.
- `rtklib2::status` writes the solution status file of an RTK run or a single point run,
  and `rtklib2::station` finds the position of a station in a station position file or a
  SINEX file.
- `rtklib2::stream::post_files` runs post-processing over files and writes the `.pos`
  file, the status file and the events file of time marks. It takes names with `*` and
  keywords, lists of stations and sessions (`plan`, `run_all`).
  `rtklib2::stream::patterns` lists the files of a name with `*`, and
  `rtklib2::stream::rinex_files` holds the output files of a conversion to RINEX.
- `rtklib2::ubx::nav_svin` decodes UBX-NAV-SVIN.
- `PosWriter::with_options` writes the further forms of a solution file from `PosOptions`,
  and `PosWriter::write_mark` writes the line of a time mark. `PosWriter::leaves_out` says
  whether a solution gets no line. `PosWriter::new` writes the same text as before.
- `rtklib2::pos::PosReader` reads `.pos` files.
- `rinex::read_obs_with` reads an observation file with a time span, a step or only the
  signals of the engines, `join_obs` joins the files of one receiver, and
  `rinex::read_file_type` gives the kind of a RINEX file.
- `UbxSppSession::set_options` changes the options of a running session.
- `Spp::solve_with_satellites` gives the satellites of an epoch with its solution, and
  `Rtk::processed_time` the time of the last epoch that the engine took up.

## Changes for code written against source before version 0.1.0

These changes break code that used the old names. There are no compatibility aliases.

- The method `first_pseudorange` of `SatObs` is removed. Use
  `SatObs::transmission_pseudorange`. It chooses the first available pseudorange in
  slots 0 to 3, with the code selection that you give. Extra source slots do not fill a
  missing primary positioning slot, unless you ask for the raw best code explicitly.
- Selected public coordinate fields use the types `Geodetic`, `EcefPosition`,
  `EcefVector` and `EnuVector` of `rtklib2::coord`. Use the checked constructors or
  `from_raw`, and use explicit array access when you need it. Geodetic angles are
  radians. Height and ECEF positions are metres. Vector units follow the function that
  gave the vector. The types carry no datum and no reference epoch. Transform functions
  do not check raw inputs.
- `rtklib2::time::CalendarFields` separates raw transfer from checked dates and clock
  fields. The checked constructor accepts real dates from 1970 to 2099 and a finite
  second with `0 <= second < 60`. Raw algorithms and display functions can give values
  outside these ranges. The type carries no time scale, so conversions stay explicit.

See [limits and differences](differences.md) for what the library does not do and for
the deliberate differences from RTKLIB-EX. See [fixed defects of C](fixed-c-defects.md)
for the defects of the C code that are fixed.
