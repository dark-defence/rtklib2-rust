# Limits and differences from RTKLIB-EX

This guide is for version 0.1.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [str2str](str2str.md),
[GUI](gui.md), [fixed C defects](fixed-c-defects.md).

<!-- areas -->
Rows by label are listed after the sections below, in these areas: Time and coordinates
(2); Navigation data (5); Positioning (1); RTK (2); Solution and text formats (6); RINEX
(12). The group "Kept as in C" follows them.
<!-- /areas -->

## Reference and what "match" means

The reference is RTKLIB-EX 2.5.1 at commit `62d4677ed8425a4e2748c6d390b500d1afb493fc`.
The cases in this page are deliberate differences. They are always on. No option or
switch restores the behavior of C.

When a test says that the output matches RTKLIB-EX, it means that the two programs agree
on the stored data. It does not mean that the position is accurate. It is also not a
promise of byte identity with RTKLIB-EX. The README section [Checks against the C
program](../README.md#checks-against-the-c-program) describes the comparison and its
limits. Two RTK runs have their own checks, because of the changes named below. Debug
builds and other targets have no whole-line assertion: the math library and the
optimizer can change last bits, and an ill-conditioned filter can amplify them. The
platform runs in the README that predate the RTK changes do not prove that the current
version agrees on those targets.

## What version 0.1.0 does not have

- No fixed ambiguity solution, no backward or combined processing, no moving base.
- No PPP and no positioning with precise products. No antenna models.
- No RTK SNR mask and no RTK option for excluded satellites.
- The position writer has no velocity columns.
- No SBAS correction service and no SBAS log reader. SBAS type 9 broadcast records give
  SBAS satellite positions only.
- No RINEX 4, no RTCM 2 conversion, no general receiver format support, and no decoding
  of UBX TRK-MEAS and TRK-D5.
- NavIC has no stored positioning comparison.
- RINEX observation files that use BeiDou or NavIC time are refused. This is separate
  from BeiDou or NavIC satellite records inside a file with a supported time system.
- The RINEX reader does not store the GLONASS channel table of an observation header.
  The observation writer has no phase-shift input and leaves the signal strength digits
  blank. The navigation writer omits the time-system correction and the leap-second
  header lines.
- GUI: see [the GUI guide](gui.md) and the README for the hardware that was tried.

## Defects of C that rtklib2 fixes

The differences that fix a defect of the C code are in their own page, [Defects of the C
code that rtklib2 fixes](fixed-c-defects.md). It has the C file, function and lines of
each defect. This page keeps the limits and the differences that are design choices.

## RTK differences

The labels KD-RK3 and KD-RK12 are defined in the module documentation of
`rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`). The other RTK differences
fix defects of C and are in the page of fixed defects.

| Label | When it applies | Result |
| --- | --- | --- |
| KD-RK3 | Base interpolation with a phase slip | Code stays interpolated while the phase is cleared. C clears both. |
| KD-RK12 | Baseline constraint with fewer than four double differences | The constraint row does not count toward the minimum of four rows. C can accept three double differences plus the constraint. |

The interpolation age still follows the smaller time difference, as in C. The process
noise of an estimated ionosphere still uses the rover elevation, as in C. Not every
changed branch has a stored comparison on real data.

## Differences in files and messages

- **GGA input.** The caller supplies the UTC calendar fields and the geoid separation.
  Without a separation, the GGA altitude is the ellipsoidal height and the separation is
  zero. GGA keeps its own rules for second rounding and the final digit.
- **GLONASS channels.** Without an ephemeris, the channel of an observation header
  cannot supply the G1 and G2 frequency here. With an elevation mask at or below zero, C
  can still create a phase-bias state with that channel. Without the ionosphere-free
  combination, the float position and the events can differ. With the combination, the
  common offset cancels except for the last bits, but the biases and the events can
  still differ.
- **Text and input.** RTCM station text uses UTF-8. A byte sequence that is not valid
  becomes U+FFFD, so encoding message 1007, 1008 or 1033 again can change bytes, enlarge
  the text or cut its end. RINEX errors can stop reading where C skips a line or reads
  zero. RINEX special records, duplicate handling, limits and number formatting have
  documented differences. The observation reader keeps nearby epoch records separate,
  unlike C post-processing.
- **UBX and conversion time.** UBX decoding waits for the first usable time before it
  decodes queued early subframes. The queue is bounded and drops its oldest entries when
  full. The converter seeds the time at each file open. Its stream time can differ from
  C around event-free frames, which changes the seeding of the next files, time screens,
  SBAS times and path names. Time updates derived from TRK messages do not exist.
  Required UBX frame fragments survive ordinary file boundaries, and recovery after a
  rejected frame can keep valid frames inside the rejected bytes. A damaged payload is
  not repaired.

## Differences in stream behavior

- Serial, files, standard I/O, TCP server, TCP client and the NTRIP GET client support
  input and output. The UDP server is input only. The UDP client, NTRIP SOURCE and the
  GET caster are output only. See [str2str](str2str.md) for ports and the security
  notes.
- For RTCM input, the receiver options are `-STA`, `-EPHALL`, `-GALINAV`, `-GALFNAV`,
  `-INVPRR` (MSM7 rate sign) and the code selection per band. `-RT_INP` is refused. A
  standalone decoder needs a reference time from the caller for messages that depend on
  time. `convbin -ro` accepts only `-MULTICODE` for UBX. `str2str -opt` always turns on
  all ephemerides, so UBX also allows a redundant `-EPHALL`. Put `-msg` before the
  outputs that it affects. A raw relay has no conversion suffix.
- Outputs and logs use bounded queues, and the stop writes them out for a limited time.
  See [str2str](str2str.md).
- Time tag files: the default four-byte records keep only the low 32 bits of a position
  above 4 GiB, as in C. The tick source and the timing of threaded replay and swap can
  differ from C.
- Live single point positioning uses navigation data from frames before each epoch. The
  C real-time server can also use navigation data that arrives afterwards in the same
  read. The bounded history can keep older records than the current and previous pair of
  C. The group delay comes from the first record in stable sorted order, which a late
  earlier record can replace. C uses the current record of the server. These choices can
  change live results.

<!-- rows:begin -->
## Differences by label

Each row below is complete on its own, with the C place at the reference commit. Areas, in order: Time and coordinates (2); Navigation data (5); Positioning (1); RTK (2); Solution and text formats (6); RINEX (12).

### Time and coordinates

#### K5

- Kind: design choice.
- Defined in: `rtklib2_core::sat` (file `crates/rtklib2-core/src/sat.rs`).
- C place: `src/rtkcmn.c`: function `satid2no`, lines 475, 487.
- C does: C `satid2no` reads a satellite id with `sscanf`: a sign or text after the
  number is accepted, and blanks before the system letter give 0.
- rtklib2 does: The id is read with `FromStr` of `Satellite`: a sign or text after the
  number is not a satellite, and blanks before the system letter are skipped.
- Effect: A valid id gives the same satellite. Only a malformed id differs. Chosen on
  purpose.

#### K6

- Kind: design choice.
- Defined in: `rtklib2_core::coord` (file `crates/rtklib2-core/src/coord.rs`).
- C place: `src/rtkcmn.c`: function `ecef2pos`, lines 2126-2131.
- C does: The loop of the geodetic conversion has no limit on the number of rounds.
- rtklib2 does: Stops after 100 rounds.
- Effect: The result can differ only for points nearer than about 52 km to the centre of
  the Earth, where no receiver is.

### Navigation data

#### K10

- Kind: design choice.
- Defined in: `rtklib2_core::spp::solution` (file
  `crates/rtklib2-core/src/spp/solution.rs`).
- C place: `src/pntpos.c`: function `estvel`, lines 622-627.
- C does: C stores the covariance of the single point solution as `float`.
- rtklib2 does: Stores it as `f64`.
- Effect: More digits. Printed values can differ in the last digit.

#### KB4

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::beidou` (file
  `crates/rtklib2-formats/src/navmsg/beidou.rs`).
- C place: `src/rcv/ublox.c`: function `decode_cnav`, lines 1062-1065.
- C does: A BeiDou subframe id outside 1 to 5 returns -1, an error.
- rtklib2 does: Gives `None` (`Ok(None)` in `SfrbxDecoder`).
- Effect: `convbin` skips both, so its output is equal.

#### KG2

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::glonass` (file
  `crates/rtklib2-formats/src/navmsg/glonass.rs`).
- C place: `src/rcv/ublox.c`: function `decode_gnav`, lines 1127-1135, 1147-1154.
- C does: A GLONASS string with a wrong Hamming code or a string number outside 1 to 15
  returns -1, an error. The other reasons for no record return 0.
- rtklib2 does: Gives `None` for a wrong Hamming code or a bad string number. The other
  reasons give `None` too, as C gives no record.
- Effect: No record in both cases. Only the error value differs.

#### KG3

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::glonass` (file
  `crates/rtklib2-formats/src/navmsg/glonass.rs`).
- C place: `src/rcv/ublox.c`: function `decode_gnav`, lines 1160-1164.
- C does: C reads the UTC parameters of GLONASS string 5.
- rtklib2 does: Does not read them: no type of the library holds them.
- Effect: No GLONASS UTC parameters from UBX.

#### KG4

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::glonass` (file
  `crates/rtklib2-formats/src/navmsg/glonass.rs`).
- C place: `src/rcvraw.c`: function `decode_glostr_eph`, lines 961-970.
- C does: A time before 1980 is cut toward zero in the week computation.
- rtklib2 does: Follows the floor division of `Time::to_gps_week`.
- Effect: Only a time before 1980 differs.

### Positioning

#### K11

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkcmn.c`: function `filter_`, lines 1459-1478.
- C place: `src/rtklib.h`: constant `MAXERRMSG`, line 290.
- C does: The inverse of the measurement update (`matinv`) goes on when a value is not
  finite. Error texts are cut at `MAXERRMSG`.
- rtklib2 does: `geometry::invert_finite` gives `None`, an error, for such an inverse.
  Events have no length limit.
- Effect: The epoch gives an error and the state stays.

### RTK

#### KD-RK3

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `intpres`, lines 1494-1496.
- C place: `src/rinex.c`: function `decode_obsdata`, lines 920-921.
- C does: With the time interpolation of the base, a slip flag clears the phase and the
  code.
- rtklib2 does: A slip flag clears only the phase. The code stays interpolated, because
  the flag belongs to the phase: the C RINEX reader takes it only from a phase field.
- Effect: The interpolated base code is kept when the phase is cleared.

#### KD-RK12

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, lines 1431-1432; function `relpos`, line
  2096.
- C does: The test "fewer than 4 rows" also counts the row of the baseline length
  constraint. With the constraint and 3 double differences C gives a solution.
- rtklib2 does: The test counts only the double-difference rows.
- Effect: With fewer than four double differences no solution is given, even with the
  constraint.

### Solution and text formats

#### KD-KW2

- Kind: design choice.
- Defined in: `rtklib2_formats::keywords` (file
  `crates/rtklib2-formats/src/keywords.rs`).
- C place: `src/rtkcmn.c`: function `repstr`, lines 3466-3471.
- C does: The keyword replace function returns a status: 1 keyword replaced, 0 none, -1
  no time.
- rtklib2 does: Returns the text, and the error `Error::PathKeyword` for the case -1.
- Effect: No caller of the port reads the status 0 or 1.

#### KD-R37-1

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/geoid.c`: function `geoidh`, line 240.
- C place: `src/solution.c`: function `outnmea_gga`, line 1350.
- C does: C takes the geoid separation of the GGA sentence from its geoid model.
- rtklib2 does: Has no geoid model: the caller gives the separation in
  `GgaFix::geoid_separation`, and `None` means 0. The altitude is `height - separation`,
  as in C.
- Effect: With `None` the altitude is the ellipsoidal height and the separation field is
  0.000.

#### KD-R37-2

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_gga`, line 1350.
- C does: The writer converts GPS time to UTC.
- rtklib2 does: The caller gives UTC as `CalendarFields` in `GgaFix::utc`.
- Effect: Use `Time::gps_to_utc` and `Time::to_calendar` of `rtklib2-core` first.

#### KD-R37-3

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/rtkcmn.c`: function `deg2dms`, lines 2088-2092.
- C does: The unit of the last digit of the arc seconds is `pow(0.1, 7)`.
- rtklib2 does: Uses the constant `1e-7`.
- Effect: The two values can differ in the last bits. A printed digit changes only on a
  rounding edge of the 7th decimal.

#### KD-R37-4

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_gga`, line 1350.
- C does: C has a fixed HDOP of 1.0 and prints 0 for the age of a single solution.
- rtklib2 does: With `hdop: None` it prints 1.0 and with `age: None` it prints 0.0. A
  value in the field prints that value.
- Effect: Equal to C when the fields are `None`.

#### KD-R37-5

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_gga`, line 1365.
- C does: C carries the second when the fraction is 0.995 or more.
- rtklib2 does: The calendar second has lost low bits, so the carry test uses 0.995
  minus 2^-47 s (about 7.1e-15 s).
- Effect: A fraction within 7.1e-15 s below 0.995 carries here and not in C. Every carry
  of C is a carry here.

### RINEX

#### KD-O1

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::header_text` (file
  `crates/rtklib2-formats/src/rinex/header_text.rs`).
- C place: `src/rinex.c`: function `outrnxobsh`, lines 2280-2290.
- C does: A text field of a RINEX header (`%-20.20s`) is cut and padded by bytes.
- rtklib2 does: Counts characters.
- Effect: Equal to C for ASCII. A text with a non-ASCII character is cut at another
  place.

#### K7

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex` (file `crates/rtklib2-formats/src/rinex/mod.rs`).
- C place: `src/rtkcmn.c`: function `str2num`, lines 1576, 1583.
- C place: `src/rinex.c`: function `decode_obsepoch`, lines 752, 756; function
  `decode_eph`, line 1207; function `decode_geph`, lines 1317-1319; function
  `readrnxnavb`, lines 1447-1449, 1479.
- C does: C reads the longest prefix that `strtod` accepts and gives 0.0 when nothing
  parses. C skips a bad epoch line, drops a record with a bad PRN or time of clock, and
  drops a record when the file ends inside it. A value outside the range of `int` is
  cast, which is undefined.
- rtklib2 does: The reader gives an error with the line number: `Error::Record`, or
  `Error::Header` in the header. It accepts finite decimal numbers only. A file without
  `END OF HEADER` or without `RINEX VERSION / TYPE` is an error. A file with no record
  is an empty `Navigation`.
- Effect: A valid file gives the same data. A damaged file is refused and does not give
  data that C invents or reads from old buffer bytes.

#### K3 (RINEX observation)

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::obs` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/postpos.c`: function `inputobs`, line 257.
- C place: `src/rtklib.h`: constant `DTTOL`, line 260.
- C does: C `inputobs` groups the records that `sortobs` sorted and merges records that
  are less than `DTTOL` (0.025 s) apart into one epoch.
- rtklib2 does: Each epoch record of the file is one epoch, also when two records have
  the same time. Merging needs a time per satellite.
- Effect: Two records less than 0.025 s apart stay two epochs.

#### KD-NW1

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outrnxnavh`, lines 2736-2745.
- C does: The navigation writer writes any version number.
- rtklib2 does: A version outside 2.10 to 2.12 and 3.00 to 3.05 gives
  `Error::UnsupportedVersion`.
- Effect: No file with a version that no reader knows.

#### KD-NW2

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outrnxnavb`, lines 2812-2814; function
  `outrnxhnavb`, line 3049.
- C does: C writes a record into the open file whatever its system. For a GLONASS or
  SBAS record in the wrong writer it returns 0.
- rtklib2 does: A record whose system does not fit `NavFileKind` gives
  `Error::NavFileKind`. Version 2 `Mixed` takes GPS only. Version 3 `Mixed` takes GPS,
  Galileo, QZSS, BeiDou and NavIC. An `SbasEphemeris` goes into `NavFileKind::Sbas`, and
  into `Mixed` from version 3.00.
- Effect: No record in a file of the wrong kind.

#### KD-NW3

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outrnxnavb`, lines 2794-2810.
- C does: A value that is not finite is printed by the C library, with a text that
  depends on the system.
- rtklib2 does: Prints its own text and never panics.
- Effect: The text of a non-finite value is not the C text. A time with a second that
  prints as 60 goes to the next minute (see the row about second 60 in the page of fixed
  defects).

#### KD-O2

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsh`, lines 2280-2290.
- C does: The observation writer writes any version number.
- rtklib2 does: A version outside 2.10 to 2.12 and 3.00 to 3.05 gives
  `Error::UnsupportedVersion`.
- Effect: No file with a version that no reader knows.

#### KD-O3

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outobstype_ver2`, lines 2099-2104; function
  `obsindex`, lines 2407-2420; function `outrnxobsb`, lines 2553-2570.
- C does: C writes one type list for version 2 and any text as a type. A name with the
  second character A to D fits no signal before 2.12, so C writes its column blank. For
  a kind letter other than C, P, L, D, S C writes no field, so the fields after it move.
- rtklib2 does: Type lists that do not fit the version give `Error::ObsTypes`. A text
  that is no observation type gives `Error::ObservationType` when it is parsed.
- Effect: No shifted column and no blank column in the output.

#### KD-O4

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsb`, line 2550.
- C place: `src/convrnx.c`: function `scan_file`, lines 851-853.
- C does: C takes the phase shift of a type from `opt->shift`. `convbin` never sets it,
  so the shift is 0.
- rtklib2 does: The phase shift of every type is 0. The header has no field for it.
- Effect: The same as `convbin` of C. A caller of the writer cannot give a phase shift.

#### KD-O5

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsb`, lines 2557-2565.
- C does: The signal strength digit (flag after a value) is written from the deviations
  `Pstd` and `Lstd`.
- rtklib2 does: `SignalObs` has no deviation field, so the digit is always blank.
- Effect: The digit is blank in every file.

#### KD-O7

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rtklib.h`: constant `MAXCOMMENT`, line 282.
- C does: C keeps at most 100 comments (`MAXCOMMENT`) and cuts a comment before it is
  cut to 60 characters.
- rtklib2 does: Has no limit of comments and no cut before 60.
- Effect: More comments than C can write.

#### KD-O8

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsf`, line 2363; function `outrnx_glo_bias`,
  line 2219; function `outrnxobsb`, lines 2559, 2565, 2568.
- C does: A value that is NaN is printed by the C library as `nan` or `-nan`, depending
  on the system. A second that prints as 60 prints as 60.0000000.
- rtklib2 does: Prints `NaN`, as the writer of the `.pos` file does. A second that
  prints as 60 goes to the next minute (see the row about second 60 in the page of fixed
  defects). An infinite observation value becomes NaN after the modulo, as in C.
- Effect: The text of NaN is fixed on every system.

## Kept as in C

These behaviors of the C code are kept on purpose.

### Navigation data

#### K14

- Kind: kept as in C.
- Defined in: `rtklib2_core::spp` (file `crates/rtklib2-core/src/spp.rs`).
- C place: `src/ephemeris.c`: function `ephpos`, lines 554, 588, 589.
- C does: The satellite velocity and the clock drift are the difference of two states 1
  ms apart. A difference in the last bits of a position is divided by 1 ms.
- rtklib2 does: Does the same.
- Effect: The receiver velocity can differ from C by more than the last bits. The
  reference test compares it within one print step of the `.pos` file.
<!-- rows:end -->
