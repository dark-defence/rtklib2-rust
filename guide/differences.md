# Limits and differences from RTKLIB-EX

This guide is for version 0.1.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [str2str](str2str.md),
[GUI](gui.md), [fixed C defects](fixed-c-defects.md).

<!-- areas -->
Rows by label are listed after the sections below, in these areas: Time and coordinates
(2); Navigation data (5); Positioning (1); RTK (2); Solution and text formats (6); RINEX
(12); RTCM 3 (13); UBX (10); Converter (7); Programs (8). The group "Kept as in C"
follows them.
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

Each row below is complete on its own, with the C place at the reference commit. Areas, in order: Time and coordinates (2); Navigation data (5); Positioning (1); RTK (2); Solution and text formats (6); RINEX (12); RTCM 3 (13); UBX (10); Converter (7); Programs (8).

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

### RTCM 3

#### KD-RC3

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::station` (file
  `crates/rtklib2-formats/src/rtcm3/station.rs`).
- C place: `src/rtcm3.c`: function `decode_type1007`, lines 543-564; function
  `decode_type1008`, lines 576-601.
- C does: The station texts (antenna descriptor, serial, receiver type and version) keep
  the bytes as they come.
- rtklib2 does: A bad UTF-8 sequence of 1 to 3 text bytes becomes one U+FFFD.
- Effect: Encoding again can change bytes (see KD-RW6). Chosen on purpose.

#### KD-RC5

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::decoder` (file
  `crates/rtklib2-formats/src/rtcm3/decoder.rs`).
- C place: `src/rtcm3.c`: function `adjweek`, line 204; function `adjday_glot`, line
  225; function `decode_type1020`, line 941; function `decode_type1045`, line 1308;
  function `decode_type1046`, line 1387.
- C does: A message that needs the time (observations 1001 to 1004 and 1009 to 1012, MSM
  messages, ephemerides 1019, 1020, 1042, 1044, 1045, 1046) takes the clock of the
  computer when the decoder has no time.
- rtklib2 does: Gives `Error::Rtcm3` when `Rtcm3Decoder::time` is `None`.
  `Rtcm3Converter` supplies GPST at the first time use. Messages 1045 with
  `galileo_inav_only` and 1046 with `galileo_fnav_only` need no time.
- Effect: The result never depends on the clock of the computer.

#### KD-RC6

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::decoder` (file
  `crates/rtklib2-formats/src/rtcm3/decoder.rs`).
- C place: `src/rtcm3.c`: function `decode_rtcm3`, lines 2737-2740, 2876-2880; function
  `save_msm_obs`, lines 2178-2210.
- C does: The option `-RT_INP` sets the time from the input. C counts messages per
  message number and keeps a signal text per system for its monitor windows.
- rtklib2 does: The crate has no clock: the caller sets the time with
  `Rtcm3Decoder::set_time`, and the option text refuses `-RT_INP`. The counts and the
  signal texts are not kept.
- Effect: The message statistics of `rtkrcv` and `rtknavi` have no source here.

#### KD-RC7

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::options` (file
  `crates/rtklib2-formats/src/rtcm3/options.rs`).
- C place: `src/rtcm3.c`: function `test_staid`, line 283; function `decode_type1019`,
  line 875.
- C place: `src/rtkcmn.c`: function `getcodepri`, lines 834-837.
- C place: `src/rtklib.h`: field `opt` of type `rtcm_t`, line 1003; field `rcvopt` of
  type `rnxopt_t`, line 1172.
- C does: C finds each option with `strstr` or `sscanf` anywhere in the text and ignores
  the rest. It keeps the text in a buffer of 256 bytes and copies it with no length
  check.
- rtklib2 does: Reads the text word by word. A word that C ignores or reads in part
  gives `Error::ReceiverOption` with the word. A text of any length is read.
- Effect: Every shorter text that is accepted gives the result of C. A text of 256 bytes
  or more has no defined result in C.

#### KD-RE1

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::eph` (file
  `crates/rtklib2-formats/src/rtcm3/eph.rs`).
- C place: `src/rtkcmn.c`: function `adjgpsweek`, lines 2029-2035.
- C place: `src/rtcm3.c`: function `decode_type1019`, line 866; function
  `decode_type1044`, line 1281.
- C does: The 10-bit GPS week of messages 1019 and 1044 is completed from the clock of
  the computer.
- rtklib2 does: The week is completed from the time of the decoder, with the rule of C
  `adjgpsweek`.
- Effect: The result does not depend on the clock of the computer.

#### KD-RE2

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::eph` (file
  `crates/rtklib2-formats/src/rtcm3/eph.rs`).
- C place: `src/rtcm3.c`: function `adjbdtweek`, lines 211-217; function
  `decode_type1042`, line 1514.
- C does: The 13-bit BeiDou week of message 1042 is completed from the clock of the
  computer.
- rtklib2 does: The week is completed from the time of the decoder, with the rule of C
  `adjbdtweek`.
- Effect: The result does not depend on the clock of the computer.

#### KD-RE3

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::eph` (file
  `crates/rtklib2-formats/src/rtcm3/eph.rs`).
- C place: `src/rtcm3.c`: function `decode_type1044`, line 1281.
- C does: The 10-bit week of message 1044 is completed from the clock of the computer.
- rtklib2 does: The week is completed as for message 1019, from the time of the decoder.
- Effect: The result does not depend on the clock of the computer.

#### KD-RE5

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::eph` (file
  `crates/rtklib2-formats/src/rtcm3/eph.rs`).
- C place: `src/rtcm.c`: function `init_rtcm`, lines 128-129.
- C does: C starts each GLONASS slot with `toe` 0 (1970-01-01 00:00:00) and health 0, so
  it drops a first record with health 0 whose `toe` is less than 1 s from that time.
- rtklib2 does: The table starts empty, so the first 1020 record of a slot is always
  new.
- Effect: Only a decoder time near 1970-01-01 gives such a `toe`.

#### KD-RW1

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: function `encode_type1005`, line 535.
- C does: C writes the low 12 bits of the station id.
- rtklib2 does: `Rtcm3Encoder::set_station_id` gives `Error::Rtcm3` for an id above
  4095.
- Effect: No silent cut of an id.

#### KD-RW5

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: function `encode_rtcm3`, lines 2828-2832.
- C place: `util/rnx2rtcm/rnx2rtcm.c`: function `conv_rtcm`, lines 281-287.
- C does: C counts the messages per message number (`nmsg3`). The program `rnx2rtcm`
  prints the counts.
- rtklib2 does: Keeps no count per message number.
- Effect: The count line of `rnx2rtcm` has no source here.

#### KD-RW6

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3::encoder` (file
  `crates/rtklib2-formats/src/rtcm3/encoder.rs`).
- C place: `src/rtcm3e.c`: function `encode_type1007`, lines 594-596.
- C does: C writes the text bytes as they were decoded, also for messages 1008 and 1033.
- rtklib2 does: Writes the text as UTF-8. A U+FFFD from the decoder (KD-RC3) is written
  as the 3 bytes EF BF BD, and a text that grows above 31 bytes loses its end.
- Effect: Bytes differ from C for a text that was not UTF-8.

#### KD-CV1

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3` (file `crates/rtklib2-formats/src/rtcm3/mod.rs`).
- C place: `src/streamsvr.c`: function `strconvnew`, lines 87-99.
- C does: The conversion list (`strconvnew`) skips bad text, accepts partial scans and
  stops after 32 entries.
- rtklib2 does: A list needs 1 to 32 complete supported entries, finite periods, and
  cyclic milliseconds that fit a signed 32-bit integer after truncation. A bad entry
  gives a typed error with its one-based comma position.
- Effect: A bad list is refused. Error texts hold fixed reasons, not the text of the
  caller.

#### KD-CV2

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3` (file `crates/rtklib2-formats/src/rtcm3/mod.rs`).
- C place: `src/streamsvr.c`: function `write_obs`, line 301; function `write_nav`, line
  324; function `write_nav_cycle`, line 389; function `write_sta_cycle`, line 416.
- C does: C skips a failed write with no message.
- rtklib2 does: An encoding failure gives a typed error with the complete prefix that
  was generated and scalar counters. A bad received frame is counted and decoding goes
  on. An unavailable navigation record gives no frame.
- Effect: A failure is seen by the caller.

### UBX

#### KD-UD1

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::decoder` (file
  `crates/rtklib2-formats/src/ubx/decoder.rs`).
- C place: `src/rcv/ublox.c`: function `decode_gnav`, line 1146; function `decode_snav`,
  line 1177; function `decode_rxmsfrb`, line 1308; function `decode_ionutc`, line 880.
- C place: `src/sbas.c`: function `sbsdecodemsg`, lines 912-914.
- C place: `src/convrnx.c`: function `input_strfile`, lines 298-300; function
  `open_strfile`, line 322; function `convrnx_s`, lines 1325, 1357.
- C place: `src/rcvraw.c`: function `decode_frame_eph`, line 1084; function `init_raw`,
  line 1312.
- C place: `src/rtksvr.c`: function `rtksvrstart`, line 987.
- C place: `src/streamsvr.c`: function `strconvnew`, line 107.
- C does: A GPS or SBAS subframe message (SFRBX or RXM-SFRB) is decoded at once with
  `raw->time`, also before the decoder has any time. C also moves `raw->time` at the TRK
  frames, and cuts the SBAS time to whole seconds.
- rtklib2 does: A subframe message before the first time waits in a queue (see KD-UD2)
  and is decoded in order with that time. The converter gives the decoder the time of
  its stream at each file open, as C does, so there no message waits when the scan pass
  gives a time. The TRK frames are not read, so the next message keeps the last time.
- Effect: GLONASS `tof`, the UTC week and the SBAS week and time of week can differ from
  C in a live session and after a TRK frame, by 1 s for the SBAS time. The time of C
  comes from the stream of the converter.

#### KD-UD2

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::decoder` (file
  `crates/rtklib2-formats/src/ubx/decoder.rs`).
- C place: `src/rcv/ublox.c`: function `decode_snav`, line 1177.
- C does: C has no queue of early subframe messages and drops nothing.
- rtklib2 does: The queue holds at most `EARLY_SUBFRAME_LIMIT` messages. When it is full
  the oldest message is dropped and counted in `DecoderStats::dropped_subframes`.
- Effect: Only a very long wait for the first time drops messages.

#### K1 (UBX RXM-RAWX)

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 503-516, 534-541.
- C does: C keeps only the final write of each observation slot of a satellite.
- rtklib2 does: The default raw decoder keeps the latest measurement of each distinct
  code. The converter mode keeps only the final records, in slot order.
- Effect: It differs only when a receiver sends two codes of one satellite that share
  one slot in an epoch. No source says that a receiver does this.

#### K2 (UBX RXM-RAWX)

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 443, 532.
- C place: `src/rtklib.h`: constant `MAXOBS`, line 253.
- C does: C stops when the epoch holds `MAXOBS` (96) satellite records.
- rtklib2 does: Has no limit.
- Effect: An epoch with more than 96 records is read whole.

#### K4 (UBX RXM-RAWX)

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 450, 472-473.
- C does: C stores the GLONASS channel `freqId - 7 + 8` with no range test.
- rtklib2 does: A channel that does not fit `i8` after `freqId - 7` is not stored. The
  valid `freqId` is 0 to 13.
- Effect: A `freqId` outside 0 to 13 gives no channel.

#### K5 (UBX RXM-RAWX)

- Kind: design choice.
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
  a span.

#### KD-U6-3

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rxm_raw` (file
  `crates/rtklib2-formats/src/ubx/rxm_raw.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, lines 360-362; function
  `decode_rxmrawx`, lines 503, 507.
- C does: C writes the lock time of RXM-RAW to `raw->lockt` and passes it to a following
  RXM-RAWX message of the same satellite.
- rtklib2 does: Does not keep the lock time of RXM-RAW.
- Effect: Equal for a log with only one of the two messages.

#### KD-U6-4

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rxm_raw` (file
  `crates/rtklib2-formats/src/ubx/rxm_raw.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, line 340.
- C place: `src/rtklib.h`: constant `MAXOBS`, line 253.
- C place: `src/convrnx.c`: function `update_halfc`, lines 667-705.
- C does: C reads at most `MAXOBS` (96) records of a message.
- rtklib2 does: Reads every record.
- Effect: Differs for a message with more than 96 records and, with the half-cycle
  correction, at other epochs of a span that a record after the 96th changes.

#### KD-U6-5

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rxm_raw` (file
  `crates/rtklib2-formats/src/ubx/rxm_raw.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, lines 340-371.
- C place: `src/convrnx.c`: function `convobs`, line 1087; function `update_halfc`,
  lines 667-705.
- C place: `src/rinex.c`: function `outrnxobsb`, lines 2483-2504.
- C place: `src/rtksvr.c`: function `update_obs`, line 175.
- C place: `src/rtkcmn.c`: function `sortobs`, lines 3118-3128.
- C does: C keeps two records of one PRN in a message. `convbin` writes the satellite
  twice in the epoch. `rtksvr` keeps one of them through `sortobs`, and `qsort` decides
  which.
- rtklib2 does: Two records of one PRN give one satellite with the values of the last
  record.
- Effect: Differs only for a message that repeats a PRN.

#### KD-U6-6

- Kind: design choice.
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
  encoder history that follows.

### Converter

#### KD-CI1

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::input` (file
  `crates/rtklib2-formats/src/convert/input.rs`).
- C place: `src/convrnx.c`: function `input_strfile`, lines 283-284, 298-300; function
  `open_strfile`, line 322; function `scan_file`, line 777; function `convsbs`, line
  1204; function `convrnx_s`, lines 1325, 1343, 1357, 1399.
- C place: `src/rcv/ublox.c`: function `decode_trkmeas`, line 722; function
  `decode_trkd5`, line 837; function `decode_eph`, line 861; function `decode_inav`,
  lines 928, 985; function `decode_cnav`, line 1100; function `decode_gnav`, line 1152;
  function `decode_ubx`, lines 1385-1387.
- C does: For UBX, C sets the stream time after each message of type 1 or more, also for
  frames that the library does not read (TRK frames) and for frames that give no data
  here.
- rtklib2 does: The stream time is set after a frame that gives an epoch event, or a
  navigation event while the decoder had a time. The two times differ only from such a
  frame to the next frame that sets the time on both sides.
- Effect: Output bytes can differ in two cases: an input ends while the times differ, so
  the next input starts the decoder with another time; and the first time of the stream
  differs, which changes the time keywords of the output paths. With `-ts` the stream
  starts at `ts` - 1 s on both sides.

#### KD-OT1

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::obstypes` (file
  `crates/rtklib2-formats/src/convert/obstypes.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `setmask`, lines 328, 329, 337,
  339.
- C does: A token of `-mask` or `-nomask` that C cannot read is skipped.
- rtklib2 does: Such a token gives `Error::SignalMask`. An empty piece between commas is
  skipped, as in C.
- Effect: A bad mask is refused.

#### KD-OT2

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::obstypes` (file
  `crates/rtklib2-formats/src/convert/obstypes.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, lines 606-612.
- C does: C takes `-f` 0 as no frequency and a value above 7 as 7.
- rtklib2 does: `-f` outside 1 to 7 gives `Error::ObsTypes`.
- Effect: A bad count is refused.

#### KD-OT3

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::obstypes` (file
  `crates/rtklib2-formats/src/convert/obstypes.rs`).
- C place: `src/convrnx.c`: function `setopt_obstype`, lines 415-421.
- C does: For version 400 or above C checks the codes against table `ver4code`.
- rtklib2 does: A version 400 or above (RINEX 4) gives `Error::UnsupportedVersion`. The
  writers take only versions 2.10 to 2.12 and 3.00 to 3.05.
- Effect: No RINEX 4 output.

#### KD-CS4

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::options` (file
  `crates/rtklib2-formats/src/convert/options.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, lines 316, 351; function
  `decode_rxmrawx`, lines 415, 424, 429, 433, 435; function `decode_trkmeas`, lines 608,
  637; function `decode_eph`, line 861; function `decode_inav`, line 928; function
  `decode_fnav`, line 998.
- C place: `src/rtklib.h`: field `rcvopt` of type `rnxopt_t`, line 1172; field `opt` of
  type `raw_t`, line 1273.
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, line 472.
- C place: `src/convrnx.c`: function `gen_strfile`, line 202; function `convrnx_s`, line
  1378.
- C does: C finds each UBX receiver option with `strstr` anywhere in the text and
  ignores the rest. It keeps the text in a buffer of 256 bytes and copies it with no
  length check.
- rtklib2 does: Reads the text word by word. Only `-MULTICODE` is accepted. The other
  words of the C UBX decoder (`-TADJ=`, `-INVCP`, `-MAX_STD_CP=`, `-STD_SLIP=`,
  `-RCVSTDS`, `-TRKM_ADJ=`, `-EPHALL`, `-GALFNAV`, `-GALINAV`) give
  `Error::ReceiverOption` with the reason `not supported`. Any other word gives `unknown
  option`. A text of any length is read.
- Effect: Every shorter text that is accepted gives the result of C. A text of 256 bytes
  or more has no defined result in C.

#### KD-CS3

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::options` (file
  `crates/rtklib2-formats/src/convert/options.rs`).
- C place: `src/rinex.c`: function `rnxcomment`, lines 1717, 1739-1741.
- C does: A header line is cut at a byte count, which can split a character.
- rtklib2 does: A cut that would split a character moves back to the start of that
  character.
- Effect: The line is shorter than C writes it for non-ASCII text. For ASCII text the
  lines are those of C.

#### KD-CS1

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::scan` (file
  `crates/rtklib2-formats/src/convert/scan.rs`).
- C place: `src/convrnx.c`: function `scan_file`, lines 771-773, 774.
- C place: `src/rcv/ublox.c`: function `input_ubxf`, lines 1475, 1480, 1488.
- C does: C skips an input that it cannot open. A read error ends the input as at its
  end, with the data read so far, and C goes on with the next input.
- rtklib2 does: Gives `Error::Io` when an input cannot be opened or read.
- Effect: No silent skip of an input.

### Programs

#### KD-CB1

- Kind: design choice.
- Defined in: `rtklib2_cli::convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `printhelp`, lines 178-183;
  function `setglofcn`, lines 347-348; function `cmdopts`, lines 472-523, 562, 565-572,
  581, 599, 601.
- C does: C reads numbers with `atof`, `atoi` or `sscanf` and takes the leading part or
  0. It accepts a version number of any value, ignores an unknown satellite of `-x` or
  system of `-y`, takes the last of several input files, and prints the help and exits 0
  for an unknown option or an option with no value. It copies texts into fixed buffers
  with no length check and cuts `--glofcn` at 1023 bytes.
- rtklib2 does: An option error stops the program with exit code 2 and a message before
  any file is read or written. This holds for an unknown option, an option with no
  value, a value that is not a number, `-f 0`, a version other than 2.10 to 2.12 and
  3.00 to 3.05, an unknown satellite or system, a bad `-mask` token, too many comments,
  a second input file, an unknown receiver option word, the C options that the program
  does not have (`-ot`, `-ol`, `-trace`), and a format other than `ubx` or `rtcm3`.
  Texts have no length limit.
- Effect: A wrong command line is refused. A `--glofcn` number that does not fit a C
  `int` is invalid here; C has no defined result for it.

#### KD-CB2

- Kind: design choice.
- Defined in: `rtklib2_cli::convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, line 596; function
  `main`, line 692.
- C does: `--version` prints `convbin RTKLIB EX 2.5.1`. The header line `PGM / RUN BY /
  DATE` holds `CONVBIN EX 2.5.1`.
- rtklib2 does: `--version` prints `rtklib2 <version>`, and the program text of the
  header line is `rtklib2 <version>`. The help names only the options and formats of
  this program.
- Effect: The program name and version differ in these two places.

#### KD-CB3

- Kind: design choice.
- Defined in: `rtklib2_cli::convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `src/convrnx.c`: function `scan_file`, lines 817-824; function `convrnx_s`,
  lines 1407, 1415.
- C does: C prints `scanning:` lines and status lines while it reads the inputs. The
  last status line has an `E=` count of decoder errors (`n[NOUTFILE]`).
- rtklib2 does: Prints no `scanning:` lines and no status lines while inputs are read.
  The last status line has no `E=` count. It prints messages that C does not have:
  `input format not supported`, `input file name is not UTF-8 text`, `output names an
  input file`, `two outputs name one file`, file identity, cleanup, write and remove
  errors, library errors, and the option errors of KD-CB1.
- Effect: The text on the screen differs. The files are not affected.

#### KD-CB7

- Kind: design choice.
- Defined in: `rtklib2_cli::convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `get_filetime`, lines 388, 407-418;
  function `cmdopts`, lines 614-618.
- C does: The reference time of an RTCM input is taken from the first expanded file. C
  accepts a zero tag time and may use the CPU time. The file-time expansion keeps one
  directory match before sorting. The MSVC condition `gmtime_s != 0` skips a successful
  conversion of the modification time (source read, not run).
- rtklib2 does: The reference time is `-tr`, `-ts`, `-te`, a usable tag time, then the
  UTC modification time of the first input in byte order, on every platform. A zero tag
  time falls through. When no source is usable the program stops with an error that asks
  for `-tr`, before any output is prepared. There is no fallback to the current week.
- Effect: A copied archive with a changed modification time can need `-tr`.

#### KD-CL1

- Kind: design choice.
- Defined in: `rtklib2_cli::str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `printhelp`, line 140; function
  `decodepath`, lines 200-202; function `main`, lines 313, 319, 320, 373, 382-395.
- C place: `src/rtklib.h`: constant `STRFMT_RTCM2`, line 485.
- C place: `src/streamsvr.c`: function `strsvrthread`, line 533; function `strsvrstart`,
  line 699.
- C does: C takes argument bytes as given. For an unknown option, an option with no
  value and a fifth `-out` it prints the help and exits 0. It ignores an argument
  without a starting `-`, exits 1 for a stream path with an unknown scheme, converts to
  RTCM 3 or exits 1 for an unsupported output format, reads numbers with `atoi`, and
  ignores a bad `-b` or log for a file stream.
- rtklib2 does: An option error stops with exit code 2 and a message: an argument that
  is not UTF-8 text, an unknown option, a missing value, a bad number, a bad stream
  path, an unsupported C option or output format, a bad conversion setting, a fifth
  `-out`, `-b` that names no output, a bad `-log`, or a command file that names an
  absent output.
- Effect: A wrong command line is refused. `#rtcm2` is relayed without conversion in C
  because its format number is 0.

#### KD-CL2

- Kind: design choice.
- Defined in: `rtklib2_cli::str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `app/consapp/str2str/str2str.c`: help text array `help`, lines 48-133;
  function `main`, line 370.
- C does: `--version` prints `str2str RTKLIB EX 2.5.1`. The help line of the file path
  says `::xseppd`.
- rtklib2 does: `--version` prints `rtklib2 <version>`. The help names only the options
  of this program, also `-d`, which the C help does not name. The file path line says
  `::xspeed`.
- Effect: The text of the help and the version differ.

#### KD-CL3

- Kind: design choice.
- Defined in: `rtklib2_cli::str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `readcmd`, lines 208-213; function
  `main`, lines 411-413, 437, 450, 452-456.
- C place: `src/rtkcmn.c`: function `sleepms`, lines 2072, 2078.
- C does: C looks for the stop once per status line, after a sleep of `-d` ms. On Linux
  and macOS a signal ends the sleep. On Windows the sleep goes on, so C stops up to `-d`
  ms after. A second Ctrl-C can end C at once on Windows. C does not check the result of
  `signal`, and it ignores a missing command file silently.
- rtklib2 does: Stops on `SIGINT` and `SIGTERM` and ignores `SIGHUP`, as C. Looks for
  the stop every 100 ms. Each Ctrl-C asks for the stop. At the stop the server writes
  the blocks that wait in its queues for at most the `-s` time (10 s when it is 0, 1 s
  when it is under 1000); blocks left after that are not written. A failure to set the
  handlers stops the program with exit code 1. A command-file error stops the program
  with exit code 1 after a clean shutdown.
- Effect: A stop can take as long as the `-s` time with an output that takes no data.

#### KD-CL4

- Kind: design choice.
- Defined in: `rtklib2_cli::str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `src/rtkcmn.c`: function `sleepms`, line 2072.
- C place: `app/consapp/str2str/str2str.c`: function `main`, line 293.
- C place: `src/streamsvr.c`: function `strsvrstat`, line 780.
- C does: With `-d` under 5 ms C on Windows waits 1 ms between two status lines. A
  status line is written into a buffer of 1024 bytes with no bound check.
- rtklib2 does: Waits `-d` ms. The message of a status line has no length limit. A
  second that prints as 60 goes to the next minute (see the row about second 60 in the
  page of fixed defects).
- Effect: No overflow of the status line buffer.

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
