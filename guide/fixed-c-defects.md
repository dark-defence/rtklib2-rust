# Defects of the C code that rtklib2 fixes

This guide is for version 0.3.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [rnx2rtkp](rnx2rtkp.md),
[str2str](str2str.md), [GUI](gui.md),
[limits and differences from RTKLIB-EX](differences.md).

This page lists the defects of the C reference that rtklib2 fixes. The reference is
RTKLIB-EX 2.5.1 at commit `62d4677ed8425a4e2748c6d390b500d1afb493fc` of
<https://github.com/rtklibexplorer/RTKLIB>. All C places below are files of that commit,
given with the function and the lines. The fixes are always on. No option restores the
behavior of C.

A case is listed here when the C source shows one of these kinds of defect:

- undefined behaviour, crash or hang;
- data loss or damage of a file;
- output that breaks the cited standard or the rule of the format;
- a printed value that cannot exist (for example second 60 or minute 60);
- a field read from or written to the wrong place;
- a value computed from the wrong input;
- a computation that loses its result by rounding.

Every other difference, and every limit, is in [limits and differences](differences.md).
That page also names the behaviors of C that rtklib2 keeps on purpose.

How to read a row: "Defined in" names the public item of the Rust documentation that
holds the label, or the source file of a private module, or the program. The text of the
row is complete on its own. Unless a row says so, it makes no claim that the case
happens in real data. A row says when a stored run of the tests reaches the case.

Areas of this page, in order: Time and coordinates (1); Earth rotation and ocean loading
(8); Precise point positioning (2); Navigation data (3); Precise orbits and clocks (8);
RTK (24);
Post-processing (9); Solution and text formats (26); Option files (6); RINEX (12);
RTCM 3 (17); UBX (11); Converter (5); Streams and stream server (9); NTRIP (5);
Programs (8).

## Time and coordinates

### KD-TX1

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_core::time::Time::to_calendar_for_text` (file
  `crates/rtklib2-core/src/time.rs`).
- C place: `src/rtkcmn.c`: function `time2epoch`, lines 1651-1657; function `time2str`,
  line 2005; function `time2epoch_n`, line 1663.
- C place: `src/rinex.c`: function `outrnxobsh`, lines 2339-2345; function `outrnxnavb`,
  lines 2794-2810; function `outrnxgnavb`, lines 2954-2964; function `outrinexevent`,
  line 2449.
- C does: C prints the second of a time with `printf`, which rounds, so a second of 59.5
  or more can print as `60`. The carry of `time2str` misses a fraction that `printf`
  rounds up. The time lines of the RINEX files have no carry.
- rtklib2 does: Rounds first and carries then, so a printed second is always below 60.
- Effect: A printed time never has second 60.

## Earth rotation and ocean loading

### KD-EO1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::earth` (file `crates/rtklib2-core/src/earth.rs`).
- C place: `src/rtkcmn.c`: function `eci2ecef`, lines 2400-2401 and 2410-2415.
- C does: The function keeps the last matrix and gives it again when the time differs by
  less than 10 ms, also when the Earth rotation values differ. A first call within 10 ms
  of 1970 gives a matrix of zeros. PPP calls the function with values of zero for the
  eclipse test and with the real values for the tides at the same time (`src/ppp.c`, lines
  1246-1252), so the tides get the matrix of the values of zero when the eclipse option is
  on.
- rtklib2 does: Computes the matrix on each call.
- Effect: Measured with `igs17127.erp` over 144 hours at 45 N 10 E: C has matrix elements
  wrong by up to 2.4e-5 and a solid earth tide wrong by up to 6.7e-6 m.

### KD-EO2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::earth` (file `crates/rtklib2-core/src/earth.rs`).
- C place: `src/rtkcmn.c`: function `geterp`, lines 2913-2956.
- C does: UT1-UTC is interpolated across a leap second as if the step of 1 s were a slope.
  Extrapolation past a leap second misses the step.
- rtklib2 does: Moves each record that it uses to the leap second count of the asked time,
  and interpolates or extrapolates then. A record of the same count stays bit for bit.
- Effect: With records of -0.408 s on 2016-12-31 12:00 and +0.591 s on 2017-01-01 12:00,
  C gives -0.0084 s at 2016-12-31 21:36 (right: about -0.408 s) and 0.191 s at 2017-01-01
  02:24 (right: about 0.591 s). Only spans with a leap second differ.

### KD-EO3

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::earth` (file `crates/rtklib2-core/src/earth.rs`).
- C place: `src/rtkcmn.c`: function `readerp`, lines 2792-2905; function `geterp`, lines
  2913-2956.
- C does: Records stay in the order of the files. With several files whose names are not in
  the order of their dates, the range test and the search use wrong records, with no
  message.
- rtklib2 does: Sorts the records of the table by date.
- Effect: Such a set of files gives the values of the right records. Seen in made-up files
  only.

### KD-ER1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::erp` (file `crates/rtklib2-formats/src/erp.rs`).
- C place: `src/rtkcmn.c`: function `readerp`, lines 2832-2847 and 2888-2893.
- C does: The first line after the version line that holds one of 14 words is taken as the
  header, and `TAI` or `tai` anywhere in that line means that the file holds UT1-TAI.
- rtklib2 does: The last of the column names `UT1TAI`, `UT1-TAI`, `UT1_TAI`, `UT1UTC`,
  `UT1-UTC` and `UT1_UTC` (any case) between the version line and the first record decides.
  Without such a name the header line decides as in C.
- Effect: With the comment "This file contains daily values", C gives UT1-UTC 35.3469742 s
  for 0.3469742 s. With a line "SOURCE: Xpole,Ypole,LOD" before a UT1-TAI header, C gives
  -34.6548808 s for about 0.345 s. Seen in made-up files only.

### KD-OL1

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::blq` (file `crates/rtklib2-formats/src/blq.rs`).
- C place: `src/rtkcmn.c`: function `readblqrecord`, lines 2730-2745; function `readblq`,
  lines 2756-2785.
- C does: The record of a station is the next six lines with 11 numbers, also lines of the
  next station, and a short line is passed over, so the rows shift. A number with other
  characters after it and a value that is not finite are taken. A record that the end of
  the file cuts gives status 0, but the values that were read stay in the output, and
  `readotl` (`src/postpos.c`, lines 987-994) ignores the status. A line of more than 255
  bytes is read in pieces.
- rtklib2 does: A record is six lines of at least 11 finite whole numbers, with only blank
  and `$$` lines between them. Else it gives no value, and the line that broke it is tried
  as a station line. A Fortran `D` of an exponent is read. A line of more than 1,024 bytes
  is no row.
- Effect: A damaged record gives no value in place of values of the wrong rows. Seen in
  made-up files only.

### KD-TD1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::tides` (file `crates/rtklib2-core/src/tides.rs`).
- C place: `src/tides.c`: function `tidedisp`, lines 961-1010.
- C does: With the pole tide on and no ERP record, the pole coordinates are 0, and the
  pole tide is that of the distance from the secular pole to 0.
- rtklib2 does: Computes no pole tide without an ERP record.
- Effect: In 2026 the station of C is moved by up to 14 mm in height (at 45 degrees of
  latitude) with no record that says where the pole is. Seen in made-up files only.

### KD-TD2

- Kind: undefined result.
- Defined in: `rtklib2_core::tides` (file `crates/rtklib2-core/src/tides.rs`).
- C place: `src/tides.c`: functions `step2lon_`, `step2diu_`, `st1idiu_`, `st1isem_` and
  `st1l1_`, lines 32-290.
- C does: The sine and cosine of the longitude of a station are its coordinates divided by
  the cosine of the latitude. Exactly on the axis of the Earth that is 0 by 0, and the
  solid earth tide is not a number.
- rtklib2 does: Takes longitude 0 there.
- Effect: The value is that of a station 1 nm beside the axis. Seen with made-up positions
  only.

### KD-TD3

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::tides` (file `crates/rtklib2-core/src/tides.rs`).
- C place: `src/tides.c`: function `tdfrph`, lines 516-572.
- C does: The function keeps the arguments of the last time for each thread and takes them
  again for a time less than 1 ms away. A first call within 1 ms of 1970-01-01 finds the
  values of 0 that the program starts with.
- rtklib2 does: Computes the arguments for each call.
- Effect: At 1970 the ocean loading of C differs by millimetres. Elsewhere the difference
  is some nanometres. Seen with made-up times only.

## Precise point positioning

### KD-PV2

- Kind: an index of the wrong satellite.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: function `udiono_ppp`, line 695.
- C does: A satellite without an ionosphere state gets one only when an outage count is at
  most the gap (120 epochs), and reads the count of the satellite whose number is the place
  of the satellite in the list of the epoch. When that other satellite is not tracked, a
  satellite that rises after 120 epochs is not used.
- rtklib2 does: Gives a state to every satellite that has none; it does not test an outage
  there.
- Effect: PPP with the estimated ionosphere after the first 120 epochs. On 40 epochs of a
  stored station with a gap of 5 epochs, one satellite is used at 18 epochs in place of
  none.

### KD-PV4

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: function `udclk_ppp`, lines 628-631.
- C does: With precise products every receiver clock starts at the clock of GPS. Without a
  GPS satellite that is 0, so the clock of the other systems starts wrong by the whole
  receiver clock.
- rtklib2 does: Starts each clock with the offset of its system from the single point
  position, as with broadcast ephemeris.
- Effect: PPP with precise products. On a stored hour of one station, Galileo alone has a
  solution at 120 of 120 epochs; with the clock of GPS it has 76. A made-up station with a
  receiver clock of 3000 m has no solution at all with Galileo or GLONASS alone that way,
  and ends within 2 mm with the offset. Stored runs of GPS with other systems differ
  from those of RTKLIB-EX by up to 0.05 m. A run of GPS alone does not change.

### KD-PV6

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: function `udbias_ppp`, line 796.
- C does: With the ionosphere-free combination and 3 or more frequencies it looks for a
  cycle slip on the third frequency of every satellite, because it asks for the system of
  the satellite from a field that PPP never sets. The combination of GLONASS takes the
  second frequency.
- rtklib2 does: Looks at the frequency that the combination takes.
- Effect: PPP with 3 or more frequencies and GLONASS. A slip on G2 that only the loss of
  lock flag shows starts the phase bias again in the same epoch. No stored run has such a
  slip.

### KD-PV8

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: function `corr_meas`, line 427.
- C does: Tests the signal strength of every frequency of the ionosphere-free combination
  with the mask levels of the first frequency.
- rtklib2 does: Tests each frequency slot with the levels of that slot.
- Effect: PPP with a signal strength mask of the rover whose levels differ between the
  frequencies. A stored hour with levels of 40 and 20 dB-Hz reaches it.

### KD-PV5

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: function `ppp_res`, line 1072.
- C does: The residual of a code of the third frequency after the measurement update takes
  the code delay of before the update. A receiver delay of many metres then makes every
  such code an outlier.
- rtklib2 does: Takes the updated delay.
- Effect: PPP with 3 or more frequencies and an estimated or the broadcast ionosphere. On
  made-up data with a receiver delay of 30 m, RTKLIB-EX has no solution at any of 20
  epochs; rtklib2 has one at each. With small delays the printed code residual of the third
  frequency differs.

## Navigation data

### K2 (ephemeris)

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_core::ephemeris::Navigation::satellite_state` (file
  `crates/rtklib2-core/src/ephemeris.rs`).
- C place: `src/ephemeris.c`: function `satposs`, lines 833-837.
- C does: When the satellite clock bias from the position step is exactly 0.0, C
  recomputes the clock and writes the variance `STD_BRDCCLK^2` to the first element
  `var[0]` instead of the element of the satellite.
- rtklib2 does: Has no such branch, for any system.
- Effect: The variance of the first satellite of an epoch is not overwritten. The case
  needs a clock bias of exactly 0.0, for example an SBAS record with `af0` and `af1`
  both 0. A Kepler record with `a <= 0` also reaches the branch: C `eph2pos` writes a
  zero position and a zero clock for it (`src/ephemeris.c`, lines 232-235). rtklib2
  gives no position for that record. With precise products
  (`EphemerisSource::Precise`) C takes the broadcast clock, without the relativity
  term, when the products give no clock at the transmission time (the same lines);
  rtklib2 gives no state for that satellite. The case needs a clock before the time
  moves by that clock and none after it: at a limit of the clock records, or for a
  satellite that the clock files lack on one of their epochs or outside them while the
  orbit file has its clock.

### K13

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_core::spp` (file `crates/rtklib2-core/src/spp.rs`).
- C place: `src/pntpos.c`: function `rescode`, lines 300-305, 294; function `raim_fde`,
  lines 486-487, 523-528.
- C does: When a kept RAIM trial holds two records of one satellite, `rescode` never
  writes the slot of the second one, and C still copies that slot. The angles hold 0 or
  the value of an earlier trial, and `vsat` and `resp` hold an earlier value or memory
  that was never set.
- rtklib2 does: The second record gives `None`, `false` and 0.0.
- Effect: No read of memory that was never set. It needs two records of one satellite in
  an epoch.

### KD-RS6

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::ephemeris::Navigation::satellite_state_from` (file
  `crates/rtklib2-core/src/ephemeris/corrected.rs`).
- C place: `src/ephemeris.c`: function `seleph`, line 453; `src/rinex.c`: function
  `decode_eph`, line 1273; `src/rtcm3.c`: function `decode_type1042`, line 1515.
- C does: A correction of a BeiDou satellite names its broadcast record by a number, and
  C looks for it in the issue field of the records. A record decoded from RTCM 3 or from
  the D1 or D2 message holds `(toc / 720) mod 240` there, with `toc` in BeiDou time. A
  record of a RINEX navigation file holds AODE.
- rtklib2 does: Finds a BeiDou record by `(toc / 720) mod 240`, whatever its source.
- Effect: With a RINEX navigation file C uses no BeiDou satellite with corrections: in a
  stored run with made-up corrections 21.8 satellites on average against 35.3, and the
  height of the single point positions differs by up to 1.5 m (1.8 m in 3D) from that with
  the number. Records from a receiver or from RTCM 3 and other systems keep their results.
  A service with another rule for the number finds no record, as in C; no recording of a
  service was compared.

## Precise orbits and clocks

### KD-SP1

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::sp3` (file `crates/rtklib2-formats/src/sp3.rs`).
- C place: `src/preceph.c`: function `readsp3h`, lines 127 and 149-150; function `readsp3b`,
  lines 181 and 212.
- C does: The records of an epoch are read by their count: one line for each satellite of
  the header for the versions c and d, two lines for every other version. A file of
  version a with positions only, `EP` lines, a comment inside an epoch and a wrong count
  of the header make the reader take lines of the next epoch.
- rtklib2 does: Reads the records up to the next epoch line.
- Effect: Measured with a real product written as version a: C reads 48 of 96 epochs, and
  1488 of 1536 positions are those of the next epoch, up to 2,959 km off, with status 1.
  With `EP` lines half of the satellites are lost. A file that C reads right gives the
  same values.

### KD-SP2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::sp3` (file `crates/rtklib2-formats/src/sp3.rs`).
- C place: `src/preceph.c`: function `readsp3b`, line 196.
- C does: Only the times of a file in `UTC` are moved to GPS time. Times in `TAI` and in
  BeiDou time (`BDT`) count as GPS time.
- rtklib2 does: Moves `TAI` (19 s), `BDT` (14 s) and `UTC`. `GLO` counts as GPS time, as
  in C.
- Effect: Measured with made-up time system words on a real product: C is 59.1 km off for
  G05 with TAI and 43.6 km with BDT.

### KD-PC1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::rinex::read_clock` (file
  `crates/rtklib2-formats/src/rinex/clock.rs`).
- C place: `src/rinex.c`: function `readrnxh`, lines 657-733; function `readrnxclk`,
  lines 1575-1606.
- C does: The header line `TIME SYSTEM ID` of a clock file is not read, so the times of
  every file count as GPS time.
- rtklib2 does: Moves the times of `TAI` (19 s), `BDT` (14 s) and `UTC` to GPS time.
  `GLO` and the other words count as GPS time.
- Effect: A file in GPS time gives the same values. Seen in made-up files only.

### KD-PE1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::precise` (file `crates/rtklib2-core/src/precise.rs`).
- C place: `src/preceph.c`: function `pephpos`, lines 567-649.
- C does: The orbit at a time is a polynomial through the 11 epochs around it, with no
  test of the steps between them. The 11 epochs can span a hole of hours in one file, or
  a missing day between two files.
- rtklib2 does: A step above 3600 s ends a run of epochs. The orbit, its variance and its
  clock come from one run alone: the one that holds the time or ends within 900 s of it.
  A run of fewer than 11 epochs gives no orbit.
- Effect: Measured on real 15 minute products with epochs taken out: a step of 7200 s
  gives errors up to 2.4 m and one of 17 hours thousands of kilometres, with a variance
  of metres, in C. Up to 3600 s the error over the step stays below 2 cm. Data with no
  step above 3600 s gives the same values.

### KD-PE2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::precise` (file `crates/rtklib2-core/src/precise.rs`).
- C place: `src/preceph.c`: function `peph2pos`, lines 829-850.
- C does: The clock drift is the clock 1 ms later minus the clock now, divided by 1 ms.
  When the later clock is missing, it counts as 0; when it comes from the other kind of
  file (clock file or orbit file), the two clocks are of different products.
- rtklib2 does: Takes the change per second of the two records around the time, from the
  files of the first clock; 0 when one of the two has no clock.
- Effect: With real 15 minute products C gives drifts up to -7.7e7 m/s in 15 of 6144
  states at the epochs of one set of files. Needed is a time less than 1 ms before the
  last clock of a satellite, or before a change of the source.

### KD-PE3

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::precise` (file `crates/rtklib2-core/src/precise.rs`).
- C place: `src/preceph.c`: function `satantoff`, lines 738-796; function `peph2pos`,
  lines 836-838.
- C does: The factors of the GLONASS antenna offset come from the frequencies of the
  channel of the satellite. With no broadcast record and no channel of a header both
  frequencies are 0, the factors are 0 divided by 0, and the position and the clock are
  not a number with status 1, also when the offsets are zero.
- rtklib2 does: Uses the factors 81/32 and -49/32, which are equal for all channels.
- Effect: Measured with a real GLONASS file and no channel: C gives a single point
  position in 0 of 120 epochs, with the channels in all 120. With a channel the offset is
  the same up to rounding.

### KD-PE4

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::precise` (file `crates/rtklib2-core/src/precise.rs`).
- C place: `src/rinex.c`: function `readrnxclk`, lines 1611-1642; function `readrnxc`,
  lines 1889-1905.
- C does: The missing clock standard deviations are filled after each file, over the
  records in the order in which they were read; the records are sorted by time only
  after all files. With a file of a later day before one of an earlier day, the
  interpolation runs backwards and can take the root of a negative variance.
- rtklib2 does: Sorts the records and then fills.
- Effect: With two made-up files of two days in the wrong order, C gives a standard
  deviation that is not a number. Seen in made-up files only.

### KD-WU1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::attitude` (file `crates/rtklib2-core/src/attitude.rs`).
- C place: `src/ppp.c`: function `sat_yaw`, lines 276-277.
- C does: Two angles of the satellite attitude are arc cosines of the product of two
  unit vectors: the orbit angle and the angle of the sun above the orbit plane. Rounding
  can give a product just above 1 or below -1, the arc cosine is then not a number, and
  so is the phase wind-up. The stored wind-up of the satellite stays not a number in the
  epochs after it.
- rtklib2 does: Holds the two products within -1 and 1 before the arc cosine.
- Effect: Every other value is the same. Seen with made-up satellite positions only.
  The orbit angle needs a satellite in the direction of the sun within its orbit plane;
  a moving satellite is there for less than a millisecond in an orbit. The other angle
  needs a sun along the normal of the orbit plane; the orbits of navigation satellites
  do not reach this (their inclination plus 23.4 degrees is below 90).

## RTK

### KD-RK2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `intpres`, lines 1494-1495.
- C does: With base interpolation and the ionosphere-free combination, C reads the slip
  flag of slot 0 only.
- rtklib2 does: A slip flag on slot 0 or on the second slot of the combination, in the
  current or the saved base record, clears the interpolated phase.
- Effect: A slip on the second slot no longer passes into the interpolated phase.

### KD-RK4

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `intpres`, lines 1484-1488, 1494.
- C does: With interpolated base residuals, C keeps the residual of a base satellite
  that has no record in the epoch before at the base time, while the other residuals
  move to the rover time.
- rtklib2 does: A base satellite with no record in the epoch before has no residual in
  the current epoch.
- Effect: No residual mixes two different times.

### KD-RK5

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `detslp_code`, line 659; function `detslp_ll`, line
  682; function `detslp_gf`, lines 734-737; function `detslp_dop`, line 769; function
  `udbias`, line 815.
- C place: `src/rtkcmn.c`: function `seliflc`, line 3768.
- C does: The slip tests (code change, loss of lock, geometry-free, Doppler) and the
  clearing of the slip flags cover only the used frequencies. With one frequency the
  second slot of the combination is never tested: it is slot 2, or slot 1 for GLONASS
  (`seliflc`).
- rtklib2 does: With the ionosphere-free combination the tests and the clearing also
  cover the second slot.
- Effect: A slip on the second slot is found.

### KD-RK6

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `detslp_ll`, line 685; function `detslp_dop`, line
  771; function `relpos`, lines 1986, 2214-2218.
- C does: C saves the phase and its time for slot 0 only. Its Doppler test never runs on
  the second slot, and a loss-of-lock flag of the second slot of a base epoch that pairs
  with several rover epochs is read again at each of them.
- rtklib2 does: Saves phase and time for every slot that the slip tests read.
- Effect: The Doppler test runs on the second slot, and a loss-of-lock flag counts once.

### KD-RK7

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, line 1263; function `udbias`, lines
  865-868.
- C does: For the choice of the reference satellite C reads the slip flag of slot 0
  only, but it resets the bias on a slip of either slot.
- rtklib2 does: With the ionosphere-free combination a satellite counts as slipped when
  either slot has a slip flag.
- Effect: The choice of the reference satellite and the reset of the bias use the same
  rule.

### KD-RK8

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, lines 1258-1264.
- C does: A satellite with a slip stays the reference when it is the first valid one and
  no satellite after it without a slip is as high. The comment in the C code says the
  opposite ("skip sat with slip unless no other valid sat").
- rtklib2 does: The reference is the highest valid satellite without a slip. Only when
  every valid satellite has a slip, it is the highest valid one.
- Effect: Residuals, the outlier test and the last digits of a deviation can change. A
  stored run (`multi_dop`) reaches this case. The effect can be far larger: a reference
  with a slip has a bias that just started again, and RTKLIB-EX then takes a ten times
  wider outlier limit for every row of its group, so it keeps rows that rtklib2 rejects.
  After a loss of signal the two solutions can then differ by metres. Measured with the
  default options on a public recording of a receiver that drives in a city (50 minutes,
  one epoch each second): of 2999 lines, 932 differ by more than 1 cm and 278 by more
  than 1 m, at most 75 m; the status differs in 81 lines; 739 lines are fixed in rtklib2
  and 702 in RTKLIB-EX. No true track is known, so this does not say which one is nearer.

### KD-RK9

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, lines 1393-1394.
- C does: With the ionosphere-free combination C reads the half-cycle flag of slot 0 of
  the rover record only.
- rtklib2 does: Adds the half-cycle variance (0.01 m2) when the flag is set on slot 0 or
  on the second slot.
- Effect: A half-cycle flag on the second slot adds its variance.

### KD-RK10

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, lines 1393-1394.
- C does: C reads the half-cycle flag of the rover record only.
- rtklib2 does: Also adds the half-cycle variance for a flag of the base record, once
  for each receiver with the flag.
- Effect: A base half-cycle flag adds its variance.

### KD-RK13

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `constbl`, lines 1132, 1146-1148.
- C does: With the baseline length constraint and a rover position equal to the base
  position, C divides by the length 0 and makes NaN coefficients.
- rtklib2 does: Gives no constraint row.
- Effect: No NaN row enters the filter. The case is a zero baseline, and a unit test
  with made-up input shows it.

### KD-RK14

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `udion`, lines 581-583; function `udbias`, lines
  840-844.
- C does: With one frequency and the estimated ionosphere, C needs the outage counters
  of slots 0 and 1 above 120. With one frequency the counter of slot 1 does not grow, so
  the state never starts again.
- rtklib2 does: The ionosphere state of a satellite starts again after an outage of more
  than 120 epochs on slot 0.
- Effect: A satellite that comes back after a long outage gets a new ionosphere state.

### KD-RK16

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `udbias`, lines 862, 920; function `ddres`, lines
  1370-1371.
- C does: With the ionosphere-free combination the bias state is in metres, and C takes
  the values of the options `bias_std` and `bias_noise` as metres, with no conversion
  from cycles.
- rtklib2 does: The two options are in cycles in every mode. With the combination they
  are multiplied by the length of one cycle of the combination of the satellite (0.614 m
  for GPS L1/L2).
- Effect: Positions and deviations of a run with the combination change. A stored run
  (`gps_iflc`) reaches this case.

### KD-RK17

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddidx`, lines 1505-1573; function `resamb_LAMBDA`,
  lines 1700-1823; function `relpos`, lines 2139-2142.
- C does: With the ionosphere-free combination the bias states are in metres. C searches
  integers of these numbers and marks an epoch as fixed when the ratio test passes.
- rtklib2 does: No integer search runs with the combination. A run that asks for both
  stays float.
- Effect: No epoch is marked as fixed with the combination. In trial runs of RTKLIB-EX on
  stored test data, epochs that it marked as fixed lay 0.3 m to 4.9 m from the position of
  a fixed run without the combination.

### KD-RK18

- Kind: a computation that loses its result by rounding.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkcmn.c`: function `filter_`, lines 1459-1478 (covariance: lines
  1473-1474).
- C place: `src/rtkpos.c`: function `relpos`, line 2106; function `holdamb`, line 1647.
- C does: Computes the covariance after a measurement update as `(I - K H') P`, with the
  gain from a matrix inverse. When the variances before the update are far above those of the
  measurements, rounding removes every digit of the result. Variances become zero or
  negative, the state leaves the filter, and later positions jump.
- rtklib2 does: Takes the gain from the factors `L D L'` of the innovation covariance and
  adds two terms that, apart from rounding, cannot be negative on the diagonal,
  `(I - K H') P (I - K H')' + K R K'`. A matrix that is not positive definite gives an
  error.
- Effect: Runs with dynamics on: the positions from 15 s between the epochs on, the
  deviations from 10 s on, and one line of a run with 5 s (by 0.046 m). In the stored run
  `multi_ar_dyn` (30 s) RTKLIB-EX writes 26 of 120 lines, with an error of up to 40 km;
  rtklib2 writes 120 lines, at most 0.46 m from the surveyed position. In `gps_kin` (30 s)
  one line of RTKLIB-EX is 253 m from the line of rtklib2, the others are within 0.7 m. In
  runs of one direction without dynamics the deviations of the stored runs change by at
  most 0.006 m, and positions do not change by more than the last printed digit.

### KD-RK19

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `holdamb`, lines 1656-1673; function `ddres`, line
  1344.
- C does: With the GLONASS mode fix-and-hold each hold moves a part of the fraction of each
  GLONASS phase bias into the inter-channel bias, on every frequency. The residuals use the
  inter-channel bias on the first two frequencies only, so on a third one the phase bias
  drifts by the moved part at each hold.
- rtklib2 does: Moves the part on the first two frequencies only.
- Effect: Runs with three or more frequencies, the GLONASS mode fix-and-hold and a third
  GLONASS frequency at both receivers. Not seen in data.

### KD-RK20

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, lines 1337-1343 (line 1340 picks the step by
  the row and not by the frequency).
- C does: With the GLONASS mode auto calibration the frequency difference of a pair is
  divided by the channel step to give the difference of the channel numbers. For the code
  rows of the first frequency C takes the step of the second frequency (0.4375 MHz for
  0.5625 MHz), so these rows see 9/7 of the right bias.
- rtklib2 does: Takes the step of the frequency of the row, for phase and code alike.
- Effect: Runs with the GLONASS mode auto calibration. In the stored run with phase and
  code the positions move by at most 0.002 m, all before the first fix; with a large start
  variance of the bias by more: in a trial run of RTKLIB-EX up to 0.009 m. In the mode
  `dgps`, where all rows are code rows, every line of the stored run moves, by at most
  0.0128 m.

### D20

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`, the section on
  non-finite values).
- C place: `src/rtkpos.c`: function `udbias`, lines 906-916; function `relpos`, lines
  2124-2125; function `detslp_dop`, lines 780 and 796.
- C place: `src/rtkcmn.c`: function `filter`, lines 1479-1503; function `timeadd`, line
  1766.
- C place: `src/pntpos.c`: function `estpos`, line 413; function `resdop`, lines
  565 and 587; function `estvel`, lines 608-630.
- C place: `src/ephemeris.c`: function `satposs`, lines 797, 804 and 818-822.
- C place: `src/ephemeris.c`: function `satpos_ssr`, lines 672-677.
- C place: `src/ephemeris.c`: function `satpos_ssr`, lines 704-708; `src/preceph.c`:
  function `satantoff`, lines 790-795; function `peph2pos`, lines 836-840.
- C does: C tests no value for NaN. A NaN phase gives a NaN bias (`udbias`), the offset
  adds it to every phase bias of the frequency, `filter` stores NaN states, and the
  single point solution of the next epoch starts from that position (`estpos`) and
  fails. In the single point solution a pseudorange or satellite clock that is not
  finite goes into the time of transmission (`satposs`), and `timeadd` converts its
  floor to `int`: C has no defined result there. The velocity solution (`estvel`, lines
  608-630) does not test the Doppler for NaN: it stores a velocity only when the step
  is below 1E-6, so a NaN Doppler of a satellite that it uses gives no velocity. The
  Doppler slip test (`detslp_dop`, lines 780 and 796) compares with `<` and `>`, so a
  NaN gives no slip. A correction of orbit or clock that is NaN passes the size limits
  (`satpos_ssr`, line 672), and the satellite gets a NaN state. An offset of a satellite
  antenna that is not finite is added to the satellite position (`satpos_ssr`,
  `peph2pos`).
- rtklib2 does: Non-finite UBX observations become missing. RTK refuses a non-finite
  input or final state and restores the state from before the call. The single point
  solution gives an error for such an epoch (a normal matrix that is not finite gives
  `Error::SingularMatrix`), or with RAIM the solution of a trial without that record,
  and moves its start position only at convergence. An infinite pseudorange deviation is
  the exception: with the receiver error term on, the satellite gets the weight 0.
  A satellite with a correction of orbit or clock that is not finite has no state, and so
  has a satellite whose antenna offset is not finite (precise orbits, and corrections of
  the centre of mass form); the other satellites stay in use.
- Effect: A NaN does not spread into the filter state. On data where every value is
  finite this adds no difference. This page does not claim that real data holds a
  non-finite value.

### D14

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`; also
  `rtk/slip.rs` and `obs.rs`).
- C place: `src/rtkpos.c`: function `detslp_ll`, lines 689-690, 693, 698, 700-705, 708,
  715-716, 719; function `udbias`, line 815; function `rtkpos`, line 2383.
- C place: `src/rtkcmn.c`: function `setbitu`, lines 869-876.
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, line 511.
- C place: `src/rinex.c`: function `decode_obsdata`, line 834.
- C place: `src/rtklib.h`: macros `LLI_BOCTRK`, `LLI_HALFA` and `LLI_HALFS`, lines
  530-532.
- C place: `src/rtksvr.c`: function `rtksvrthread`, lines 713-727.
- C place: `src/postpos.c`: function `readobsnav`, line 764.
- C does: `detslp_ll` keeps the LLI of the epoch in the two top bits of the slip byte of
  the satellite for the rover, and in the next two bits for the base (`setbitu`, lines
  715-716; bit position 0 is the top bit of the byte). Lines 689-690 read it back, and
  nothing else reads these bits. Line 719 then ORs the whole LLI byte of the record
  (line 698, forward run) into the same byte, so the flags 0x40 (half cycle added) and
  0x80 (half cycle subtracted) of RTKLIB-EX land in the stored LLI: 0x40 in its slip bit
  and 0x80 in its half-cycle bit. The clearing at line 815 clears only the two low bits
  and leaves them. The run is backward when the time step is negative (line 693; the
  step is the time of the new epoch minus the time of the last solution, `rtkpos` line
  2383). The stored slip bit is used only in a backward run (lines 700-705); in a
  forward run only the stored half-cycle bit is used (line 708). A decoder record can
  carry 0x40 (the u-blox decoder sets it, `src/rcv/ublox.c` line 511); no C decoder sets
  0x80. The RINEX reader keeps only the two low bits (`src/rinex.c` line 834).
- rtklib2 does: Reads only the bits 0 and 1 of the LLI of a record. The saved LLI stays
  in the top bits of the slip byte, as in C, but only the bits 0 and 1 are ORed into
  that byte, so the flags 0x40 and 0x80 of a decoder never reach the saved LLI.
- Effect: RINEX input is equal (the RINEX reader of rtklib2 keeps the whole digit, row
  K20 on the page of differences, and the engine reads only its bits 0 and 1), so the
  post-processing program, which reads RINEX only (`src/postpos.c` line 764), does not
  reach the case. The real-time program reaches it only for an epoch that is older than
  the last solution (`src/rtkpos.c` lines 693 and 2383; `src/rtksvr.c` lines 713-727 do
  not check the order): after a record with the flag 0x40 it then reports a slip that
  the data do not hold. The same holds for a caller of the C library that runs the
  filter backward over decoder records. rtklib2 does not. The case was not measured on
  real data.

### K15

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `rtkinit`, lines 2241-2273; macros `NF` to `NX`,
  lines 79-86; function `detslp_ll`, lines 682-720; function `udbias`, lines 828-829;
  function `udstate`, line 957; function `ddres`, lines 1263 and 1361-1362; function
  `relpos`, lines 2046 and 2096; function `rtkpos`, line 2452.
- C place: `src/rtklib.h`: field `slip` of type `ssat_t`, line 1203.
- C place: `src/options.c`: function `buff2sysopts`, lines 445-453 (levels of the SNR
  mask) and 455-458.
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: function `main`, lines 110 and 140.
- C does: `rtkinit` copies the options and sizes the filter from them. It does not check
  any value. `rtkpos` uses the options as they are. The option `-f` of `rnx2rtkp` is
  read with `atoi` into the number of frequencies and no later code cuts it. The default
  mode of the program is kinematic, so `rtkpos` runs the relative solution (`relpos`,
  `udstate`, `udbias`, `detslp_ll`, then `ddres`). With more frequencies than C is built
  for (`NFREQ`, 4 in the build of the stored C output), C reads and writes past the end
  of the arrays of each frequency in the satellite state: `detslp_ll` loops to the
  number of frequencies and writes `slip[f]` and `half[f]`; `ddres` reads `slip[frq]`
  (line 1263) and writes `resp[frq]` and `resc[frq]` (lines 1361-1362) with no guard on
  `frq`. C has no defined result there. The options file reader of C cuts the number to
  `NFREQ` with a message; the option `-f` of `rnx2rtkp` does not. The same reader takes
  each level of the SNR mask with `atof` and does not check it. This was read in the C
  source, not run.
- rtklib2 does: `Rtk::new` gives `Error::InvalidOptions` when the number of frequencies
  is not 1 to 4, the number of iterations is 0, a number is not finite, or a standard
  deviation, noise, ratio, factor, limit or threshold is below 0. `SnrMask::try_new`
  gives the same error for a level of an SNR mask that is not finite.
- Effect: Options that pass the checks give the same engine. This page does not claim
  that real use gives options that fail them.

### KD-LA1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::lambda` (file `crates/rtklib2-core/src/lambda.rs`).
- C place: `src/lambda.c`: function `LD`, line 35; function `search`, lines 111 and 144;
  function `lambda`, lines 187-201.
- C does: C tests no value for NaN or infinity. A NaN in the input can pass the test of the
  factorization. The search then ends in its first step with success, and the candidates
  and the squared norms are memory that nothing wrote. The same happens when a squared
  norm is not below 1E99.
- rtklib2 does: `integer_least_squares`, `decorrelation` and `integer_search` give
  `Error::NotFinite` for an input or a result that is not finite, and
  `Error::NotConverged` when the search ends with fewer candidates than asked.
- Effect: An error in place of undefined values. This page does not claim that real data
  reaches the case.

### KD-LA3

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_core::lambda` (file `crates/rtklib2-core/src/lambda.rs`).
- C place: `src/lambda.c`: function `gauss`, line 50.
- C does: A rounded factor of the reduction is converted to `int`. A factor outside the
  range of `int` has no defined result.
- rtklib2 does: The factor stays a 64-bit float.
- Effect: A factor inside the range gives the same bits. This page does not claim that
  real data reaches a factor outside it.

### KD-AN1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::antex` (file `crates/rtklib2-formats/src/antex.rs`).
- C place: `src/rtkcmn.c`: function `searchpcv`, lines 2649-2689.
- C does: Takes the first entry whose text holds the words of the name, so another antenna
  type or another radome can win, also when the file holds the right entry. With no such
  entry it takes the first one that starts with the type. It also finds a satellite type
  such as `BLOCK IIA`.
- rtklib2 does: Compares the antenna type and the radome as whole words, the type and the
  radome first, then the same type with another radome. A blank radome counts as `NONE`.
  It never takes another type, and it searches receiver antennas only. With no entry
  there is no correction, and the caller sees it.
- Effect: With the IGS file `igs14.atx`, 1 of 382 names (`STXS900 NONE`) got the entry of
  `STXS900A`, with offsets up to 4 mm off. With the NGS file `ngs_abs.pcv`, `LEIAT504` and
  `ASH700936E` names get their own entry (offsets differ by up to 4 mm), `LEIAT504GG` and
  `TPSG3_A1` without a radome get the entry with no radome (up to 4 mm), and `NOV702 NONE`,
  which is not in the file, gets no correction.

### KD-AN2

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::antex` (file `crates/rtklib2-formats/src/antex.rs`).
- C place: `src/rtkcmn.c`: function `readantex`, lines 2566-2571 and 2579-2595; function
  `satid2no`, lines 475-501; function `searchpcv`, lines 2667-2687.
- C does: Reads a serial number of 3 characters as a satellite number. For a receiver
  antenna with the serial number `012` or `123` the north and east offsets change places,
  and the sections of all systems are read, so the last one counts. A satellite above the
  numbers of RTKLIB-EX stays in the list as a receiver antenna with no offset.
- rtklib2 does: An entry is a satellite antenna only when this field is a system letter
  and two digits, with any number. A receiver with such a serial number (for example
  `G12`) is not read as a receiver antenna. A satellite above the satellite numbers of
  this library is left out without a note.
- Effect: An individual calibration with a numeric serial number keeps its GPS offsets.
  The IGS file `igs14.atx` has 382 receiver antennas, none with a serial number, and 326
  satellite antennas; 8 of these (`E51`, `E52`, `C56` to `C61`) are above the numbers of
  RTKLIB-EX.

### KD-AN3

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::antex` (file `crates/rtklib2-formats/src/antex.rs`).
- C place: `src/rtkcmn.c`: function `readantex`, lines 2597-2601; function `interpvar`,
  lines 3902-3908.
- C does: Does not read the zenith grid of an antenna (`ZEN1 / ZEN2 / DZEN`) and takes
  the variation values as values at 0, 5, ... 90 degrees, those of a satellite as values
  at the nadir angles 0, 1, ... 18 degrees. With another step they apply at wrong angles.
- rtklib2 does: Leaves out a receiver antenna with a grid that does not start at 0 with a
  step of 5 degrees, and names its line. A satellite antenna with a grid that starts at 0
  with a step of 1/n degrees (n from 1 to 10) takes the values at the whole degrees. With
  another grid it keeps its offsets, gets no variations, and is named.
- Effect: No correction with values at wrong angles. All 382 receiver antennas of the
  IGS file `igs14.atx` start at 0 with a step of 5 degrees. Satellite antennas of that
  file, such as those of `E01` and `J02`, have a step of 0.5 degrees: their offsets are
  those of C, their nadir variations differ. Measured with the sections of that file at
  the nadir angles 0 to 14 degrees: the variation of C is up to 0.88, 0.12 and 0.27 mm
  from that of rtklib2 for `E01` (sections `E01`, `E07` and `E05`) and up to 5.64, 0.91
  and 0.46 mm for `J02` (`J01`, `J02` and `J05`).

### KD-AN5

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::antex` (file `crates/rtklib2-formats/src/antex.rs`).
- C place: `src/rtkcmn.c`: function `readantex`, lines 2579-2586.
- C does: The frequency sections of a satellite antenna go to its slots by the frequency
  number 1, 2 or 5 for every system, and number 7 of Galileo to the second slot. For
  BeiDou the two slots of the ionosphere-free combination hold the values of B1C (`C01`)
  and B1I (`C02`) in place of B1I and B2I (`C07`). For NavIC the values of L5 (`I05`)
  stand in the third slot and those of S (`I09`) are not read, so the offset is zero.
  In the entry of a satellite C takes the sections of any system letter, so a `G02`
  section of a BeiDou entry counts as number 2.
- rtklib2 does: Puts each section into the slot of its carrier: BeiDou `C02`, `C07`,
  `C05`, `C06`; NavIC `I05`, `I09`, `I01`; GLONASS also `R03`; QZSS also `J06`; Galileo
  also `E06`; SBAS `S01`, `S05`. Takes only the sections of the system of the satellite.
- Effect: The IGS file `igs14.atx` has sections of these numbers, so real files reach
  the case. Measured with sections of that file: the antenna offset of C is 0.58 m from
  that of rtklib2 for BeiDou-3 `C19`, 0.64 m for `C38` and 1.28 m for NavIC `I01`. It
  is the same for BeiDou-2 `C06`, whose sections `C01`, `C02` and `C07` hold the same
  offset, and for the GPS, GLONASS, Galileo and QZSS satellites of the comparison.

## Post-processing

### KD-PP9

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/postpos.c`: function `outhead`, line 996.
- C does: An output file that is also an input file is emptied and gets the solution. The
  run ends with no message.
- rtklib2 does: Compares the files by their identity, not by the text of the name, and
  refuses such an output. No input is changed. On Windows the identity is the canonical
  path, so a hard link to an input is not seen there.
- Effect: An input file is not lost. Seen in a run of the C program.

### KD-PP1

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_core::post` (file `crates/rtklib2-core/src/post.rs`).
- C place: `src/postpos.c`: function `combres`, line 565.
- C does: The combination of a forward and a backward run stops when one of the two runs
  has no epoch left with at least a single point position. The later epochs of the other run
  are lost.
- rtklib2 does: Each epoch with a solution in at least one direction is in the result.
- Effect: A combined run can have more lines than that of C. A stored run has 98 lines
  where C has 92.

### KD-PP2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::post` (file `crates/rtklib2-core/src/post.rs`).
- C place: `src/postpos.c`: function `combres`, lines 566-640.
- C place: `src/solution.c`: function `outsols`, line 1745.
- C does: A combined solution of two solutions of the same status gets no base position. C
  then uses that of the last epoch that it took whole from one run: only this run solved
  it, or its status is better. With east, north, up output C writes no line without a base
  position, so the epochs before the first such epoch are lost, or all of them when there
  is none.
- rtklib2 does: The base position is that of the input for every solution.
- Effect: No epoch is lost for the output format. A stored run of C has 118 lines of
  120 epochs.

### KD-PP14

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/postpos.c`: function `namefiletm`, lines 1026-1039.
- C does: The name of the events file is the output name cut at the last dot of the whole
  path. The output `folder.1/res` gives `folder_events.pos` in another folder.
- rtklib2 does: Cuts the extension of the file name only: `folder.1/res_events.pos`.
- Effect: The events file is beside its solution file. Read from the source.

### KD-PP15

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_core::post` (file `crates/rtklib2-core/src/post.rs`).
- C place: `src/postpos.c`: function `procpos`, lines 468-477, 490-497; function
  `combres`, lines 652-663.
- C place: `src/solution.c`: function `outsols`, lines 1737-1746.
- C place: `src/rinex.c`: function `readrnxobs`, lines 1149-1157.
- C place: `src/rtkpos.c`: function `rtkpos`, lines 2402-2404, 2412-2415 and 2451-2456.
- C does: C writes no line for a time mark when no epoch follows it, when the epoch behind
  it is the first one that the run solves, when the position of the mark is above the limit
  of the deviation, for output as east, north and up, and in a combined run for many epochs
  without a solution. In a static run with one line (`out-solstatic` `single`) it writes no
  position line for a mark. In a relative run in one direction with a fixed base and without
  `out-outsingle`, an epoch with a single point position but no relative solution takes away
  two more lines: that of a mark right before it, and that of a mark right before the next
  solved epoch.
- rtklib2 does: Each mark inside the span has one line: a position, or the words
  `Q=0, Time mark is not valid`.
- Effect: No time of an event is lost. The marks of the tests are made up, not from a
  receiver.

### KD-PP12

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/postpos.c`: function `execses_r`, lines 1229-1278; function `execses_b`,
  lines 1280-1337.
- C does: With several rovers and an output name without `%r`, each rover writes the same
  file, and the result of the last one stays. The run ends with no message. The same
  holds for several base stations and no `%b`.
- rtklib2 does: Ends with an error before any file is read, when two stations, or two
  outputs of one station, would write one `.pos` file, status file or events file.
- Effect: No result is written over. Seen in a run of the C program.

### KD-PP13

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/postpos.c`: function `execses`, lines 1086-1091, 1138-1155; function
  `postpos`, lines 1415-1462.
- C does: With sessions and one output file, the events file is started new in each
  session, so the marks of earlier sessions are lost. A second rover with no marks gets a
  line of the first. An output name whose time keyword gives one name for several sessions
  (a name of the year) keeps the result of the last session only. When the first session
  has no data, the later ones are written with no header, also behind the text of an
  earlier run. With several rovers or base stations, a file for each and a status file,
  the status lines of all later sessions go into the status file of the last station.
- rtklib2 does: One events file has the marks of all sessions of its `.pos` file, one line
  for each mark, and one `.pos` file has all sessions that have its name. A mark of a
  session with no data has a line without a position. The header is that of the first
  session that ran, and each station has its own status file.
- Effect: No session that ran is lost, and no mark of a rover file that is there, when a
  session of the file ran. The part about the events file was seen in a run of the C
  program for the second rover and read in the source for the sessions, as are the parts
  about the header and the status file; marks of the tests are made up.

### KD-PP20

- Kind: output that breaks the cited standard or the rule of the format.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/postpos.c`: function `postpos`, lines 1415-1462; `src/rtkcmn.c`: function
  `screent`, lines 3145-3150.
- C does: A session ends 0.025 s before the next one starts, and both take an epoch less
  than 0.025 s before that start, for some session lengths also one exactly at it. When
  both solve it, one output file gets two lines of one time. In a relative run in one
  direction one of them is from a filter that has just started: the second one in a forward
  run, the first one in a backward run. Read from the C source; the program `rnx2rtkp` has
  no sessions of a given length.
- rtklib2 does: Writes one line, from the filter that has run longer: that of the session
  that ends, and in a backward run that of the new session. When the preferred session has
  no line for the epoch, the line of the other one stays. The one line of a static run stays
  for each session. A file for each session keeps its own line.
- Effect: A file has one line for an epoch. In a test with two borders the line left out of a
  backward run was a float solution, 0.47 m and 0.27 m from the median of the fixed lines;
  the one that stays is fixed, within 2 mm of it.

### KD-PV7

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: function `detslp_ll`, lines 454-468.
- C does: A backward PPP run tests the loss of lock flag of the current record. The flag
  marks a slip since the epoch before in time, which the run has not reached yet.
- rtklib2 does: In a backward run, tests the flags of the last record with a phase that the
  run has processed.
- Effect: Backward PPP runs on data with loss of lock flags. A stored run of
  five minutes reaches it: the positions differ by up to 0.46 m in 3D (0.45 m horizontal,
  0.18 m vertical), by 0.03 m in the median.

## Solution and text formats

### KD-PS1

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/postpos.c`: function `outheader`, lines 174-177.
- C place: `src/solution.c`: function `outsols`, lines 1757-1760.
- C does: C prints the time of week of the lines `obs start` and `obs end` of the `.pos`
  header with no carry. A time in the last 0.05 s of a GPS week prints `604800.0` with
  the old week.
- rtklib2 does: Prints `0.0` of the next week, the rule of the solution lines.
- Effect: The header never prints a time of week `604800.0`.

### KD-KW3

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::keywords` (file
  `crates/rtklib2-formats/src/keywords.rs`).
- C place: `src/rtkcmn.c`: function `time2epoch`, line 1657; function `reppath`, line
  3536.
- C does: `time2epoch` sets `ep[5]` to a whole second (at most 59) plus the fraction,
  and the sum can round to 60.0. C prints `floor(ep[5])` for `%S`, so such a time gives
  `%S` 60.
- rtklib2 does: Takes the next whole second for all keywords of such a time.
- Effect: A file name never holds second 60.

### KD-KW4

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::keywords` (file
  `crates/rtklib2-formats/src/keywords.rs`).
- C place: `src/rtkcmn.c`: function `reppath`, lines 3525, 3526; function `reppaths`,
  lines 3580-3581.
- C does: C takes `%D` and `%n` from floating point sums. A fraction so near 1 that the
  sum rounds up gives the next day at the end of a day: `%D` 7 at the end of a GPS week,
  `%n` 366 at the end of a year that is not a leap year.
- rtklib2 does: `%D` and `%n` are the day of the whole second of the time, the day that
  `%Y`, `%m`, `%d` and `%h` show.
- Effect: A path never holds day 7 of a GPS week or day 366 of a common year. Only a
  fraction within about 6e-11 s (week) or 2e-9 s (year) of the end of the day shows the
  case.

### KD-R37-6

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/rtkcmn.c`: function `deg2dms`, lines 2094-2102.
- C place: `src/solution.c`: function `outnmea_gga`, lines 1371-1374; function
  `outnmea_rmc`, lines 1335-1341.
- C does: C rounds the arc seconds and carries only arc seconds that round to 60. The
  sum of minutes and arc seconds can still print as `60.0000000`: latitude 48.9999999999
  deg gives `4860.0000000`.
- rtklib2 does: Carries minutes that print as 60 into the degree and gives
  `4900.0000000`.
- Effect: A GGA or RMC sentence never has minute 60.

### KD-KW1

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::keywords` (file
  `crates/rtklib2-formats/src/keywords.rs`).
- C place: `src/rtkcmn.c`: function `repstr`, lines 3466-3471.
- C does: C builds the result in a buffer of 1024 bytes and overflows it for a long
  path.
- rtklib2 does: Has no such limit.
- Effect: A long path is replaced without a crash.

### KD-PS3

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `decode_soltime`, lines 420-430 (week form); lines
  408-413 (calendar form).
- C does: C turns UTC and JST into GPS time in the calendar form only. A week and time
  of week with the label UTC or JST is taken as GPS time.
- rtklib2 does: Turns both time forms into GPS time.
- Effect: Times are right. In C each time is off by the leap seconds, and for JST also
  by 9 hours. Read from the C source; the C reader was not run. An option of `rnx2rtkp`
  writes such a file; stored runs of the tests have both labels. No published file of
  this form was seen.

### KD-PS4

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `decode_solxyz`, line 474.
- C place: `src/solution.c`: function `decode_solllh`, line 517.
- C does: For the velocity of an XYZ line, C reads the three roots of the covariances
  only when a further field follows them. C does the same with the position of a line in
  degrees, and then takes the first two of the roots as age and ratio.
- rtklib2 does: Reads the three roots when the line ends with them.
- Effect: The covariances are kept; in C they are 0. A file of `rnx2rtkp` with velocity
  in XYZ ends with these fields. A line in degrees of `rnx2rtkp` has age and ratio after
  its roots, so only another line in degrees shows that case. Read from the C source;
  the C reader was not run. An option of `rnx2rtkp` writes the XYZ file; a stored run of
  the tests has it. No published file of this form was seen.

### KD-PS5

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `decode_solopt`, line 742.
- C does: C takes the separator of a file in degrees, minutes and seconds from one byte
  after the place where it stands. A comma-separated file of `rnx2rtkp` has a blank of
  padding there, so C splits its lines at blanks.
- rtklib2 does: Takes the separator from its place.
- Effect: In the stored comma-separated run of this form, C gives all lines with a wrong
  time and a wrong position and no message: the time of week is 35 s, the degrees of the
  latitude, and the position is taken from the longitude and later fields. C also reads
  no base station. In other comma-separated files of this form the position is wrong in
  every line that C gives. The time is right where the file has date and time columns. A
  line is left out where the file has the week and the time of week and the latitude is
  -1 degree or less. No stored run shows these two cases. Read from the C source; the C
  reader was not run. An option of `rnx2rtkp` writes such a file. No published file of
  this form was seen. A file with another separator or without this padding can give
  another result; it was not checked.

### KD-PS6

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/rtkcmn.c`: function `dms2deg`, line 2112.
- C does: C takes the sign from `dms[0]<0.0`, which is false for `-0`. A latitude or
  longitude between 0 and -1 degree gets the wrong sign.
- rtklib2 does: Takes the sign from the sign of the field, also of `-0`.
- Effect: The point is on the right side of the equator and of the meridian. Read from
  the C source; the C reader was not run. The case rests on a made-up line: no stored
  file of the C program has it.

### KD-PS7

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `decode_solopt`, lines 751-755.
- C place: `src/solution.c`: function `decode_refpos`, lines 685-690.
- C does: For a baseline file C never notes that angles are in degrees, minutes and
  seconds. It reads the first three numbers of the base station as latitude, longitude
  and height in degrees.
- rtklib2 does: Reads the seven numbers of such a base station line.
- Effect: The base station is at its place; in C the base `35 07 55.4` becomes latitude
  35, longitude 7 and height 55.4. Read from the C source; the C reader was not run. An
  option of `rnx2rtkp` writes such a file; a stored run of the tests has it. No published
  file of this form was seen.

### KD-PS8

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `inputsol`, lines 795-796.
- C does: C starts the line again at each byte that is not printable. A tab is such a
  byte.
- rtklib2 does: Reads a tab as the separator that the column line names.
- Effect: A tab-separated file gives its lines; C gives none. Read from the C source;
  the C reader was not run. An option of `rnx2rtkp` writes such a file; a stored run of
  the tests has it. No published file of this form was seen.

### KD-PS9

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `decode_solllh`, lines 497-510.
- C place: `src/solution.c`: function `decode_solopt`, lines 721-763.
- C does: C does not read the legend that names heights above the geoid. It takes them
  as ellipsoidal heights.
- rtklib2 does: Gives such a position as `PosPosition::AboveGeoid` and no ECEF position
  when the legend line names the heights.
- Effect: In a file with the legend line, no height is taken for another kind of height;
  in C the position is wrong by the height of the geoid (about 36 m in the stored run).
  With the header off (`out-outhead=off`) `rnx2rtkp` writes no legend line, so the file
  does not say which heights it has: rtklib2 and C both take them as ellipsoidal heights.
  Read from the C source; the C reader was not run. An option of `rnx2rtkp` writes such a
  file. No published file of this form was seen.

### KD-PS13

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `outsols`, lines 1757-1761.
- C does: C moves a time of week to the next week only when it is less than half a print
  step before the week end. A time exactly half a step before it prints `604800` with the
  old week.
- rtklib2 does: Prints 0 of the next week.
- Effect: Only with 0 decimals and a time that is exactly half a second before the week
  end. Read from the C source, not measured. Not seen in real data.

### KD-PS14

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `outsols`, lines 1732 and 1761.
- C does: C writes at most 16 characters of the field separator between the week and the
  time of week, into a text buffer of 40 bytes. With 20 decimals and a separator of 9 or
  more characters it writes past the end of the buffer.
- rtklib2 does: Writes the whole separator.
- Effect: A separator of more than 16 characters, or a shorter one with many decimals (9
  characters with 20 decimals). A stored run of the tests shows the cut. The C reader
  looks for the whole separator, so it takes the next field as time of week; this and
  the write past the buffer are read from the C source. Not seen in real data.

### KD-ST1

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::status` (file `crates/rtklib2-formats/src/status.rs`).
- C place: `src/rtkpos.c`: function `rtkoutstat`, line 230 and lines 239-312.
- C does: A time less than half a print step before the end of a week prints as
  `604800.000` of the old week. The solution file has `0.000` of the next week for the
  same epoch.
- rtklib2 does: Prints the week and the time of week of the solution file.
- Effect: An epoch at the change of the week when the receiver clock is up to half a
  millisecond ahead. A program that reads the file takes both forms as one time; a
  comparison by text does not. Read from the C source, not measured. No stored file has
  it.

### KD-ST2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::status` (file `crates/rtklib2-formats/src/status.rs`).
- C place: `src/pntpos.c`: function `rescode`, lines 311-329 and 361-367, and function
  `estpos`, lines 413 and 443-449; `src/rtkpos.c`: function `rtkoutstat`, line 267.
- C does: The clock line of the status file can show a number for a system that has no
  used satellite. The tests of signal strength, ionosphere and frequency act from the
  second iteration on, and the elevation mask has no effect at the first iteration without
  a start position, so an early iteration can set the offset of a system that the later
  ones do not use.
- rtklib2 does: Prints 0.000 for such a system.
- Effect: Only a system whose satellites are all left out after the first iteration,
  mostly in the first epoch. Read from the C source, not measured. No stored status file
  shows a difference.

### KD-ST3

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::status` (file `crates/rtklib2-formats/src/status.rs`).
- C place: `src/rtkpos.c`: function `outsolstat`, lines 359-363, with `MAXSOLMSG`,
  `src/rtklib.h` line 288.
- C does: The text of one epoch of the status file goes into a buffer of 32769 bytes with
  no check. A longer text writes past the end of the buffer.
- rtklib2 does: Has no length limit.
- Effect: About 80 satellites with four frequencies at level `residual` (fewer with an
  estimated ionosphere) pass the buffer. Read from the C source, not measured. Not seen in
  real data.

### KD-ST4

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::status` (file `crates/rtklib2-formats/src/status.rs`).
- C place: `src/rtkpos.c`: function `outsolstat`, line 363.
- C does: C does not look at the result of the write of the status file.
- rtklib2 does: Returns the error to the caller.
- Effect: On a full disk C leaves a cut file with no message. Read from the C source, not
  measured.

### KD-ST5

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::status` (file `crates/rtklib2-formats/src/status.rs`).
- C place: `src/rtkpos.c`: function `rtkoutstat`, lines 296-301, with the macros `NL`,
  `NR`, `IL` and `IB`, lines 83, 85, 91 and 92, and `NFREQGLO`, `src/rtklib.h` line 161.
- C does: With GLONASS auto calibration the status file has one receiver bias line
  (`$HWBIAS`) for each frequency, but there are receiver bias states for the first two
  only. With three or more frequencies the third line prints the phase bias of satellite
  G01, and the fourth that of G02.
- rtklib2 does: Writes the lines of the two receiver bias states only.
- Effect: Only runs with `pos2-gloarmode=autocal` and three or more frequencies. Read from
  the C source, not measured. No stored status file has it.

### KD-PS16

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `outenu`, lines 1279-1299; the column names in
  function `outsolheads`, lines 1700-1703.
- C does: In the form of east, north and up with the velocity on, the column line names
  nine velocity columns and no solution line holds their numbers.
- rtklib2 does: Writes the nine numbers in every line: velocity and deviations in the
  local frame of the base station.
- Effect: Every file in east, north and up with the velocity on. Stored runs of the
  tests show it.

### KD-NM1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_rmc`, lines 1304 and 1324-1331.
- C does: Below 1 m/s a RMC sentence prints the last course of a faster epoch. C holds it
  in one variable of the program, which all outputs share: the sentence of a time mark
  in the events file changes the course that the next slow epoch of the solution file
  prints. Read from the C source; no file with time marks and motion was found.
- rtklib2 does: Holds the course for each output. A slow time mark prints the course of the
  solution file at that place. A time mark never changes the solution file.
- Effect: The solution file is the same with and without time marks.

### KD-NM2

- Kind: a printed value that cannot exist.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_rmc`, lines 1337-1341; function
  `outnmea_gsv`, lines 1519 and 1522.
- C does: A course from 359.995 deg prints as `360.00`, an azimuth from 359.5 deg as `360`.
  Stored text of the C writer with made-up satellites has six such azimuths. No stored run
  has such a value.
- rtklib2 does: Prints `0.00` and `000`.
- Effect: Course and azimuth stay below 360.

### KD-NM3

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `outsols`, lines 1741-1744; `src/postpos.c`:
  function `procpos`, line 495; function `combres`, line 662.
- C does: The interval `out-nmeaintv1` holds for time marks too. A mark whose time is no
  multiple of the interval gets no sentence and no other line.
- rtklib2 does: Writes the sentences of every time mark that has a position. The interval
  holds for the epochs. An interval below 0 gives no sentences at all, as in C.
- Effect: With an interval of 10 s, five marks of a test file stay; C writes none of them.
  The marks of that file are made up.

### KD-NM4

- Kind: output that breaks the cited standard or the rule of the format.
- Defined in: `rtklib2_formats::nmea::RmcWriter::sentence` (file
  `crates/rtklib2-formats/src/nmea/rmc.rs`).
- C place: `src/solution.c`: function `outnmea_rmc`, line 1333.
- C does: Prints the mode letter `R` for a float and for a fixed RTK solution. In NMEA 0183
  `R` means fixed integers and `F` means float. The GGA sentence of the same epoch says
  float (quality 5).
- rtklib2 does: Prints `F` for a float solution and `R` for a fixed one.
- Effect: A program that reads RMC can tell float from fixed. Every float line of the
  stored RTK runs has the case.

### KD-NM5

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::nmea::RmcWriter` (file
  `crates/rtklib2-formats/src/nmea/rmc.rs`).
- C place: `src/solution.c`: function `outnmea_rmc`, lines 1323-1324.
- C does: Takes the length of the whole velocity, vertical part included, as speed over
  ground and for the limit of 1 m/s of the course.
- rtklib2 does: Takes the horizontal part for both.
- Effect: On a stored drive of 300 s the C speed is up to 4.3 knots too high, with a
  median of 0.0008 knots; 72 of 300 lines print another number. A receiver that only
  climbs has ground speed 0 and keeps its course.

### KD-NM6

- Kind: output that breaks the cited standard or the rule of the format.
- Defined in: `rtklib2_formats::nmea::gst` (file
  `crates/rtklib2-formats/src/nmea/gst.rs`).
- C place: `src/solution.c`: function `outnmea_gst`, lines 1412-1415.
- C does: When the variances north and east differ by less than 1e-6 m^2, leaves the
  covariance between them out. It prints the angle 0.000, and the deviation of the
  latitude as the longer axis even when it is the shorter one.
- rtklib2 does: Uses one formula for every solution.
- Effect: The angle and the axes are those of the error ellipse. In a stored fixed run C
  has the case in 48 of 120 lines; its axes are at most 0.5 mm off there and the true
  angle is 4 to 42 degrees away from 0. In the mode `fixed` C has the case in every line of
  the stored run. Both axes are 0.1 mm long there, so the angle says nothing.

## Option files

### KD-OF1

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `str2opt`, line 286.
- C does: Copies a text value with `strcpy` into a buffer of fixed size, with no length
  check: 64 bytes (separator, antenna type), 256 (receiver options, PPP options) or 1024
  (other texts). In a run of the C program a separator of 100 characters wrote over the
  program name of the header, and an antenna type of 300 characters or a mask text of
  2000 characters ended the program.
- rtklib2 does: Takes a text of up to 65,516 bytes. A longer value is not used and gives a
  note.
- Effect: A long value in a file does no harm. No file with such a value was seen.

### KD-OF2

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `resetsysopts`, lines 519-542.
- C does: Does not clear the texts of the signal strength masks, nor those of
  `file-ionofile`, `file-eopfile`, `file-tempdir` and `file-geexefile`. With two option
  files in one run of `rnx2rtkp`, the mask levels of the first file work with the second
  one. The four `file-` keys are read from the C source, not run.
- rtklib2 does: Each read starts from the defaults.
- Effect: A file gives the same options after any other file.

### KD-OF3

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `searchopt`, line 271.
- C does: Finds an empty key in every name (`strstr` with an empty text), so a line such
  as `=2` sets the first key, `pos1-posmode`.
- rtklib2 does: Ignores the line and gives a note.
- Effect: A line with no key changes no option.

### KD-OF4

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `loadopts`, line 353.
- C does: Reads a line into 2048 bytes. The rest of a line above 2047 bytes is read as a
  new line, and the line numbers after it are wrong.
- rtklib2 does: Reads a line of up to 65,536 bytes whole and skips a longer line with a note.
  A value of more than 65,516 bytes, counted as UTF-8, is not used.
- Effect: The end of a long line is never read as an option.

### KD-OF5

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `sysopts2buff`, line 505.
- C does: Writes the levels of a signal strength mask as whole numbers (`%.0f`): a level
  of 38.5 is saved as 38.
- rtklib2 does: Writes each level with all its digits.
- Effect: A mask stays as it is when a file is written. Read from the C source.

### KD-OF6

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `chop`, line 210.
- C does: Cuts each byte at the end of a line that `isgraph` refuses, and calls it with a
  negative number for a byte above 127, which has no defined result. In a run on macOS a
  path or a separator that ends with such a byte lost it.
- rtklib2 does: Cuts blanks and control characters only.
- Effect: A text that ends with a letter outside ASCII stays whole. A key or a word with
  such a byte after it, for example a no-break space from a web page, is taken by C and
  not by rtklib2: a note says so, and the default or an earlier value stays. Read from
  the C source.

## RINEX

### KD-GL1

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::rinex::read_nav` (file
  `crates/rtklib2-formats/src/rinex/nav.rs`).
- C place: `src/rinex.c`: function `decode_geph`, lines 1352-1357.
- C place: `src/pntpos.c`: function `gettgd`, lines 82-86; function `prange`, lines
  168-171.
- C does: C reads the RINEX 3.05 marker `.999999999999E+09` for an unknown GLONASS L1/L2
  delay as a real delay in seconds. RINEX 3.05 Table A10 defines this value as unknown.
- rtklib2 does: Reads the marker as unknown and writes `.999999999999D+09` for an
  unknown delay. The exponent letters `E`, `e`, `D` and `d` are accepted, and a known
  zero stays different from unknown.
- Effect: A reader that takes the marker as a real delay, including RTKLIB-EX 2.5.1, can
  spoil single-frequency positioning. Check the reader before you process such files.

### K8

- Kind: output that breaks the cited standard or the format rule.
- Defined in: File `crates/rtklib2-formats/src/rinex/obs.rs`.
- C place: `src/rinex.c`: function `set_index`, line 1001; function `readrnxobsb`, lines
  1108-1113, 1120-1125; function `readrnxobs`, lines 1149-1153; function
  `decode_obsepoch`, line 765.
- C place: `src/rinex.c`: function `decode_obsepoch`, lines 752-756; function
  `decode_obsdata`, lines 834, 858-926; function `convcode`, line 266; function
  `decode_obsh`, lines 409-424, 452-472; function `set_index`, line 999.
- C place: `src/rtklib.h`: constant `MAXOBS`, line 253; macros `NFREQ` and `NEXOBS`,
  lines 159, 164; fields `P`, `D` and `SNR` of `obsd_t`, lines 595-597.
- C place: `src/rtkcmn.c`: function `code2idx`, line 722; function `setstr`, line 1568.
- C does: The RINEX observation reader of C reads a type name with an unknown first
  letter as a pseudorange. It reads the records of flag 2 as observation data and the
  event lines of flag 5 as epoch lines. It counts the continuation lines of a special
  record wrongly, can drop the epoch after a flag 5 record, and keeps at most 96
  satellites in an epoch. It stores the Doppler and the signal strength as `float`
  (lines 924-925). With a blank epoch time it agrees for flags 3 to 5 and skips the line
  for flag 2. Two pseudorange types of one code of RINEX 2.11 or lower give a second
  value in an extra slot, or, outside the slots 0 to 2, the last value wins (lines
  858-926), and a build with fewer slots writes outside its array. It reads a type list
  label of the other main version, and `setstr` trims a blank type name to an empty
  string, which ends the type list. A second type of one code with a blank value and
  LLI bits writes 0.0 over the first value (lines 834, 914, 916).
- rtklib2 does: Follows the RINEX 2.11 and 3.04 documents. An unknown type gives no data
  and counts in `RinexObs::unread_values`. Special records are read as header lines or
  skipped; the time of an epoch line with flag 5 is a time mark in `RinexObs::marks`.
  An epoch has no satellite limit. Doppler and signal strength are `f64`. Of
  two types of one code it keeps the first value, also outside the slots 0 to 2 and
  when the second has a blank value with LLI bits. A type list label of the other main
  version is ignored, and a blank type name does not end the list.
- Effect: A file with such records gives data that follows the documents. The two values
  of one code in the extra slot of RINEX 2.11 are not kept: only the first value is read,
  as the positioning of C uses it. The last printed digit of a velocity from the Doppler
  can differ, and the last digit of speed or course in a RMC sentence. In each status file
  of three stored runs, 12 of 120 velocity lines differ by 0.0001 m/s (measured on macOS
  on ARM64). C drops the epoch after a time mark where the step in time changes there, as
  at a gap of the file or at the first epoch of the time span, so one computed position
  after such a mark is missing and the position of the mark is drawn from other epochs;
  rtklib2 keeps it. This case was seen only in a made-up test file (2 of 22 positions are
  missing there), in no real recording.

### D4

- Kind: a value computed from the wrong input.
- Defined in: File `crates/rtklib2-formats/src/rinex/obs.rs`.
- C place: `src/rinex.c`: function `readrnxobs`, lines 1166-1169.
- C does: The reader converts the epoch time to GPS time only when the time system is
  UTC (GLONASS). A time in BeiDou time or NavIC time stays unconverted, so a file in
  BeiDou time is read about 14 s off.
- rtklib2 does: A time system of BeiDou or NavIC gives `Error::Header`.
- Effect: No wrong time. A file in BeiDou time or NavIC time is refused.

### D7

- Kind: a value computed from the wrong input.
- Defined in: File `crates/rtklib2-formats/src/rinex/obs.rs`.
- C place: `src/rinex.c`: function `decode_obsh`, lines 465-472.
- C does: In a mixed RINEX 2 file a special record (flag 4) with `# / TYPES OF OBSERV`
  gives a new list of types. C ends the new list only for GPS (`*tobs[0][nt]=0`), so the
  other systems keep the tail of their old list.
- rtklib2 does: The new list changes the types of every system.
- Effect: No old type stays behind in a system other than GPS.

### K7

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::rinex` (file `crates/rtklib2-formats/src/rinex/mod.rs`).
- C place: `src/rtkcmn.c`: function `str2num`, lines 1576, 1583.
- C place: `src/rinex.c`: function `decode_obsh`, lines 395-402, 409-424 and 452-472;
  function `readrnxh`, lines 728-732; function `decode_obsepoch`, lines 752, 756; function
  `decode_eph`, lines 1207 and 1226-1236; function `decode_geph`, lines 1317-1319 and
  1348-1356; function `decode_seph`, line 1394; function `readrnxnavb`, lines 1416-1450,
  1479.
- C does: C reads the longest prefix that `strtod` accepts and gives 0.0 when nothing
  parses. C skips a bad epoch line, drops a record with a bad PRN or time of clock, and
  drops a record when the file ends inside it. A value outside the range of `int` is
  cast to `int` (for example `(int)data[3]`), which is undefined. A blank or very short
  line between records is read as the first line of a record. Its time of clock does not
  parse, and C goes on with the next line, unless the line is so short (0 or 1 columns
  in RINEX 2, up to 2 in RINEX 3) that `readrnxnavb` reads the time of clock from bytes
  behind its end, which the line did not set. These are old bytes of the line buffer, or
  bytes that were never set when no line came before, which has no defined result. For
  a header with no observation type list or a type count of 0 or below, C reads on with
  no observation types. For a type count so large that the file ends in the header, C
  reads the later lines as type lines up to the end of the file, the header reader
  returns 0 and no data comes from the file (read, not run).
- rtklib2 does: The reader gives an error with the line number: `Error::Record`, or
  `Error::Header` in the header. It accepts finite decimal numbers only. A file without
  `END OF HEADER` or without `RINEX VERSION / TYPE` is an error. A file with no record
  is an empty `Navigation`. A blank line between records is skipped. The observation
  reader also gives `Error::Header` for a header with no observation type list, a RINEX
  2 type count of 0 or below, and a type count so large that the file ends in the
  header. The antenna delta of an observation header is the exception: a number that is
  blank or does not parse reads as 0. C reads the start of such a text as far as it is a
  number. An `APPROX POSITION XYZ` line with such a coordinate gives no position, where C
  reads 0 for it; no file with such a line was seen in real data.
- Effect: A valid file gives the same data. A damaged file is refused and does not give
  data that C invents or reads from old buffer bytes. The defect is the cast of a value
  outside `int`; the other points are design choices.

### KD-NW4

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outnavf_n`, lines 2596-2602; function `outnavf`,
  lines 2603-2606; function `out_iono_sys`, line 2621.
- C does: C prints a navigation value with 12 digits after the point (4 in the
  ionosphere lines of the header). When these digits round up to the next power of
  ten, C prints 13 digits (5) and keeps the old exponent. The field is one column too
  wide: a reader of fixed fields gets a wrong value, and every later field of the line
  starts one column late.
- rtklib2 does: Prints such a value as `.100000000000` (`.1000`) with the next exponent.
  The field keeps the D19.12 form of the RINEX 3.05 data records (for a rounded value
  below 1E99; D12.4 in the ionosphere lines) and reads back as the rounded value.
- Effect: Only values at most 5 parts in 10^13 (5 in 10^5 in the ionosphere lines)
  below a power of ten change. Not measured on real data: no stored file of the tests
  holds such a value.

### KD-O9

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsf`, line 2363; function `outrnxobsb`,
  lines 2559, 2565, 2568, 2569.
- C does: C prints each observation value as `%14.3f` of its remainder by 1e9. A
  remainder above -1e9 and at most -999999999.9995 rounds to `-1000000000.000`, 15
  columns. The flag digits and every later field of the line start one column late: a
  reader of fixed columns takes the loss of lock flag from a digit of the value and
  cuts one digit from each later value.
- rtklib2 does: Prints a value from -1e9 to -999999999.9995 as `-999999999.999`, the
  most negative value of the F14.3 field (RINEX 3.05 section 6.7 and Table A3; RINEX
  2.11 Table A2). The field keeps 14 columns and reads back within 0.001 of the value.
  The flags stay as given: both standards also ask to set the loss of lock flag (bit 0
  in RINEX 3.05) for a clipped phase; rtklib2 does not, as the clip moves the value by
  less than one cycle.
- Effect: Only a value from -1e9 to -999999999.9995 changes here (values below -1e9:
  row KD-O10); in practice a carrier phase in cycles. Not measured on real data: no
  stored file of the tests holds such a value.

### KD-O10

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsf`, lines 2359-2370; function
  `outrnxobsb`, lines 2559, 2565, 2568, 2569.
- C does: C writes each observation value as the remainder of the value by 1e9. A value
  of 1e9 or more in size loses whole multiples of 1e9 with no loss of lock mark, also a
  positive value up to 9999999999.999 that fits the F14.3 field. A reader sees a jump
  of 1e9 cycles with no mark where the value crosses a multiple of 1e9, and a value at
  a nonzero multiple of 1e9, or less than 0.0005 past it away from zero, prints `0.000`
  or `-0.000` and reads back as missing.
- rtklib2 does: A value that fits F14.3 (from -999999999.999 to 9999999999.999) is
  written as it is; one unit past a bound is written as the bound. A carrier phase
  below -1e9 or from 1e10 is written as its remainder by 1e9, from 0.001 to
  1000000000.000, with bit 0 of the loss of lock indicator set in that epoch (RINEX
  2.11 Table A2; RINEX 3.05 section 6.7). A pseudorange, Doppler or signal strength out
  of that range is written as missing. NaN and infinity print `NaN` as before.
- Effect: Only values of 1e9 or more in size change. A reader resets the ambiguity of a
  phase in each marked epoch. Not measured on real data: no stored file of the tests
  holds such a value.

### KD-PP5

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rinex::read_obs_with` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/rinex.c`: function `saveslips`, lines 935-940; function `restslips`,
  lines 943-950.
- C does: A step or a time span leaves epochs out. C gives the slip flag of a left out
  epoch to the first kept record of the satellite, also when that record has no phase,
  and then forgets it.
- rtklib2 does: Keeps the flag until the satellite has a phase of that code again.
- Effect: A cycle slip in a left out epoch is not lost. Station files of real receivers
  hold records with no phase, so a step can meet the case.

### KD-PP6

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rinex::read_obs` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/rinex.c`: function `readrnxobs`, lines 1149-1176.
- C does: A time mark (epoch flag 5) is lost when the epoch after it is left out by the
  step or the span, when a second mark follows it, and when no epoch follows it.
- rtklib2 does: Keeps each mark inside the span, also one behind the last epoch.
- Effect: No mark is lost. The stored observation file of the tests with marks has one
  mark behind its last epoch. Its marks are made up, not from a receiver.

### KD-PP7

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::rinex::read_obs` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/rinex.c`: function `readrnxobs`, lines 1150, 1167-1170.
- C does: In a file with GLONASS time C converts the epoch times to GPS time, but not the
  time of a mark.
- rtklib2 does: Converts both.
- Effect: A mark has the time system of the epochs. Read from the C source; no real file
  with such a mark was seen.

### KD-PP17

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::rinex::read_obs` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/rinex.c`: function `decode_obsdata`, lines 826-836; function
  `readrnxobsb`, lines 1101-1127.
- C does: A file ends inside the record of the last satellite of its last epoch. C keeps
  the epoch and takes the start of a cut number as the number.
- rtklib2 does: Drops that epoch, when the last line has no line end and stops inside the
  satellite id or inside a value.
- Effect: A solution can have one line less, the last one. Seen on files that were cut for
  a test; no stored file is cut.

## RTCM 3

### KD-RE6

- Kind: a field read from or written to the wrong place.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/eph.rs`.
- C place: `src/rtcm3.c`: function `decode_type1020`, lines 922-924.
- C place: `src/rtcm3e.c`: function `encode_type1020`, lines 967-969.
- C does: C reads the 2 bits `M` of message 1020 right after `FT`, which are the top
  bits of the day number `NT`.
- rtklib2 does: Reads `M` from its own field after the 11 bits of `NT`, in the field
  order of RTCM 10403, the order that the C encoder also writes.
- Effect: The status flags of a decoded record, the RINEX 3.05 navigation flags and
  re-encoded messages can change.

### KD-RW7

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: macros `ROUND` and `ROUND_U`, lines 62-63; function
  `encode_type1020`, line 912.
- C place: `src/rtkcmn.c`: function `setbits`, lines 878-882.
- C place: `src/rtcm3e.c`: functions `encode_type1020`, `encode_type1045` and
  `encode_type1046`, lines 900, 1168 and 1238.
- C does: C casts an ephemeris value that is NaN or infinite, or outside the range of
  the 32-bit integer (unsigned for `e` and the square root of `a`), to an integer. The
  result of such a cast is undefined. A value that fits the integer but not its field
  is written as its low bits, and in a signed field the sign bit of the value
  (`setbits`). A week or a GLONASS channel so near the `int` limits that the integer
  arithmetic overflows is undefined in C too.
- rtklib2 does: A value that is NaN or infinite, or outside the range of the 32-bit
  integer (unsigned for `e` and the square root of `a`), gives an error and no frame. A
  value that fits the integer but not its field is written as C writes it. A week or a
  GLONASS channel near the `int` limits keeps the low bits of the exact result.
- Effect: No frame with a made-up value is written.

### KD-RW8

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: function `encode_type1020`, lines 929-930.
- C place: `src/rtcm3.c`: function `decode_type1020`, line 938.
- C does: C writes the bit `ln` (third string) of message 1020 from bit 2 of the health,
  the bit of `Cn_a`.
- rtklib2 does: Writes `ln` from bit 3 of the health, the bit where the decoder puts it.
- Effect: A decoded record is written back with its own `ln`. In C a record with `Cn_a`
  1 gives `ln` 1 and the `ln` of the record is lost.

### KD-RW9

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: function `gen_msm_index`, lines 2024-2025; function
  `gen_msm_sig`, line 2089.
- C does: C numbers the MSM cells from 1 and skips cell ID 64: its values become
  invalid, its metadata can be uninitialized, and the epochs that follow miss its state
  update.
- rtklib2 does: Processes cell 64 with the same rules as the cells 1 to 63.
- Effect: A valid active cell 64 keeps its measurements.

### KD-RW10

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: macro `ROUND`, line 62; function `gen_msm_sat`, lines
  2052-2055; function `gen_msm_sig`, lines 2092, 2099-2100; function `encode_msm_cnr`,
  line 2389; function `encode_msm_cnr_ex`, line 2399.
- C does: C casts a non-finite or too large MSM or legacy observation value to an
  integer (undefined). With a phase-offset reset and wavelength 0, C divides zero by
  zero.
- rtklib2 does: A non-finite MSM value is missing, a legacy value outside the integer
  range gives an error and changes no frame or history, and a reset with wavelength 0
  keeps the offset at zero and writes an invalid fine phase.
- Effect: No undefined cast and no NaN reaches an encoded frame.

### KD-RW11

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: function `gen_msm_sig`, lines 2094, 2099-2108.
- C does: C subtracts a retained phase offset from a zero residual also for a source
  with no carrier phase or no wavelength, and so can write a phase without a source
  measurement.
- rtklib2 does: A source slot with no usable phase or wavelength gives no fine phase.
  Another measured slot that maps to the same cell still supplies its phase.
- Effect: No phase is encoded from a retained offset alone. A made-up test shows the
  case; no claim is made that real data holds it.

### KD-RW12

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: macro `ROUND`, line 62; function `encode_msm_rate`, lines
  2406-2426.
- C place: `src/rtcm3.c`: function `decode_msm5`, line 2480; function `decode_msm7`,
  line 2605.
- C does: C accepts a fine phase-range rate of MSM5 and MSM7 up to 1.6384 m/s in size
  and rounds it to units of 0.0001 m/s. A rate that rounds to +16384 is written in the
  15-bit field as bits 0x4000, and a rate that rounds to -16384 is written as -16384.
  A decoder reads both as the invalid mark, so the Doppler of that signal is lost.
- rtklib2 does: Writes such a rate as +16383 or -16383, the largest values of the field.
  The error is at most 0.0001 m/s. A rate above 1.6384 m/s in size, or 0, is invalid
  as in C.
- Effect: Only a fine rate less than 0.00005 m/s inside +-1.6384 m/s changes. It needs
  two signals of one satellite whose range rates differ by more than 1.1 m/s. Not
  measured on real data: no stored frame of the tests holds such a value.

### KD-RW13

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: macro `ROUND`, line 62; function `gen_obs_gps`, lines
  284-285; function `gen_obs_glo`, lines 333-334; functions `encode_type1002`, line 436,
  `encode_type1004`, lines 516, 521, `encode_type1010`, line 699, `encode_type1012`,
  lines 781, 786; function `encode_msm_cnr`, lines 2384-2393; function
  `encode_msm_cnr_ex`, lines 2395-2404.
- C place: `src/rtcm3.c`: functions `decode_type1002`, line 358, `decode_type1004`,
  lines 410, 415, `decode_type1010`, line 665, `decode_type1012`, lines 715, 720,
  `decode_msm4`, line 2412, `decode_msm5`, line 2476, `decode_msm6`, line 2534,
  `decode_msm7`, line 2601.
- C does: C rounds the signal strength to the step of its field (1 dB-Hz in MSM4 and
  MSM5, 0.0625 dB-Hz in MSM6 and MSM7, 0.25 dB-Hz in 1002, 1004, 1010 and 1012) and
  writes the low bits of the result. A value from 63.5 dB-Hz (MSM4, MSM5), 63.96875
  dB-Hz (MSM6, MSM7) or 63.875 dB-Hz (1002, 1004, 1010, 1012) wraps: 64 dB-Hz is read
  back as 0, which means not computed, and 65 dB-Hz as 1 dB-Hz (MSM4, MSM5). A value
  that rounds to one step below zero is read back as the largest value (63, 63.9375 or
  63.75 dB-Hz).
- rtklib2 does: Writes a value above the field as its largest value (63, 63.9375 or
  63.75 dB-Hz) and a value that rounds below zero as 0 (not computed). A value whose
  rounding does not fit a 32-bit integer stays as in row KD-RW10.
- Effect: Only a signal strength of 63.5 dB-Hz or more, or one that rounds below zero,
  changes. Not measured on real data: no stored frame of the tests holds such a value.

### KD-RW14

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::Rtcm3Encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: macro `ROUND`, line 62; function `cp_pr`, lines 239-242;
  function `gen_obs_gps`, lines 265-268, 275-278; function `gen_obs_glo`, lines
  313-316, 323-327; functions `encode_type1001`, line 396, `encode_type1002`, line 433,
  `encode_type1003`, lines 472, 476, `encode_type1004`, lines 513, 519,
  `encode_type1009`, line 658, `encode_type1010`, line 696, `encode_type1011`, lines
  736, 740, `encode_type1012`, lines 778, 784.
- C place: `src/rtkcmn.c`: function `setbits`, lines 878-882.
- C place: `src/rtcm3.c`: function `adjcp`, lines 235-242; functions
  `decode_type1002`, lines 375-378, `decode_type1004`, lines 432-435, 443-446,
  `decode_type1010`, lines 679-683, `decode_type1012`, lines 734-738, 746-750.
- C does: In messages 1001 to 1004 and 1009 to 1012, C folds the phase minus the L1
  pseudorange into 1500 cycles with a remainder that keeps the sign, so a difference
  below -750 cycles gives a result from -2250 to -750 cycles. It rounds the result to
  units of 0.0005 m and writes the low 20 bits with the sign bit set. A result below
  the field (below -1377.57 cycles on GPS L1, -1073.43 on GPS L2, about -1401 on
  GLONASS G1 and -1090 on G2) wraps: a decoder reads the phase 262.144 m too high, up
  to whole steps of 1500 cycles (a step that is not a whole number of cycles), with no
  invalid mark. Below about -2147 cycles on GPS L2 and -2179 on G2 the step is
  524.288 m. A result that rounds to exactly -524288 or -1048576 units is the invalid
  mark, and the phase is lost.
- rtklib2 does: Writes the C result when it fits the field. A result that would be the
  invalid mark or below the field gets 1500 cycles more before the rounding, so it
  lies above -750 cycles and below +427 cycles (+123 on GPS L1), inside the field, and
  decoders give the phase back up to whole steps of 1500 cycles, as for any rollover.
- Effect: Only a phase whose fold result lies at or below the field edge changes.
  Real data reach it: read from the C and Rust sources and a model of the C fold (the C
  program was not run). The model counts the GPS L1 and L2 phase fields of records with
  a C1 range (event records skipped) whose field by the C fold lies at or below the
  edge of the field, the invalid mark included. The stored public RINEX files
  `testdata/rinex/07590920.05o` and `30400920.05o` (GSI stations, 2005, from the RTKLIB
  test data; phase not aligned to the range) give 1268 of 1868 and 1461 of 2075 such
  fields. No stored frame of the tests holds such a value.

### KD-RC1

- Kind: data loss or damage of a file.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/frame.rs`.
- C place: `src/rtcm.c`: function `input_rtcm3`, lines 296-302; function `input_rtcm3f`,
  lines 343-347.
- C does: After a frame with a wrong CRC the C stream reader drops the whole frame, so a
  good frame inside the bytes of a false start is lost.
- rtklib2 does: Searches again from the byte after the 0xD3.
- Effect: No good frame is lost behind a false frame start. The file reader of C does
  the same when its rewind succeeds inside the current input.

### KD-RC2

- Kind: a field read from or written to the wrong place.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/frame.rs`.
- C place: `src/rtcm3.c`: function `decode_rtcm3`, line 2729; function
  `decode_head1001`, line 307; function `decode_head1009`, line 613; function
  `decode_msm_head`, line 2285.
- C does: A frame with a good CRC and a payload under 2 bytes (for example the
  keep-alive `D3 00 00 47 EA 4B`) gets its message number from bits that run into the
  CRC. C decodes no data, but for an observation or MSM number it also clears a finished
  epoch.
- rtklib2 does: Drops such a frame and counts it in `short_frames` and its bytes in
  `skipped_bytes`. The finished epoch stays until the next observation message clears
  it.
- Effect: The message number is never read from the CRC.

### KD-RC4

- Kind: undefined behaviour, crash or hang.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/station.rs`.
- C place: `src/rtcm3.c`: function `decode_type1007`, lines 543-564; function
  `decode_type1008`, lines 576-601.
- C place: `src/rtklib.h`: field `antdes` of type `sta_t`, line 906; constant `MAXANT`,
  line 291.
- C does: A text count of 64 or more writes the end mark past the 64 bytes of the
  station field `antdes`.
- rtklib2 does: A count of 64 or more gives the same text as a count from 31 to 63.
- Effect: No write past the field.

### KD-RM1

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::rtcm3` (file `crates/rtklib2-formats/src/rtcm3/msm.rs`).
- C place: `src/rtcm3.c`: function `save_msm_obs`, lines 2222, 2237-2238, 2244-2245.
- C does: A GLONASS satellite id above 32 reads (and with extended information of 13 or
  less writes) outside the channel table `glo_fcn`.
- rtklib2 does: Ignores such an id.
- Effect: No access outside the table. C uses no value of such a satellite, so no output
  changes.

### KD-RW2

- Kind: undefined behaviour, crash or hang.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/encoder.rs`.
- C place: `src/rtcm3e.c`: function `set38bits`, line 98.
- C does: For messages 1005 and 1006 C converts `floor(value/64.0)` to `int`, which is
  undefined for a coordinate that does not fit the 38-bit field.
- rtklib2 does: A coordinate that is not finite or is outside the 38-bit field gives
  `Error::Rtcm3`.
- Effect: No undefined conversion.

### KD-RW3

- Kind: undefined behaviour, crash or hang.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/encoder.rs`.
- C place: `src/rtcm3e.c`: macro `ROUND`, line 62; function `encode_type1230`, line
  2628.
- C does: A GLONASS code-phase bias that is NaN, infinite or too large goes through
  `ROUND`, which is undefined, so the value depends on compiler and CPU.
- rtklib2 does: Writes -32768 (invalid).
- Effect: The bytes are the same on every system.

### KD-RW4

- Kind: undefined behaviour, crash or hang.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/encoder.rs`.
- C place: `src/rtcm.c`: function `init_rtcm`, lines 76-86.
- C does: `init_rtcm` sets neither the GLONASS alignment flag nor the four biases, so a
  1230 message before any station data writes what the memory holds.
- rtklib2 does: A new encoder has the flag off and the four biases 0.
- Effect: A defined message.

### KD-RC7

- Kind: undefined behaviour, crash or hang.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/options.rs`.
- C place: `src/rtcm3.c`: function `test_staid`, line 283; function `decode_type1019`,
  line 875.
- C place: `src/rtkcmn.c`: function `getcodepri`, lines 834-837.
- C place: `src/rtklib.h`: field `opt` of type `rtcm_t`, line 1003; field `rcvopt` of
  type `rnxopt_t`, line 1172.
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, line 472.
- C place: `src/convrnx.c`: function `gen_strfile`, line 190.
- C place: `src/streamsvr.c`: function `strconvnew`, line 114.
- C does: C finds each option with `strstr` or `sscanf` anywhere in the text and ignores
  the rest. It copies the text into a buffer of 256 bytes with no length check:
  `convbin` with `strcpy` of the value of `-ro` into `rcvopt` (`convbin.c`, line 472)
  and of the receiver option into the RTCM option (`convrnx.c`, line 190), and `str2str`
  with `sprintf(conv->rtcm.opt,"-EPHALL %s",opt)` (line 114). The other unbounded copies
  of option texts in `convbin` are the row KD-CB1.
- rtklib2 does: Reads the text word by word. A word that C ignores or reads in part
  gives `Error::ReceiverOption` with the word. A text of any length is read.
- Effect: A text of 256 bytes or more in `convbin`, and of 248 bytes or more in
  `str2str` (after the prefix `-EPHALL `, `src/streamsvr.c` line 114), has no defined
  result in C. Every shorter text that is accepted gives the result of C.

### KD-RS1

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::SsrMessage` (file
  `crates/rtklib2-formats/src/rtcm3/ssr.rs`).
- C place: `src/rtcm3.c`: function `decode_ssr7`, line 2031.
- C does: Before a phase bias of a message with an RTCM number, asks for 49 bits that are
  left, but a bias has 32. The last bias of the last satellite of a message is lost. The
  message of the IGS is not affected.
- rtklib2 does: Asks for 32 bits.
- Effect: One phase bias more in each such message. No engine uses phase biases, so no
  position changes. Seen with made-up messages only.

### KD-RS2

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::SsrMessage` (file
  `crates/rtklib2-formats/src/rtcm3/ssr.rs`).
- C place: `src/rtcm3.c`: function `decode_ssr8`, lines 2100-2101.
- C does: In the loop over the layers of message 1264, clears the coefficients of all
  layers for each layer.
- rtklib2 does: Keeps the coefficients of each layer.
- Effect: A message of one layer gives the same values. Of 2 to 4 layers C keeps the last
  one and has 0 for the others. Seen with made-up messages only.

### KD-RS3

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::rtcm3::SsrMessage` (file
  `crates/rtklib2-formats/src/rtcm3/ssr.rs`).
- C place: `src/rtcm3.c`: function `decode_ssr8`, lines 2069-2108.
- C does: Tests no length of the head of message 1264 and of its coefficients, and reads
  bytes of the buffer that are of an earlier message.
- rtklib2 does: Refuses a message that is too short for its head or its layers. The time
  of the decoder stays.
- Effect: A whole message gives the same values. A short one gives an error where C gives
  numbers. Seen with made-up messages only.

### KD-RS4

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::rtcm3::SsrMessage` (file
  `crates/rtklib2-formats/src/rtcm3/ssr.rs`).
- C place: `src/rtklib.h`: type `vtec_t`, lines 770-771.
- C place: `src/rtcm3.c`: function `decode_ssr8`, lines 2106 and 2113.
- C does: A layer of degree or order 16, which the message can hold, is written past
  arrays of 16 values.
- rtklib2 does: Keeps 17 values, degree and order 0 to 16.
- Effect: Up to degree and order 15 the values are the same. Seen with made-up messages
  only.

### KD-RS5

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::rtcm3::SsrMessage` (file
  `crates/rtklib2-formats/src/rtcm3/ssr.rs`).
- C place: `src/rtcm3.c`: function `decode_type4076`, lines 2663-2724.
- C does: Passes no subtype 201 of message 4076, the VTEC message of the IGS, to the VTEC
  decoder, which has its form.
- rtklib2 does: Reads it as message 1264.
- Effect: An ionosphere correction where C has none. No engine uses it, so no position
  changes. A conversion takes the message as data: it ends a call and moves the time of
  the stream. Seen with made-up messages only.

## UBX

### KB1

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::navmsg::beidou` (file
  `crates/rtklib2-formats/src/navmsg/beidou.rs`).
- C place: `src/rcvraw.c`: function `decode_bds_d1_eph`, lines 614-616; function
  `decode_bds_d2_eph`, lines 802-806; function `decode_frame_eph`, lines 1086-1087.
- C does: When `toes` and the time of week of the transmission are more than half a week
  apart, C gives `week - 1` where the right answer is `week + 1` (and the other way).
  This is the opposite of its own GPS rule.
- rtklib2 does: Uses the one function `week_of_toe`, as GPS, QZSS and Galileo do.
- Effect: `toe`, `toc` and the week differ by two weeks from C at a week rollover. The
  transmission time is equal.

### KB2

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::navmsg::beidou` (file
  `crates/rtklib2-formats/src/navmsg/beidou.rs`).
- C place: `src/rcvraw.c`: function `decode_bds_d2_eph`, lines 736, 796; function
  `decode_bds_d1_eph`, line 578.
- C does: C reads the high part of the BeiDou D2 eccentricity with the sign
  (`merge_two_s`), while D1 reads it unsigned. The bits are the right ones; the sign is
  wrong.
- rtklib2 does: Reads the D2 eccentricity as an unsigned number.
- Effect: The two differ only for an eccentricity of 0.25 or more. The case was not
  measured on real data.

### KB3

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::navmsg::beidou` (file
  `crates/rtklib2-formats/src/navmsg/beidou.rs`).
- C place: `src/rcv/ublox.c`: function `decode_cnav`, lines 1069, 1075, 1093.
- C place: `src/rcvraw.c`: function `decode_bds_d1_eph`, line 600; function
  `decode_bds_d1_ion`, lines 625-643.
- C place: `src/rcvraw.c`: functions `decode_bds_d1_utc` and `decode_bds_d2_utc`, lines
  645-665 and 813-834.
- C place: `src/rtklib.h`: field `subfrm` of `raw_t`, line 1259.
- C does: For BeiDou D2 page 102 C writes 38 bytes past the end of the row of the
  satellite (the row has 380 bytes), into row 0 of the next satellite number. C also
  decodes the BeiDou UTC values.
- rtklib2 does: Does not copy the page into another satellite row, and gives no BeiDou
  UTC values.
- Effect: The ephemeris and ionosphere events of the next satellite no longer depend on
  a page of a GEO satellite.

### KD-UF1

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::ubx` (file `crates/rtklib2-formats/src/ubx/mod.rs`).
- C place: `src/rcv/ublox.c`: function `decode_ubx`, lines 1374-1377; function
  `input_ubx`, lines 1447-1458; function `input_ubxf`, lines 1480-1492.
- C does: After a length above the limit C discards six header bytes. After a wrong
  checksum it discards the whole candidate. A frame with a good checksum inside these
  bytes is lost.
- rtklib2 does: `FrameReader` searches again one byte after the rejected first sync
  byte. An incomplete candidate within the limit still waits for its declared length.
- Effect: A good frame inside the bytes of a rejected candidate is kept. A damaged
  payload is not repaired.

### KD-NT1

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::ubx::nav_time` (file
  `crates/rtklib2-formats/src/ubx/nav_time.rs`).
- C place: `src/rcv/ublox.c`: function `decode_navsol`, lines 559-562; function
  `decode_navtime`, lines 578-581.
- C does: The NAV-SOL and NAV-TIMEGPS decoders have no length test and read the bytes of
  the buffer after the payload.
- rtklib2 does: A payload below 12 bytes gives `Error::Ubx`, and the decoder counts it
  in `bad_messages`. A longer payload is accepted and the bytes after byte 11 are
  ignored.
- Effect: No read past the payload.

### KD-TM1

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::ubx::tim` (file
  `crates/rtklib2-formats/src/ubx/tim.rs`).
- C place: `src/rcv/ublox.c`: function `decode_timtm2`, lines 1329-1338.
- C does: The TIM-TM2 decoder has no length test and reads the bytes of the buffer after
  the payload.
- rtklib2 does: A payload below 28 bytes gives `Error::Ubx` and is counted in
  `bad_messages`. The decoder gives no event for a payload of 27 bytes. A longer payload
  is accepted.
- Effect: No read past the payload.

### K3 (UBX RXM-RAWX)

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rtkcmn.c`: function `gpst2time`, lines 1676, 1677.
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 407, 443.
- C does: A time of week outside +-1E9 s becomes 0 and the loop runs and updates the
  state. A NaN passes the test and its cast to `int` is undefined.
- rtklib2 does: A time of week that is not finite or is outside +-1E9 s gives no epoch
  and changes no state.
- Effect: No undefined cast and no wrong epoch.

### KD-U6-1

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::ubx::rxm_raw` (file
  `crates/rtklib2-formats/src/ubx/rxm_raw.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, line 320.
- C does: C tests `raw->len<12+24*nsat`, where `raw->len` is the payload plus 8. It
  accepts a payload 4 bytes short and reads past it.
- rtklib2 does: A payload below `8 + 24 * numSV` bytes gives `Error::Ubx` and is counted
  in `bad_messages`.
- Effect: No read past the payload.

### KD-U6-2

- Kind: a field read from or written to the wrong place.
- Defined in: `rtklib2_formats::ubx::rxm_sfrb` (file
  `crates/rtklib2-formats/src/ubx/rxm_sfrb.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmsfrb`, line 1286.
- C does: C tests `raw->len<42`, where `raw->len` is the payload plus 8. It accepts a
  payload from 34 bytes and reads past it.
- rtklib2 does: A payload below 42 bytes gives `Error::Ubx` and is counted in
  `bad_messages`. A longer payload is accepted and the bytes after the words are
  ignored.
- Effect: No read past the payload.

### K5 (UBX RXM-RAWX)

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 457, 495-497, 509, 516,
  542.
- C place: `src/rinex.c`: function `outrnxobsf`, line 2363.
- C place: `src/convrnx.c`: function `update_halfc`, lines 672, 679-703.
- C does: A pseudorange, phase or Doppler that is NaN or infinite is kept. A NaN phase
  passes the tests, gets `LLI_HALFC` when the half cycle is not valid, takes a waiting
  slip flag, and `convbin` writes `nan` in the RINEX field.
- rtklib2 does: Such a value is not there (`None`), and the BeiDou GEO shift and the LLI
  rules see it as a phase of 0.0.
- Effect: Differs only for a message with such a value: through the slip flag of the
  next valid phase of that slot and, with the half-cycle correction, at other epochs of
  a span. This page does not claim that real data holds a non-finite value.

### KD-U6-6

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::ubx::rxm_raw` (file
  `crates/rtklib2-formats/src/ubx/rxm_raw.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, lines 342-344.
- C place: `src/rinex.c`: function `outrnxobsf`, line 2363.
- C place: `src/convrnx.c`: function `update_halfc`, line 672.
- C place: `src/streamsvr.c`: function `raw2rtcm`, lines 138-148.
- C place: `src/rtcm3e.c`: function `gen_msm_sig`, lines 2080-2112.
- C does: A pseudorange, phase or Doppler that is NaN or infinite is kept, and `convbin`
  writes `nan` in the RINEX field.
- rtklib2 does: Such a value is `None`.
- Effect: Differs for a message with such a value and, with the half-cycle correction,
  at other epochs of a span. Stream conversion can carry the changed phase into the
  encoder history that follows. This page does not claim that real data holds a
  non-finite value.

## Converter

### KD-C1

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::convert::write` (file
  `crates/rtklib2-formats/src/convert/write.rs`).
- C place: `src/convrnx.c`: function `closefile`, lines 917-933.
- C place: `src/rinex.c`: function `outrnx_glo_fcn`, lines 2183-2206.
- C does: C rewrites the headers when it closes a file. Fewer final GLONASS channels can
  shorten the header and leave stale header bytes before the observations.
- rtklib2 does: Writes each header once with its final values.
- Effect: No stale header bytes stay in a RINEX file.

### KD-CW3

- Kind: a value computed from the wrong input.
- Defined in: `rtklib2_formats::convert::write` (file
  `crates/rtklib2-formats/src/convert/write.rs`).
- C place: `src/rcv/ublox.c`: function `decode_timtm2`, lines 1351-1355.
- C place: `src/convrnx.c`: function `convobs`, lines 1083-1085.
- C does: With `-sortsats` C keeps the time mark in the first slot of the observation
  data and the sort moves it with its satellite, so C writes the mark of an older
  message or none.
- rtklib2 does: Writes the mark of the last TIM-TM2 message, as without the option.
- Effect: The time mark record does not depend on `-sortsats`.

### KD-CW4

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::convert::write` (file
  `crates/rtklib2-formats/src/convert/write.rs`).
- C place: `src/convrnx.c`: function `resolve_halfc`, lines 743-748.
- C does: With `-halfc` C adds or subtracts half a cycle also for a signal that the
  receiver sent with no phase, and writes +0.500 or -0.500 cycles where the run without
  the option has a blank.
- rtklib2 does: Keeps the phase blank.
- Effect: No phase is made for a signal that has none. This case is not seen in the real
  data of the tests; a made-up copy of a log shows it.

### KD-CW5

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::convert::write` (file
  `crates/rtklib2-formats/src/convert/write.rs`).
- C place: `src/rtcm.c`: function `init_rtcm`, lines 108, 118.
- C place: `src/convrnx.c`: function `convnav`, lines 1142-1148.
- C does: C sets the SBAS list of the RTCM state to NULL with zero records and then
  dereferences it when it writes navigation data from RTCM message 1019.
- rtklib2 does: Skips generic SBAS records from RTCM 1019 in the navigation writer and
  in the storage of the approximate position. The UBX type 9 route stays supported.
- Effect: No undefined access. This path has no output of C to compare.

### KD-CI2

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_formats::convert` (file
  `crates/rtklib2-formats/src/convert/mod.rs`).
- C place: `src/rcv/ublox.c`: function `input_ubxf`, lines 1473-1489.
- C does: `input_ubxf` does not resume a short header or body read at the old offset, so
  it can lose the cut frame and the data after it.
- rtklib2 does: UBX inputs are read in the given order. At natural end of file an
  incomplete frame is kept and replayed with the next bytes, also from an input with no
  complete frame. An explicit end-time stop drops unread bytes.
- Effect: A frame cut by the end of one input is not lost. Time-screened state and the
  approximate position follow the selected input history, so they can differ from one
  whole-file run, as in aligned C inputs.

## Streams and stream server

### KD-TC4

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `setsock`, lines 1019-1026; function `send_nb`, line
  1140.
- C place: `src/streamsvr.c`: function `strsvrthread`, lines 503-554; function
  `strsvrstop`, line 751.
- C does: C writes to a TCP client socket with a blocking `send` and no send timeout.
  `send_nb` first asks `select`: a client whose socket is full gets nothing of the block
  and stays. When `select` reports room and the block does not fit, C waits in `send`
  until that client reads, and the whole stream server waits with it, also at its stop
  (source read; the case of a socket with a little room is not checked by a run).
- rtklib2 does: Waits for such a client at most the timeout of the options (10 s by
  default), then closes that client. Other clients and streams go on.
- Effect: A stuck client no longer blocks the server.

### KD-S13

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `writefile`, line 922; function `readfile`, lines
  864, 874; function `writefile`, lines 934-941.
- C does: C keeps a file position in a `long`. Where `long` has 32 bits (Windows, 32-bit
  Linux and Android) `ftell` fails past 2 GiB: each tag record after that gets the
  position -1 and a replay reads no byte past 2 GiB.
- rtklib2 does: Writes and reads true file positions on every system.
- Effect: A time tag file past 2 GiB replays. A record of 4 bytes still holds only the
  low 32 bits of a position above 4 GiB: the stream writer cuts the position to its low
  32 bits, as C, before it encodes the record. The format function
  `rtklib2_formats::timetag::encode_record` refuses a position that does not fit 4
  bytes.

### KD-CM4

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::command` (file `crates/rtklib2-stream/src/command.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `readcmd`, lines 234-244.
- C place: `src/rtklib.h`: constant `MAXRCVCMD`, line 297.
- C place: `src/stream.c`: function `gen_hex`, lines 3203-3215; function `strsendcmd`,
  lines 3247-3256, 3287.
- C place: `src/streamsvr.c`: function `periodic_cmd`, lines 460-465.
- C does: Oversized sections, lines and HEX lists overflow fixed buffers of C or are
  sent as a cut prefix.
- rtklib2 does: They fail: 4095 bytes per section, 1021 bytes per text payload, 1023
  bytes per escape or periodic line, 256 HEX bytes.
- Effect: No overflow and no cut command.

### KD-S6

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `openserial`, lines 387, 390, 460.
- C does: C copies the text before the first `:` into `port[128]` with no length check
  and on Unix opens `/dev/` and at most 122 bytes of it.
- rtklib2 does: Opens `/dev/` and the whole text.
- Effect: No overflow of the port name buffer.

### KD-S10

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `readfile`, lines 848, 874-875.
- C does: The target tick of a replay is cast from `double` to `uint32_t`, which is
  undefined for -1 or less (for example a negative speed `::x`) and for 4294967296 or
  more. The difference of a record position is converted from `long` to `int`, which can
  overflow.
- rtklib2 does: The target tick is cut to 0 or to 4294967295. No byte is read for a
  record position before the read position.
- Effect: No undefined conversion.

### KD-S12

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `openfile_`, lines 624, 632, 635; function
  `swapfile`, lines 760-768, 771; function `swapclose`, line 782; function `writefile`,
  lines 911-917, 919.
- C does: After a failed open at a swap of an output file C writes nothing at the writes
  that follow, closes the old time tag file twice, or keeps a pointer to a closed new
  data file and writes to it. All are undefined.
- rtklib2 does: The write gives `Err`, the state is `Error`, and each following `write`
  gives `Err`.
- Effect: No double close and no write to a closed file.

### KD-SV1

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrstart`, lines 675-700.
- C place: `src/stream.c`: function `openfile_`, lines 613, 628-674, 653, 672; function
  `openfile`, line 733; function `swapfile`, lines 752-775.
- C does: C checks and opens stream by stream. It refuses only an output whose path text
  equals the input text, and it opens the logs with no check. So C empties the input
  file when an output or a log names it by another text (`./a`, a relative path, a
  link), lets two outputs or logs write one file, and has emptied earlier outputs when
  the next output fails its check.
- rtklib2 does: The start checks all paths before it opens any stream. An output that
  names the input gives `Error::OutputPath`. Two other streams or logs that name one
  file give `Error::SameFile`. Files are compared by identity (device and inode on Unix,
  canonical path elsewhere), also the `.tag` files. The names of swaps after the first
  (`::S`) are not checked, as in C.
- Effect: No input file is emptied and no two streams write one file. A path that names
  no regular file, or two file systems that show one file, are not found by the compare.

### KD-S9

- Kind: data loss or damage of a file.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `openfile_`, lines 660-662; function `statefile`,
  line 788; function `readfile`, lines 854-861, 879; function `writefile`, lines
  919-941, 945-953.
- C does: `writefile` writes the tag record (tick and position) after every `fwrite` of
  a block, whatever its result (lines 919-941), so after a failed or short write a tag
  record can name a block that is not in the file. C does not check the result of
  `fread` and `fwrite` of a file or of standard output either: the count is returned,
  maybe 0, and the state stays 2. A failed read of the time tag file in a replay is
  taken as its end.
- rtklib2 does: Gives `Err`, the state `Error` and the error text in `message()`. Each
  following `read` and `write` gives `Err` of the same kind and text. A part of the
  bytes may be written before the `Err`. A failed write of the tag header is an open
  error with the name of the tag file.
- Effect: A write error is seen by the caller, and no tag record is written for a block
  that failed.

### KD-SV8

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrinit`, lines 585-587; function
  `strsvrstart`, lines 703-708.
- C place: `app/consapp/str2str/str2str.c`: constant `MAXSTR`, line 39; function `main`,
  lines 284, 290-296, 307, 375-378, 416.
- C does: Before the threads start C writes 0 bytes to every stream and waits 100 ms
  after the input and each output, and once more for a stream of no kind. With 4 outputs
  the stream of no kind lies past the end of the arrays of `str2str`, which is
  undefined.
- rtklib2 does: Each output whose path is a file or a UDP client gets the write of 0
  bytes (the first write of a file, a first time tag record at position 0, one empty UDP
  datagram). The server waits 100 ms after the input and each output, and once more at
  the end. The other stream kinds get only the wait.
- Effect: The first read follows these waits, so a replay (`::T`) may take more records
  in the first read. No access past the arrays. The defect is the access past the
  arrays; the waits are as in C.

## NTRIP

### KD-N1

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_formats::ntrip` (file `crates/rtklib2-formats/src/ntrip.rs`).
- C place: `src/stream.c`: constant `NTRIP_MAXRSP`, line 111; function `recv_nb`, lines
  1104-1116; function `readtcpcli`, lines 1524-1532; function `rspntrip_s`, line 1667;
  function `rspntrip_c`, line 1724; function `waitntrip`, line 1755; function
  `rsp_ntripc`, line 1962.
- C does: C reads at most 32767 bytes of an answer (`NTRIP_MAXRSP-1`), so its test
  `nb>=NTRIP_MAXRSP` never holds. C then asks for 0 bytes. When more bytes come or the
  peer closes, `recv` gives 0, which C takes as a close; else C waits for the inactivity
  timeout (`toinact`, default 10000 ms; it never ends when that timeout is 0).
- rtklib2 does: `client_answer` and `server_answer` give `Refusal::TooLong` at once when
  32767 bytes came with no status. The caster limit is the same as in C: reject with no
  answer at 32767 bytes.
- Effect: The wait for an answer ends at once when 32767 bytes came with no status.

### KD-N5

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_formats::ntrip` (file `crates/rtklib2-formats/src/ntrip.rs`).
- C place: `src/stream.c`: function `reqntrip_s`, lines 1598-1600; function
  `reqntrip_c`, lines 1617-1618; function `openntrip`, line 1796.
- C place: `app/consapp/str2str/str2str.c`: array `help`, lines 73-74.
- C does: C writes the mountpoint, agent, proxy URL, server password and `STR` text into
  the request with `sprintf`, so a CR or an LF makes extra header lines. A user of
  `str2str` reaches it with a CR or LF in the mountpoint of an `ntrip://` path, or in
  the mountpoint, password or `str` part of an `ntrips://` path (lines 73-74).
- rtklib2 does: `client_request` and `server_request` give `Error::NtripRequest` when
  such a text holds a CR, an LF or a 0 byte. User and password of a client go base64
  coded and are not checked, as in C.
- Effect: No header injection.

### KD-NC9

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `recv_nb`, lines 1104-1116; function `waittcpcli`,
  lines 1505-1510; function `readtcpcli`, lines 1524-1532; function `rspntrip_c`, lines
  1724-1730; function `waitntrip`, lines 1745, 1755; function `openntrip`, line 1779.
- C does: An answer of 32767 bytes with no status never reaches the text `response
  overflow`: the buffer stays full and nothing clears it, so each connection ends as
  `disconnected` or `timeout`, and no answer is judged again until the stream is opened
  again (read from the code, not checked by a run).
- rtklib2 does: `NtripClientStream` gets the text `response overflow` from
  `Refusal::TooLong` (see KD-N1), drops the answer bytes and connects again after the
  reconnect interval.
- Effect: No byte of correct data differs.

### KD-CAS5

- Kind: output that breaks the cited standard or the format rule.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `send_srctbl`, lines 1938-1946.
- C place: `app/consapp/str2str/str2str.c`: array `help`, line 75.
- C does: C interpolates the mountpoint and the table text into a reply, so a CR, an LF
  or a NUL breaks the reply. A user of `str2str` reaches it with a CR, LF or NUL in the
  mountpoint or `srctbl` part of an `ntripc://` path (line 75).
- rtklib2 does: A CR, an LF or a NUL in the configured mountpoint or table text fails
  before bind. The error names the field only.
- Effect: No broken reply.

### KD-NC10

- Kind: undefined behaviour, crash or hang.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `main`, line 352.
- C place: `src/stream.c`: variable `ticonnect`, line 273; function `strsetopt`, line
  3118; function `opentcpcli`, line 1480; function `rspntrip_c`, lines 1694 and
  1698-1710.
- C does: `str2str -r` sets the reconnect interval with `atoi`. When a caster answers a
  request that names a mountpoint with a source table, C multiplies the interval by 5/4
  in `int` while it is above 300000 ms (line 1710), with no upper limit. The product
  overflows an `int` above 429496729 ms. That is undefined. A user reaches it with `-r`
  above 429496729 ms at the first such answer, or with `-r` above 300000 ms after about
  33 such answers in a row (an answer that is `OK` sets the interval back to the value
  of `-r`, line 1694).
- rtklib2 does: Computes the interval in exact integer milliseconds, up to `u64::MAX`.
- Effect: No overflow. No byte differs for an interval that fits an `int`.

## Programs

### KD-CB1

- Kind: undefined behaviour, crash or hang.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `printhelp`, lines 178-183;
  function `convbin`, lines 197-198, 203, 211-299; function `setmask`, lines 323, 326;
  function `setglofcn`, lines 347-348, 365; function `cmdopts`, lines 431, 475, 478,
  481, 484, 487, 490-493, 497-500, 504-507, 511, 518, 562, 565-572, 581, 593, 599, 601.
- C place: `src/rinex.c`: function `rnxcomment`, lines 1714, 1717.
- C place: `src/rtklib.h`: field `staid` of type `rnxopt_t`, line 1159; fields `marker`,
  `markerno`, `markertype`, `name`, `rec` and `ant`, lines 1162-1167.
- C does: C reads numbers with `atof`, `atoi` or `sscanf` and takes the leading part or
  0. It accepts a version number of any value, ignores an unknown satellite of `-x` or
  system of `-y`, takes the last of several input files, and prints the help and exits 0
  for an unknown option or an option with no value. C cuts `--glofcn` at 1023 bytes. The
  defects: C copies option texts with `strcpy`, `strcat` or `sprintf` and no length
  check, so a longer text overflows its buffer: `-c` into a field of 32 bytes; `-hm`,
  `-hn` and `-ht` into fields of 64, 32 and 32 bytes; `-ho`, `-hr`, `-ha`, `-hp` and
  `-hd` into a buffer of 256 bytes (line 431), and then the parts of `-ho`, `-hr` and
  `-ha` into fields of 32 bytes (the parts of `-hp` and `-hd` are read by `atof` and
  fill no text field); `-mask` and `-nomask` into a buffer of 1024 bytes (line 326); the
  input file name, the output names of `-o` to `-s` and the folder of `-d` into buffers
  of 1024 bytes (lines 197-198, 203-299). C also passes the text of `-hc` to
  `rnxcomment` as its `printf` format (line 478; `src/rinex.c` line 1717): a `%` in the
  text other than `%%` has no defined result, and `%%` writes one `%`. The copy of the
  receiver option text (line 472) is the row KD-RC7.
- rtklib2 does: An option error stops the program with exit code 2 and a message before
  any file is read or written. This holds for an unknown option, an option with no
  value, a value that is not a number, `-f 0`, a version other than 2.10 to 2.12 and
  3.00 to 3.05, an unknown satellite or system, a bad `-mask` token, too many comments,
  a second input file, an unknown receiver option word, the C options that the program
  does not have (`-ot`, `-ol`, `-trace`), and a format other than `ubx` or `rtcm3`.
  Every option text is read whole: there is no fixed-size buffer. The text of `-hc` is
  taken as plain text, not as a format.
- Effect: A wrong command line is refused. A text of any length is read. A comment of
  `-hc` with no `%` gives the comment lines of C, except a cut inside a character that
  is not ASCII (row KD-CS3 on the page of differences) and too many comments (refused,
  see above). A comment with `%` is written as typed, so `%%` stays two characters where
  C writes one. A number that does not fit a C `int` has no defined result in C (`atoi`
  of `-f` and `-trace`, lines 475 and 593, or `sscanf` with `%d` in `--glofcn`, line
  365); it is invalid here.

### KD-CL4

- Kind: undefined behaviour, crash or hang.
- Defined in: program `rtklib2 str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `src/streamsvr.c`: function `strsvrstat`, lines 777-781.
- C place: `app/consapp/str2str/str2str.c`: function `main`, lines 293 and 450.
- C place: `src/rtkcmn.c`: function `sleepms`, line 2072.
- C place: `src/rtklib.h`: constant `MAXSTRMSG`, line 284.
- C does: Each stream adds `sprintf(p,"(%d) %s ",i,s)` (line 779) to the status buffer
  `strmsg[MAXSTRMSG]` of 1024 bytes with no bound check. Between two status lines `main`
  waits `-d` ms with `sleepms` (line 450); on Windows a wait under 5 ms is 1 ms (line
  2072).
- rtklib2 does: The message of a status line has no length limit. Between two status
  lines the program waits `-d` ms on every system, also under 5 ms. A second that
  prints as 60 is the row KD-TX1.
- Effect: No overflow of the status line buffer. The status lines have the same pace
  on every system.

### KD-CB7

- Kind: undefined behaviour, crash or hang.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `get_filetime`, lines 388, 407-418;
  function `cmdopts`, lines 614-618.
- C does: The reference time of an RTCM input is taken from the first expanded file. C
  accepts a zero tag time and may use the CPU time. The file-time expansion keeps one
  directory match before sorting. With MSVC the condition `gmtime_s(&tm, &st.st_mtime)
  != 0` (line 407) is inverted: `gmtime_s` returns 0 on success, so a successful
  conversion is skipped and a failed one reads the unset `tm` (source read, not run).
- rtklib2 does: The reference time is `-tr`, `-ts`, `-te`, a usable tag time, then the
  UTC modification time of the first input in byte order, on every platform. A zero tag
  time falls through. When no source is usable the program stops with an error that asks
  for `-tr`, before any output is prepared. There is no fallback to the current week.
- Effect: No read of an unset `tm` with MSVC. A copied archive with a changed
  modification time can need `-tr`.

### KD-CB5

- Kind: data loss or damage of a file.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `src/convrnx.c`: function `openfile`, line 901.
- C does: C compares output and input names as text only, so an output that names an
  input by another text empties the input, and two outputs can share one file.
- rtklib2 does: Compares the files themselves before any data is written. A collision
  ends the run with exit code 1 and no existing file is truncated.
- Effect: An input log is not emptied. The check can create absent outputs and missing
  parent folders in advance, and a crash can leave them.

### KD-CB6

- Kind: data loss or damage of a file.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `src/convrnx.c`: function `convrnx_s`, lines 1429-1431.
- C does: C removes an output with no record by the name before the keywords and before
  the added `_`. It leaves empty files whose names have keywords, and removes the input
  when an empty output took the input name plus `_`.
- rtklib2 does: Removes an output with no record by the name of the file that was
  written, and never removes the input.
- Effect: No input log is deleted, and an output that counts no record is removed also
  when its name has keywords or an added `_`.

### KD-CB8

- Kind: undefined behaviour, crash or hang.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, lines 665-666 and
  669-670 (the tests `strcmp(p+3, ...)`), with the buffer `path[1024]` of line 431.
- C does: When no format is given, C takes the text from the last `.` of the input name
  and compares the text from the third byte after the dot for the RINEX year forms such
  as `.08o`. For an extension of one or two bytes (a dot and at most one character)
  that byte lies after the end of the text. C reads it from the buffer, which it never
  clears, so bytes that no name set can decide the format. For a name that fills the
  buffer the read leaves the buffer.
- rtklib2 does: An extension of one or two bytes gives no format.
- Effect: The guessed format never depends on bytes that no name set. This page does
  not claim that real use gives such names. Not measured.

### KD-RX1

- Kind: a value computed from the wrong input.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: function `main`, lines 127-186.
- C does: Reads option values with `sscanf`, `atof` and `atoi` and checks nothing. In
  runs of the C program with made-up command lines: `-ts 2005-04-02 0:10:00` read the
  year only and solved the whole file; `-sys GR` took GPS only; `-sys S` took the default
  systems; `-p kinematic` was read as 0, a single point run; `-ti 5m` was read as 5 s; a
  `-te` date with no day takes day 31, so for a shorter month the end falls in the next
  one (read from the source). Also read from the source: a day that the month does not
  have moves into the next month, a step below 0 takes every epoch, and the frequency
  count of `-f` is not checked. `-te` before `-ts` gives an error text and exit code 0. A
  name that is given twice in `--rover` or `--base` is run twice (read from the source).
- rtklib2 does: Such a value is an option error before any file is opened, and so are a
  date or a time of day that the calendar does not have, a frequency count outside 1 to
  4, a name that is given twice in `--rover` or `--base`, a step below 0 and an end
  before the start. `-p` also takes the word of a mode. A `-te` date with no day is the
  last day of its month.
- Effect: A run never uses a value other than the one typed.

### KD-RX6

- Kind: data loss or damage of a file.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: constant `MAXFILE`, line 24, and function
  `main`, line 193.
- C does: Keeps the first 16 input files and drops the rest with no message. In a run of
  the C program with 17 names and the navigation file last, the run ended with no
  navigation data.
- rtklib2 does: Uses all input files.
- Effect: No input file is dropped silently.
