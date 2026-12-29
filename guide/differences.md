# Limits and differences from RTKLIB-EX

This guide is for version 0.3.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [rnx2rtkp](rnx2rtkp.md),
[str2str](str2str.md), [GUI](gui.md), [fixed C defects](fixed-c-defects.md).

The rows of this page are listed by area, in this order: Time and coordinates (4);
Precise point positioning (1);
Navigation data (18); Positioning (3); RTK (9); Post-processing (7); Solution and text
formats (10); Option files (2); RINEX (14); RTCM 3 (13); UBX (11); Converter (8);
Streams and stream server (61); NTRIP (20); Programs (15). The group "Kept as in C"
follows them.

## Reference and what "match" means

The reference is RTKLIB-EX 2.5.1 at commit `62d4677ed8425a4e2748c6d390b500d1afb493fc`.
The cases in this page are deliberate differences. They are always on. No option or
switch restores the behavior of C.

When a test says that the output matches RTKLIB-EX, it means that the two programs agree
on the stored data. It does not mean that the position is accurate. It is also not a
promise of byte identity with RTKLIB-EX. The README section [Checks against the C
program](../README.md#checks-against-the-c-program) describes the comparison and its
limits. Two RTK runs have their own checks, because of the changes named below, and in
the runs that KD-RK18 changes the expected text is that of RTKLIB-EX with one function
changed, and for the run with GLONASS auto calibration also one line (KD-RK20). Debug
builds and other targets have no whole-line assertion: the math library and the
optimizer can change last bits. The platform runs in the README that predate the RTK
changes do not prove that the current version agrees on those targets.

## What this version does not have

- No moving base.
- With the ionosphere-free combination RTK stays float.
- PPP is in the library (`rtklib2_core::ppp`), not in the commands. It takes the
  ionosphere-free combination, an estimated or the broadcast ionosphere, and broadcast or
  precise orbits and clocks: no corrected orbits, no SBAS or IONEX ionosphere and no status
  file. With broadcast orbits the position of a stored hour of one station is about 1 m
  from the header one.
- The library takes precise orbits and clocks in the single point and RTK engines; the
  programs do not. GLONASS needs a broadcast record for its channel.
- The RTK engine corrects for receiver antennas. One GPS value of a frequency slot serves
  all systems, there are no values that depend on the azimuth, a slot without calibration
  (L5 of most antennas, and the fourth frequency) gets the antenna delta only, dates and
  serial numbers of an entry are not used (the first entry counts) and the header line
  `ANTENNA: DELTA X/Y/Z` is not read.
- Of the satellite antennas the single point and RTK engines apply the offsets only, to
  precise orbits. The PPP engine also applies the variation with the nadir angle and the
  phase wind-up when its options ask for them. A satellite has one yaw attitude, with no rules by type and no limit of
  the yaw rate, as in RTKLIB-EX. The programs read no satellite antenna file
  (`file-satantfile`).
- RTK applies the tides of `pos1-tidecorr`, in relative positioning only; PPP applies them
  too. RTK learns a
  channel bias of single GLONASS and SBAS satellites only at a hold of fixed integers,
  with the GLONASS mode `fix-and-hold`. Its ionosphere options are off, ionosphere-free
  combination and estimate only.
- The single point solution uses the broadcast ionosphere model with the values of GPS
  or QZSS and the Saastamoinen troposphere, with no other choice. It takes broadcast,
  corrected broadcast or precise satellite states. It has no code bias files.
- An NMEA solution file has RMC, GGA and GST, as in RTKLIB-EX. GSA and GSV come from the
  library only.
- The solution status file is written for RTK and single point runs: it has no lines of
  PPP, and there is no reader of it.
- Positioning from files takes no packed input files (`.gz`, `.Z`, `.zip`, `.tar`,
  Hatanaka) and writes no trace file (`-x`). A single point run is always forward, as in
  RTKLIB-EX.
- An option file is read whole, but not every value of it works: the engines and the
  position writer cannot do some (see [option values that are not
  supported](library.md#option-values-that-are-not-supported)).
- No SBAS correction service and no SBAS log reader. SBAS type 9 broadcast records give
  SBAS satellite positions only.
- No RINEX 4, no RTCM 2 conversion, no general receiver format support, and no decoding
  of UBX TRK-MEAS, TRK-D5 and TRK-SFRBX.
- The RTCM 3 decoder reads no fields of the messages 1013, 1029 and 1041. RTKLIB-EX
  decodes them into its state; message 1041 is the NavIC ephemeris, which RTKLIB-EX
  decodes into an ephemeris of a NavIC satellite. Message 4073 is read by neither:
  RTKLIB-EX reads only its subtype and reports it as unsupported.
- State space corrections of orbit and clock work in the single point and RTK engines,
  from a store that the caller fills. Code and phase biases and the ionosphere correction
  are stored only. The programs and the live sessions take no corrections, and no
  correction message is written.
- The decoder of GPS and QZSS navigation messages reads no UTC parameters of the
  ionosphere page.
- NavIC has no stored positioning comparison.
- RINEX observation files that use BeiDou or NavIC time are refused. This is separate
  from BeiDou or NavIC satellite records inside a file with a supported time system.
- The RINEX reader does not store the GLONASS channel table of an observation header.
  The observation writer has no phase-shift input and leaves the signal strength digits
  blank. The navigation writer omits the time-system correction and the leap-second
  header lines.
- A serial stream has no TCP server output: a serial path with `#<port>` is refused.
- GUI: see [the GUI guide](gui.md) and the README for the hardware that was tried.

## Defects of C that rtklib2 fixes

The differences that fix a defect of the C code are in their own page, [Defects of the C
code that rtklib2 fixes](fixed-c-defects.md). It has the C file, function and lines of
each defect. This page keeps the limits and the differences that are design choices.

## RTK differences

The labels KD-RK3 and KD-RK12 are defined in the module documentation of
`rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`). The other RTK rows are in
the area "RTK" of this page, and the RTK defects of C are in the page of fixed defects.

| Label | When it applies | Result |
| --- | --- | --- |
| KD-RK3 | Base interpolation with a phase slip | Code stays interpolated while the phase is cleared. C clears both. |
| KD-RK12 | Baseline constraint with fewer than four double differences | The constraint row does not count toward the minimum of four rows. C can accept three double differences plus the constraint. |

The interpolation age still follows the smaller time difference, as in C. The process
noise of an estimated ionosphere still uses the rover elevation, as in C. Not every
changed branch has a stored comparison on real data.

## Differences in files and messages

- **GGA input.** The caller supplies the UTC calendar fields. Without an own geoid
  separation, the built-in geoid model gives it, as in RTKLIB-EX. GGA keeps its own rules
  for second rounding and for minutes that would print as 60.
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
- Time tag files: a four-byte record (the default) keeps only the low 32 bits of a
  position above 4 GiB, as in C. With `::P=8` the record keeps the whole position. The
  tick source and the timing of threaded replay and swap can differ from C.
- Live single point positioning uses navigation data from frames before each epoch. The
  C real-time server can also use navigation data that arrives afterwards in the same
  read. The bounded history can keep older records than the current and previous pair of
  C. The group delay comes from the first record in stable sorted order, which a late
  earlier record can replace. C uses the current record of the server. These choices can
  change live results.
- The live RTK session uses for a rover epoch the last complete base epoch with records
  that was pushed before it. The C real-time server uses the first base epoch of one read
  of its streams, so the two can pair epochs in another way. No test compares with C a run
  in which every rover epoch uses a base epoch about 1 s older, as a live run with a delay
  of the base data does.

## Differences by label

Each row below is complete on its own, with the C place at the reference commit.

## Time and coordinates

### K5 (satellite id)

- Kind: design choice.
- Defined in: `rtklib2_core::sat` (file `crates/rtklib2-core/src/sat.rs`).
- C place: `src/rtkcmn.c`: function `satid2no`, lines 475, 487.
- C does: C `satid2no` reads a satellite id with `sscanf`: a sign or text after the
  number is accepted, and blanks before the system letter give 0. A number that does not
  fit `int` has no defined result in C (`sscanf` with `%d`, lines 480 and 487).
- rtklib2 does: The id is read with `FromStr` of `Satellite`: a sign or text after the
  number is not a satellite, and blanks before the system letter are skipped. A number
  that does not fit is not a satellite.
- Effect: A valid id gives the same satellite. Only a malformed id differs. Chosen on
  purpose. A satellite id of a RINEX file has three characters, so it cannot hold a
  number that does not fit. The option `-x` of `convbin` can: C passes its text to
  `satid2no` (`app/consapp/convbin/convbin.c`, line 562), and rtklib2 refuses it as an
  option error.

### K6

- Kind: design choice.
- Defined in: `rtklib2_core::coord` (file `crates/rtklib2-core/src/coord.rs`).
- C place: `src/rtkcmn.c`: function `ecef2pos`, lines 2126-2131.
- C does: The loop of the geodetic conversion has no limit on the number of rounds.
- rtklib2 does: Stops after 100 rounds.
- Effect: The result can differ only for a point very near the centre of the Earth,
  where no receiver is.

### K4 (time)

- Kind: design choice.
- Defined in: `rtklib2_core::time` (file `crates/rtklib2-core/src/time.rs`).
- C place: `src/rtkcmn.c`: function `time2epoch`, lines 1640 and 1651-1656; function
  `time2gpst`, lines 1690-1691; function `time2bdt`, lines 1749-1751.
- C place: `src/sbas.c`: function `sbsdecodemsg`, lines 912-914; function
  `sbsupdatecorr`, line 432.
- C place: `src/rcv/ublox.c`: function `decode_snav`, line 1177.
- C does: C divides toward zero when it makes the calendar date, the GPS week and the
  BeiDou week. The source says that `time2epoch` is proper in 1970-2037 or 1970-2099. A
  time before 1970 gives a wrong date, and a time before the start of the GPS time
  (1980-01-06) or of the BeiDou time (2006) gives a week toward zero and a negative day
  of week. `sbsdecodemsg` (UBX RXM-SFRB) and `decode_snav` (UBX RXM-SFRBX) take the week
  of an SBAS message from `time2gpst`, so a message of the week before the GPS origin
  gets week 0, and `sbsupdatecorr` drops every message of week 0.
- rtklib2 does: Uses floor division: the true date of the proleptic Gregorian calendar,
  a negative week and a day of week of 0 to 6. The same rule holds in the path keywords
  `%W` and `%D` (`rtklib2_formats::keywords`), in the header of the solution file, in
  the RINEX navigation writers (the week of the transmission time, the frame time of
  GLONASS, the message time of SBAS, the BeiDou week). The GLONASS decoder follows it
  too (row KG4). A message of the week before the GPS origin has the week -1 in
  `SbasMessage::from_words` (`rtklib2_formats::navmsg::sbas`) and in the decoder of UBX
  RXM-SFRBX (`rtklib2_formats::ubx::sfrbx`), and `SbasNav::push` takes it, so a type 9
  message of that week gives a record.
- Effect: Only a time before the start of its time system differs. No receiver time lies
  there.

### K18

- Kind: stricter input check.
- Defined in: `rtklib2_core::time` (file `crates/rtklib2-core/src/time.rs`).
- C place: `src/rtkcmn.c`: function `epoch2time`, lines 1624-1626, 1630-1632; function
  `gpst2time`, lines 1676-1678; function `bdt2time`, lines 1736-1738.
- C does: `epoch2time` gives time 0 for a year outside 1970-2099 or a month outside
  1-12, and casts the calendar fields to `int`. `gpst2time` and `bdt2time` set the time
  of week to 0 when it is below -1E9 or above 1E9 and cast it to `int`. A value that
  does not fit `int`, and a NaN, has no defined result in C. For a negative time of week
  with a fraction C truncates the whole seconds and keeps a negative fraction. The
  products of the hour by 3600 and of the minute by 60 in `epoch2time` are `int`
  products and can overflow for a large hour or minute that still fits `int`.
- rtklib2 does: `Time::from_calendar`, `Time::from_gps_week` and `Time::from_bdt_week`
  return `Error::InvalidTime` for these inputs and never clamp, except a large hour or
  minute that fits `int`: `Time::from_calendar` computes its product in 64 bits and
  gives the time. For a negative time of week with a fraction they round the whole
  seconds down.
- Effect: A valid input gives the same time. For a negative time of week with a fraction
  the time is the same up to the rounding of the fraction. The case of an input outside
  the ranges is not measured on real data.

## Earth rotation and ocean loading

### KD-ER2

- Kind: stricter input check.
- Defined in: `rtklib2_formats::erp` (file `crates/rtklib2-formats/src/erp.rs`).
- C place: `src/rtkcmn.c`: function `readerp`, lines 2819-2869.
- C does: A line of more than 255 bytes is read in pieces, and a piece can give a record.
  A number with two points, such as `1.2.3`, is read as two numbers, and a number that is
  too large as infinity.
- rtklib2 does: Reads a line of up to 1,024 bytes and leaves out a longer one. A number with
  two points, or one that is too large for a finite value, ends the numbers of its line.
- Effect: Only damaged lines differ. Seen in made-up files only.

## Precise point positioning

### KD-PV1

- Kind: the value follows each call.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`); the function is
  `rtklib2_core::atmos::mops_delay`.
- C place: `src/sbas.c`: function `sbstropcorr`, lines 756-800.
- C does: Keeps the zenith delays of the last place and computes them again only when the
  place moves by more than 1E-7 rad or 1 m. The season and the height are then those of an
  earlier call.
- rtklib2 does: Computes them at each call.
- Effect: PPP with the MOPS troposphere model and the start of an estimated zenith delay.
  On a stored hour of data the positions differ by up to 0.4 mm.

## Navigation data

### K10

- Kind: design choice.
- Defined in: File `crates/rtklib2-core/src/spp/solution.rs`.
- C place: `src/pntpos.c`: function `estvel`, lines 622-627.
- C place: `src/rtkpos.c`: function `relpos`, lines 2176-2180 and 2195-2199.
- C does: C stores the covariance of a solution as `float`.
- rtklib2 does: Stores it as `f64`.
- Effect: More digits. Printed values can differ in the last digit, also a deviation in a
  GST sentence. A covariance that prints as zero keeps its sign, and this sign can differ
  from the C file (`-0.0000` against `0.0000`). It happens in the mode `fixed`, where the
  covariances of the position are very small. A solution right at a limit can fall on the
  other side than in C: the limit `out-maxsolstd`, and the check of the two directions of
  a combined run. Read from the source; no stored run shows it.

### KB4

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::beidou` (file
  `crates/rtklib2-formats/src/navmsg/beidou.rs`).
- C place: `src/rcv/ublox.c`: function `decode_cnav`, lines 1062-1065.
- C does: A BeiDou subframe id outside 1 to 5 returns -1, an error.
- rtklib2 does: Gives `None` (`Ok(None)` in `SfrbxDecoder`).
- Effect: `convbin` skips both, so its output is equal.

### KG2

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::glonass` (file
  `crates/rtklib2-formats/src/navmsg/glonass.rs`).
- C place: `src/rcv/ublox.c`: function `decode_gnav`, lines 1127-1135, 1147-1154.
- C does: A GLONASS string with a wrong Hamming code or a string number outside 1 to 15
  returns -1, an error. The other reasons for no record return 0.
- rtklib2 does: Gives `None` for a wrong Hamming code or a bad string number. The other
  reasons give `None` too, as C gives no record.
- Effect: No record in both cases. Only the error value differs.

### KG3

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::glonass` (file
  `crates/rtklib2-formats/src/navmsg/glonass.rs`).
- C place: `src/rcv/ublox.c`: function `decode_gnav`, lines 1160-1164.
- C does: C reads the UTC parameters of GLONASS string 5.
- rtklib2 does: Does not read them: no type of the library holds them.
- Effect: No GLONASS UTC parameters from UBX.

### D11

- Kind: design choice.
- Defined in: `rtklib2_core::ephemeris` (file `crates/rtklib2-core/src/ephemeris.rs`).
- C place: `src/rtkcmn.c`: function `uniqeph`, lines 2980-2993; function `uniqgeph`,
  lines 3026-3031.
- C does: C sorts the records of all satellites in one list and compares each record
  only with the last record that it kept. Two duplicates with another kept record
  between them both stay.
- rtklib2 does: Removes the duplicate that comes second by one key rule for each kind of
  record, so the list does not depend on the order of `Navigation::insert` and
  `Navigation::merge`.
- Effect: On the mixed RINEX 3.04 navigation file of one day that is stored with the
  tests, C keeps 3010 Kepler records and rtklib2 keeps 3002. The 8 removed records are
  second twins of Galileo I/NAV pairs and do not change the satellite state.

### K9

- Kind: wider counter.
- Defined in: `rtklib2_core::ephemeris` (file `crates/rtklib2-core/src/ephemeris.rs`).
- C place: `src/rtkcmn.c`: function `cmpeph`, lines 2961-2962, 2964-2968; function
  `uniqeph`, line 2978.
- C does: C `cmpeph` casts a difference of seconds to `int`, which wraps for 2^31 s or
  more (about 68 years). `uniqeph` sorts with `qsort`, which is not stable.
- rtklib2 does: Compares the seconds exactly and sorts with a stable sort, so records
  with equal keys keep the order of the input.
- Effect: No wrapped comparison and a repeatable order of records.

### KE1

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::galileo_inav` (file
  `crates/rtklib2-formats/src/navmsg/galileo_inav.rs`).
- C place: `src/rcv/ublox.c`: function `decode_inav`, lines 948-951, 957-960, 975-978.
- C does: A Galileo I/NAV page with wrong even and odd bits, a page with a wrong CRC,
  and a record whose SVID is not the satellite of the message give -1, an error.
- rtklib2 does: Gives `None`. A word count below 8 is an error in both.
- Effect: `convbin` skips such a message in both programs, so no record differs.

### KE2

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::galileo_inav` (file
  `crates/rtklib2-formats/src/navmsg/galileo_inav.rs`).
- C place: `src/rcv/ublox.c`: function `decode_fnav`, lines 996-1045, 1019-1027, 1032;
  function `decode_rxmsfrbx`, lines 1225-1228.
- C place: `src/rcvraw.c`: function `decode_gal_fnav_ion`, lines 490-503.
- C does: C decodes Galileo F/NAV (E5a, `sigId` 3) messages, and keeps the ionosphere
  values of F/NAV page type 1 when page type 4 gives a record of the satellite.
- rtklib2 does: Does not decode F/NAV: `SfrbxDecoder` gives `Ok(None)` for it.
- Effect: With E5a pages C can hold newer ionosphere values than
  `GalileoInav::ionosphere` gives.

### KE3

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::galileo_inav` (file
  `crates/rtklib2-formats/src/navmsg/galileo_inav.rs`).
- C place: `src/rcvraw.c`: function `decode_gal_inav_ion`, lines 341-354; function
  `decode_gal_inav_utc`, lines 356-373.
- C place: `src/rcv/ublox.c`: function `decode_inav`, lines 981-982.
- C does: C reads the GST-UTC values of word type 6 and keeps the ionosphere values of
  word type 5 in one value for the decoder.
- rtklib2 does: Skips the GST-UTC values: no type of the library holds them. A record
  still needs a word of type 6 that was stored once, as in C. The ionosphere values are
  kept in one value for the decoder, not as an event.
- Effect: The GST-UTC values are not given to the caller.

### KE4

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::galileo_inav` (file
  `crates/rtklib2-formats/src/navmsg/galileo_inav.rs`).
- C place: `src/rcv/ublox.c`: function `decode_inav`, line 928; function `decode_fnav`,
  line 998.
- C does: The option `-GALFNAV` skips I/NAV messages and `-GALINAV` skips F/NAV
  messages.
- rtklib2 does: Has no Galileo selection options.
- Effect: The decoder decodes I/NAV always and F/NAV never.

### KE6

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::galileo_inav` (file
  `crates/rtklib2-formats/src/navmsg/galileo_inav.rs`).
- C place: `src/rcvraw.c`: function `decode_gal_inav_eph`, line 327.
- C does: C sets `iodc` of a Galileo record to the IODnav.
- rtklib2 does: Sets `iodc` to 0, as the RINEX reader gives for Galileo.
- Effect: The `iodc` of a Galileo record from a UBX log is 0.

### KQ1

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::gps_lnav` (file
  `crates/rtklib2-formats/src/navmsg/gps_lnav.rs`).
- C place: `src/rcv/ublox.c`: function `decode_ionutc`, lines 881-883; function
  `decode_nav`, lines 918-921.
- C place: `src/pntpos.c`: function `ionocorr`, lines 225-229.
- C does: C keeps the UTC values of a QZSS satellite in `utc_qzs` and the ionosphere
  values in `ion_qzs`. Its single point solution reads `ion_qzs` only with the option
  `IONOOPT_QZS`.
- rtklib2 does: Gives no UTC values of a QZSS satellite, as for GPS. Subframe 4 or 5 of
  a QZSS satellite gives `NavEvent::QzssKlobuchar` when a slot holds the page with SV id
  56. The slot of the subframe that came in is cleared after the try, as in C. The single
  point solution reads the ionosphere values only with `SppIonosphere::BroadcastQzss`.
- Effect: The UTC values of a QZSS satellite are not given to the caller.

### KQ3

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::gps_lnav` (file
  `crates/rtklib2-formats/src/navmsg/gps_lnav.rs`).
- C place: `src/rcvraw.c`: function `decode_frame_eph`, line 1084.
- C place: `src/rtkcmn.c`: function `adjgpsweek`, lines 2029-2034.
- C does: C makes the week of a GPS or QZSS record from the computer clock
  (`adjgpsweek`).
- rtklib2 does: Makes the week with the `time` argument of the decoder, for GPS and QZSS
  alike.
- Effect: A log gives the same week on every run and on every computer.

### KG4

- Kind: design choice.
- Defined in: `rtklib2_formats::navmsg::glonass` (file
  `crates/rtklib2-formats/src/navmsg/glonass.rs`).
- C place: `src/rcvraw.c`: function `decode_glostr_eph`, lines 961-970.
- C place: `src/rtkcmn.c`: function `time2gpst`, lines 1690-1691.
- C does: `decode_glostr_eph` takes the week from `time2gpst`, which divides toward zero
  (line 1691), so a time before 1980 gives a week toward zero. This is the same C
  behavior as in the row K4 (time).
- rtklib2 does: Follows the floor division of `Time::to_gps_week`, as the row K4 (time).
- Effect: Only a time before 1980 differs.

### K16

- Kind: stricter input check.
- Defined in: `rtklib2_core::ephemeris::sisa_index` (file
  `crates/rtklib2-core/src/ephemeris.rs`).
- C place: `src/rinex.c`: function `sisa_index`, lines 236-240.
- C does: A SISA value below 0 or above 6.0 gives index 255. A NaN passes these tests
  and the later ones, and the last line casts the rounded NaN to `int`. This cast has no
  defined result in C.
- rtklib2 does: A NaN gives index 255.
- Effect: A finite value gives the same index. C reads the numbers of a RINEX file with
  `strtod` (`src/rtkcmn.c`, line 1591), which takes the text `nan`, so a C run can reach
  this cast from a file (`src/rinex.c`, line 1266). rtklib2 refuses that text (row K7 on
  the page of fixed defects), so only a caller of the library can pass a NaN.

### K17

- Kind: design choice.
- Defined in: `rtklib2_core::ephemeris::GlonassEphemeris::position` (file
  `crates/rtklib2-core/src/ephemeris/glonass.rs`).
- C place: `src/ephemeris.c`: function `geph2pos`, lines 376-379.
- C does: C integrates the GLONASS orbit in steps of 60 s until the time left is 1E-9 s
  or less. It has no limit on the number of steps, so a time far from `toe` takes very
  long. From about 5.8E17 s, and for an infinite time, a step of 60 s no longer changes
  the time left, and the loop does not end. For a time that is NaN the test
  `fabs(t)>1E-9` is false at once and C gives the position of `toe`.
- rtklib2 does: Takes at most 100 000 steps (6 000 000 s, about 69 days). A time farther
  from `toe`, or a time that is not finite, gives a position with NaN values. The
  function never panics.
- Effect: Within the limit the integration is the same. A time beyond the limit gives
  NaN values here. This page does not claim that real data holds such a time.

### KD-BT1

- Kind: stricter input check.
- Defined in: File `crates/rtklib2-formats/src/navmsg/bits.rs`.
- C place: `src/rtkcmn.c`: function `getbitu`, lines 848-854; function `getbits`,
  lines 855-860; function `setbitu`, lines 869-876; function `setbits`, lines 878-881.
- C place: `src/rcvraw.c`: function `getbitg`, lines 110-114.
- C does: The functions take the position and the length as `int` and do not check the
  buffer. A field that is not inside the buffer reads or writes memory that the buffer
  does not hold, and C has no defined result for that. A field wider than 32 bits gives
  its low 32 bits in `getbitu` and `getbits`. The writers shift by a count out of range
  for a field of 0 bits or wider than 32 bits, which has no defined result (in practice
  `setbitu` then writes nothing). A field of 0 bits gives 0 in the readers, and
  `getbitg` gives a zero with the sign of the bit at its position.
- rtklib2 does: The readers give `None` for a field that is not completely inside the
  buffer or is wider than 32 bits, and a sign-magnitude field of 0 bits gives `None`.
  The writers write nothing and give `None` in the same cases. A field of 0 bits gives
  0 (`get_bitu`, `get_bits`) or writes nothing and gives `Some` (`set_bitu`, `set_bits`)
  when its position is inside the buffer or at its end, and `None` when the position is
  past the end. The readers of split fields give 0 for no part and follow `get_bitu` for
  each part.
- Effect: A field inside the buffer and up to 32 bits gives the same bits as in C,
  except a sign-magnitude field of 0 bits. A field outside the buffer gives no value
  here, where C reads other memory. This page does not claim that real data reaches such
  a field.

### KD-SB1

- Kind: stricter input check.
- Defined in: `rtklib2_formats::navmsg::sbas` (file
  `crates/rtklib2-formats/src/navmsg/sbas.rs`; function `SbasNav::push`).
- C place: `src/sbas.c`: function `decode_sbstype9`, lines 237-242.
- C place: `src/rtkcmn.c`: function `gpst2time`, line 1676.
- C does: The time of the record is `gpst2time(week, tow + t)`. The sum is an `int` sum,
  and it has no defined result when it overflows. `gpst2time` sets a time of week
  below -1E9 or above 1E9 to 0, so the record gets the start of the week.
- rtklib2 does: The sum saturates, and `Time::from_gps_week` (row K18) gives an error
  for a time of week beyond 1E9 s, so `SbasNav::push` gives no record.
- Effect: A message that `SbasMessage::from_words` or the decoder of UBX RXM-SFRBX makes
  has a time of week inside one week and gives the same record as C (a message of the
  week before the GPS origin differs by the row K4 (time)). Only a hand-built message
  reaches the case. This page does not claim that real data holds one.

## Precise orbits and clocks

### KD-SP3

- Kind: design choice.
- Defined in: `rtklib2_formats::sp3` (file `crates/rtklib2-formats/src/sp3.rs`).
- C place: `src/preceph.c`: function `readsp3b`, lines 222-255.
- C does: The reader stores the velocity records and tests the prediction flags. No
  function that uses the precise orbits reads the velocities.
- rtklib2 does: Does not keep velocity records and flags.
- Effect: Positions and clocks are the same.

### KD-SP4

- Kind: stricter input check.
- Defined in: `rtklib2_formats::sp3` (file `crates/rtklib2-formats/src/sp3.rs`).
- C place: `src/preceph.c`: function `readsp3b`, lines 174-261.
- C does: An axis of a position that is missing is 0 in the position. A number is the
  longest prefix of its field that parses. A line of more than 1,023 bytes is read in
  pieces.
- rtklib2 does: A position with a missing axis is no position. A field that is no whole
  finite number is a missing value, and a line of more than 1,024 bytes is left out.
- Effect: Only damaged files and records with a missing axis differ. Seen in made-up
  files only.

## Positioning

### K11

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkcmn.c`: function `filter_`, lines 1459-1478; function `ludcmp`, lines
  1344, 1362; function `matinv`, line 1392.
- C place: `src/rtklib.h`: constant `MAXERRMSG`, line 290.
- C does: The inverse of the measurement update (`matinv`) is used as it is: C has no
  test for a value that is not finite in it. Error texts are cut at `MAXERRMSG`.
  `matinv` refuses only a zero pivot (`ludcmp`, lines 1344 and 1362; `matinv`, line
  1392), and the C lines do not show when a finite matrix gives an inverse that is not
  finite. This row is the case of finite inputs. A non-finite input value is the row D20
  on the page of fixed defects.
- rtklib2 does: `geometry::invert_finite` gives `None`, an error, for such an inverse. The
  measurement update of the RTK engine uses no inverse (row KD-RK18 on the page of fixed
  defects); there a gain that is not finite gives the error. Events have no length limit.
- Effect: The epoch gives an error and the state stays.

### D5

- Kind: design choice.
- Defined in: `rtklib2_core::spp` (file `crates/rtklib2-core/src/spp.rs`).
- C place: `src/pntpos.c`: function `estvel`, lines 608-630; function `estpos`, line
  450; function `raim_fde`, lines 478 and 531.
- C place: `src/rtkpos.c`: function `rtkpos`, line 2374.
- C does: With fewer than 4 rows, a failed least squares or no convergence, C has no
  velocity result, but it prints a velocity 0 and the deviations `qv` that it still
  holds: those of the last epoch with a velocity, or 0 after a kept RAIM trial.
- rtklib2 does: `Solution::velocity` is `None` where C has no velocity result.
- Effect: A user cannot tell the old values of C from a result.

### D6

- Kind: design choice.
- Defined in: `rtklib2_core::spp` (file `crates/rtklib2-core/src/spp.rs`).
- C place: `src/pntpos.c`: function `rescode`, line 293; function `resdop`, line 561.
- C does: C reads only the first 96 observations of an epoch (`MAXOBS`), also for the
  velocity estimate.
- rtklib2 does: Has no limit.
- Effect: An epoch with more than 96 observations is used whole.

## RTK

### KD-RK3

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `intpres`, lines 1494-1496.
- C place: `src/rinex.c`: function `decode_obsdata`, lines 920-921.
- C does: With the time interpolation of the base, a slip flag clears the phase and the
  code.
- rtklib2 does: A slip flag clears only the phase. The code stays interpolated, because
  the flag belongs to the phase: the C RINEX reader takes it only from a phase field.
- Effect: The interpolated base code is kept when the phase is cleared.

### KD-RK12

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `ddres`, lines 1431-1432; function `relpos`, line
  2096.
- C does: The test "fewer than 4 rows" also counts the row of the baseline length
  constraint. With the constraint and 3 double differences C gives a solution.
- rtklib2 does: The test counts only the double-difference rows.
- Effect: With fewer than four double differences no solution is given, even with the
  constraint.

### KD-RK11

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `varerr`, line 445.
- C does: With the ionosphere-free combination C multiplies the variance by the factor 9
  for every frequency pair (`SQR(3.0)`).
- rtklib2 does: Multiplies by the sum of the squared coefficients of the two frequencies
  of each satellite (8.870 for GPS L1/L2, 6.699 for L1/L5 and E1/E5a, 8.752 for GLONASS
  G1/G2).
- Effect: Positions and deviations of a run with the combination change. A stored run
  (`gps_iflc`) reaches this case.

### D12

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtklib.h`: constant `MAXERRMSG`, line 290.
- C does: Error and warning messages are limited to `MAXERRMSG` (4096) bytes.
- rtklib2 does: Events have no length limit.
- Effect: A long event text is whole.

### D15

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/postpos.c`: function `procpos`, line 461.
- C does: C skips a rover epoch that has no record.
- rtklib2 does: A rover epoch with no record of the systems gives
  `Error::NoObservations`. The engine keeps its states, and the events, double
  differences and baseline rows of the call are empty.
- Effect: The caller sees the empty epoch.

### D19

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkcmn.c`: function `sat2freq`, lines 780-782.
- C place: `src/rinex.c`: function `decode_obsh`, lines 490-497.
- C place: `src/rtkpos.c`: function `udbias`, lines 849-851, 906-920; function `ddres`,
  lines 1320 and 1327; function `zdres`, line 1053; function `relpos`, line 1996;
  function `selsat`, line 475; function `detslp_gf`, line 747.
- C does: For a GLONASS satellite with no ephemeris record, C takes the channel from the
  observation header line `GLONASS SLOT / FRQ #`. With an elevation mask of 0 or below
  such a satellite stays a common satellite and gets a phase bias state, and the offset
  of `udbias` adds that state to every phase bias of the frequency.
- rtklib2 does: Keeps no table of header channels, so a G1 or G2 code of such a
  satellite has no frequency and the satellite has no position and no residual.
- Effect: Without the ionosphere-free combination, in a double difference of two GLONASS
  satellites with different channels the offset does not cancel, so the float position
  and the events can differ. These events are the slip message of `detslp_gf` (line 747,
  `RtkEvent::SlipGeometryFree` in rtklib2) and the trace line of `udbias` at the reset
  of a phase bias after an outage (line 851, `RtkEvent::OutageReset` in rtklib2). With
  the combination the position differs only in the last bits, and the bias values and
  events can differ.

### KD-RK1

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `intpres`, lines 1457-1468.
- C does: With the time interpolation of the base, C replaces its saved base epoch only
  when a base epoch is less than 0.025 s from a rover epoch. With base epochs off the
  rover time grid it interpolates against the saved epoch, as long as that epoch is not
  older than twice `maxtdiff` (line 1468). After that it uses the current base epoch.
- rtklib2 does: Keeps the last two base epochs that it got and interpolates between the
  current one and the one before it.
- Effect: Results equal C when every base epoch is paired once with a rover epoch less
  than 0.025 s away. A missing base epoch, or an early end before the relative step, can
  give other results.

### KD-RK15

- Kind: design choice.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`).
- C place: `src/rtkpos.c`: function `udion`, lines 588-596.
- C place: `src/rtkcmn.c`: function `filter`, line 1486.
- C does: The start variance of the ionosphere state follows the baseline length by the
  model of the code (`SQR(std[1]*bl/1E4)` at line 590; the noise of line 596 also scales
  with the length). At a baseline length of 0 the variance is 0 and the filter leaves
  the state out, and when the length grows the state gets only the noise of each epoch.
- rtklib2 does: Starts no state until the baseline length is above 0, then starts it
  with the start variance.
- Effect: The ionosphere state has its start variance after a zero baseline.

### KD-LA2

- Kind: stricter input check.
- Defined in: `rtklib2_core::lambda` (file `crates/rtklib2-core/src/lambda.rs`).
- C place: `src/lambda.c`: function `reduction`, lines 80-88.
- C does: The reduction has no limit for the number of exchanges.
- rtklib2 does: The reduction stops after 100000 exchanges with `Error::NotConverged`.
- Effect: None is known. The largest number seen with real data is 792 (1169 calls, up to 51
  ambiguities).

## Post-processing

### KD-PP3

- Kind: design choice.
- Defined in: `rtklib2_core::post::combine` (file
  `crates/rtklib2-core/src/post/combine.rs`).
- C place: `src/postpos.c`: function `combres`, lines 608, 612 and 633.
- C does: A combined run writes no line for an epoch whose two solutions have the same
  status, when a covariance of one of them has no inverse. With dynamics, a solution
  without a velocity counts as velocity 0 with the velocity covariance of an earlier epoch.
- rtklib2 does: Takes the whole forward solution of that epoch, also when one of the two
  solutions has no velocity in a run with dynamics.
- Effect: The epoch stays in the result. For a missing velocity C can give the mean
  position instead; read from the source, no stored data has such an epoch. In a combined
  run of the mode `fixed` with dynamics the velocity covariance is zero and has no inverse:
  RTKLIB-EX writes no solution line, rtklib2 gives the forward solution of each epoch
  (120 lines in the stored run).

### KD-PP8

- Kind: stricter input check.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/rinex.c`: function `readrnxfile`, lines 1690-1697.
- C place: `src/postpos.c`: function `readobsnav`, lines 733-775.
- C place: `src/rtkpos.c`: function `rtkpos`, lines 2402-2416.
- C place: `src/postpos.c`: function `execses_r`, lines 1253-1275; function `execses_b`,
  lines 1312-1328; function `postpos`, lines 1410, 1450-1453, 1482-1487.
- C does: A post-processing run goes on without an input file that is not there or cannot
  be read, and without a third receiver, with no message. RTKLIB-EX takes the base as the
  rover when the rover has no epoch in the span. When the base has none, it writes a file
  with the header only, or with `out-outsingle` on the single point solutions of the rover.
  With names and station lists it does the following, with no message: a `%r` or `%b`
  keyword with an empty list gives no run; a list is not used when no input has its
  keyword, so the output name keeps the keyword; a time keyword with no start stays as
  written; with no session length, or one above 100 days, the span is split at 100 days;
  names above 1,000 files are cut.
- rtklib2 does: Ends the run with an error that names the file, before any output is made.
  The same holds for a file that is not a RINEX file of the kind of its list. A receiver
  with no epoch in the span is an error too. In the mode `fixed`, a rover with no position
  is an error, where C writes a file with the header only. With names and station lists: an
  empty list for a keyword, several names that no input takes and a time keyword with no
  start are errors (one name of a list fills the output name also when no input takes it);
  the span is not split at 100 days; more than 100,000 names are an error. In a call with
  several `.pos` files the error is the result of that file, and the others are done, as
  with RTKLIB-EX.
- Effect: A run over a wrong file name gives an error where C gives a solution from fewer
  files.

### KD-PP10

- Kind: design choice.
- Defined in: `rtklib2_core::post` (file `crates/rtklib2-core/src/post.rs`).
- C place: `src/postpos.c`: function `inputobs`, lines 286-298; function `execses`, line
  1155.
- C place: `src/rtkcmn.c`: function `cmpobs`, lines 3101-3102.
- C does: In a forward run without time interpolation, the search for the base epoch of
  the first rover epoch starts at the first record of the sorted observations. When the
  rover epoch is not more than 0.025 s after the first base epoch, that record is a rover
  record. The first distance is then 0, and C takes the first base epoch.
- rtklib2 does: Takes the base epoch that is closest to the first rover epoch too.
- Effect: The first epoch can get another base epoch, so its age and solution can differ.
  This needs two first base epochs not more than 0.05 s apart. Read from the source; no
  stored data has base epochs that close.

### KD-PP16

- Kind: design choice.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/postpos.c`: function `execses`, lines 1150-1213.
- C does: A run makes the events file `_events.pos`, also when the rover file has no time
  mark. It then has the header only. Without an output name it makes `_events.pos` in the
  working folder. When the events file cannot be made, for example beside `/dev/null`, it
  writes no solution (read in the source).
- rtklib2 does: Makes the file only when there is a time mark in the time span. An events
  file of an earlier run stays as it is, and the command names it. It makes none for
  standard output, a device or a named pipe.
- Effect: A run without marks writes one file less.

### KD-PP18

- Kind: stricter input check.
- Defined in: `rtklib2_formats::station` (file `crates/rtklib2-formats/src/station.rs`).
- C place: `src/rtkcmn.c`: function `getstapos`, lines 4185-4294.
- C does: A position is computed from a latitude beyond 90 degrees of a station list, a
  SINEX value that is not a number is read as 0, and a long line is read in pieces of 255
  bytes.
- rtklib2 does: Gives no position for such a line of a list, leaves out such a SINEX
  line, and leaves out a line of more than 1,024 bytes.
- Effect: A wrong line of a station file gives an error where C gives a base position far
  away and no solution. Seen with changed copies of the test files only.

### KD-PP19

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::join_obs` (file
  `crates/rtklib2-formats/src/rinex/obs_select.rs`).
- C place: `src/rinex.c`: function `readrnxobs`, lines 1156-1162.
- C does: Several observation files of one receiver are read as one list. A time mark of a
  later file that is earlier than the first epoch of that file, and stands behind its
  second epoch, goes back by one epoch only.
- rtklib2 does: The mark goes to the first epoch of its file.
- Effect: C can draw the position of the mark back from the first two epochs of the later
  file. In a made-up file the height differs by 0.6 m.

### KD-AN4

- Kind: design choice.
- Defined in: `rtklib2_formats::antex` (file `crates/rtklib2-formats/src/antex.rs`).
- C place: `src/rtkcmn.c`: function `decodef`, lines 2462-2472; function `readngspcv`,
  lines 2490-2535; function `readantex`, lines 2556-2564, 2590-2592 and 2597-2601.
- C does: A value of an antenna file that is no number is 0. An offset row with fewer
  than three numbers is skipped, so the offset is 0. The numbers that a variation row of
  an NGS file does not have are 0. A validity date of a satellite antenna that cannot be
  read is taken as no date. An entry that has no end is dropped with no word.
- rtklib2 does: Leaves out an entry with a value that is not a finite number, with a
  missing number, a satellite antenna with such a date, or an entry with no end, and
  names its line. An ANTEX variation row that ends
  before 90 degrees is kept with its last value up to 90 degrees, as in C.
- Effect: A damaged antenna file gives no values of zero. No stored file has such an
  entry.

## Solution and text formats

### KD-KW2

- Kind: design choice.
- Defined in: `rtklib2_formats::keywords` (file
  `crates/rtklib2-formats/src/keywords.rs`).
- C place: `src/rtkcmn.c`: function `reppath`, lines 3510-3550.
- C does: The path keyword function `reppath` returns a status: 1 keywords replaced, 0
  no valid keyword in the path, -1 no valid time.
- rtklib2 does: Returns the text, and the error `Error::PathKeyword` for the case -1.
- Effect: The post-processing runs compare the output names instead.

### KD-R37-2

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_gga`, line 1364.
- C does: The writer converts GPS time to UTC.
- rtklib2 does: The caller gives UTC as `CalendarFields` in `GgaFix::utc`.
- Effect: Use `Time::gps_to_utc` and `Time::to_calendar` of `rtklib2-core` first.
  `GgaFix::from_solution` converts the time by itself.

### KD-R37-4

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_gga`, lines 1350 and 1375.
- C does: C has a fixed HDOP of 1.0 and prints 0 for the age of a single solution.
- rtklib2 does: With `hdop: None` it prints 1.0 and with `age: None` it prints 0.0. A
  value in the field prints that value.
- Effect: Equal to C when the fields are `None`.

### KD-R37-5

- Kind: design choice.
- Defined in: `rtklib2_formats::nmea` (file `crates/rtklib2-formats/src/nmea.rs`).
- C place: `src/solution.c`: function `outnmea_gga`, line 1365.
- C does: C carries the second when the fraction is 0.995 or more.
- rtklib2 does: The calendar second has lost low bits, so the carry test uses 0.995
  minus 2^-47 s (about 7.1e-15 s).
- Effect: A fraction within 7.1e-15 s below 0.995 carries here and not in C. Every carry
  of C is a carry here. This holds for a caller that gives calendar time to `gga`. A
  sentence made from a solution carries on the time itself, as C.

### K12

- Kind: wider counter.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/rtkcmn.c`: function `time2gpst`, lines 1687-1695.
- C place: `src/postpos.c`: function `outheader`, lines 150-154; function
  `outinvalidtm`, line 380.
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: function `main`, line 115.
- C does: C casts the GPS week to `int`, which is implementation-defined for a week that
  does not fit, and `week++` at the week rollover (line 380) overflows an `int` at the
  largest week: C has no defined result there. A week that does not fit `int` is a time
  more than 41 million years away. With an empty program text C prints its own version
  line.
- rtklib2 does: Stops the week at `i32::MIN` or `i32::MAX`, and counts the rollover in
  64 bits. An empty program text is printed as it is.
- Effect: No wrapped or undefined week. `rnx2rtkp` always sets the program text, so the
  second case does not occur in C runs.

### KD-PS2

- Kind: design choice.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `outpos`, lines 1257 and 1259-1263.
- C does: A NaN is printed by the C library, as `nan` (or `-nan` on some systems),
  padded to the width of its column.
- rtklib2 does: Prints `NaN`, padded to the width of the column. An infinite value
  prints as `inf` or `-inf` in both.
- Effect: The text of NaN is fixed on every system and differs from the C text (`nan`,
  `-nan`). The column keeps its width. The same choice as in the rows KD-O8 and KD-NW3.
  The C text is read from the sources and the rules of the C library, not from a run.
  This page does not claim that a solution of a program holds a NaN.

### KD-PS10

- Kind: design choice.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `readsolopt`, lines 765-776.
- C place: `src/solution.c`: function `decode_solopt`, lines 727-731.
- C does: C takes the form of the lines from the first 100 lines of a file. It takes the
  time label from the last header line among them that holds `GPST`, `UTC` or `JST`,
  also when that line names an input file.
- rtklib2 does: Takes form, separator and time label from each column line, wherever it
  stands. The base station line and the legend belong to the next column line.
- Effect: A file with a long header and two joined files read right. The difference
  needs a header that `rnx2rtkp` writes only with many input files or after a join. Read
  from the C source; the C reader was not run.

### KD-PS11

- Kind: design choice.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `inputsol`, lines 801-821.
- C place: `src/solution.c`: function `tonum`, lines 124-128.
- C place: `src/postpos.c`: function `outinvalidtm`, line 385.
- C does: C drops a line that does not decode, with no message. It reads the leading
  number of a field such as `12ab`, takes a field with no number as 0, moves all later
  fields for an empty field between two separators, and drops a last line with no line
  end. The events file of `rnx2rtkp` can hold lines that end with
  `Q=0, Time mark is not valid`: in the default form C reads such a line as latitude,
  longitude and height 0 with quality 0.
- rtklib2 does: Gives one error for each such line, also one for data lines that have no
  column line.
- Effect: Nothing is lost in silence, and no text becomes a position. A caller can skip
  the errors. Read from the C source; the C reader was not run. No line of this kind was
  seen in real data.

### KD-PS12

- Kind: wider counter.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `covtosol`, lines 160-168; function
  `covtosol_vel`, lines 180-188.
- C place: `src/solution.c`: function `decode_solxyz`, lines 449, 461-462 and 483.
- C place: `src/solution.c`: function `decode_solllh`, lines 511-512, 525-526 and 549;
  function `decode_solenu`, lines 566-567, 579-580 and 601.
- C does: C keeps the covariances, the age and the ratio in single precision, sets a
  quality number above 7 to 0 and keeps the number of satellites in 8 bits.
- rtklib2 does: Keeps `f64` values, and the quality number and the number of satellites
  as the file has them.
- Effect: Values can differ from C in their last bits, and large numbers are not cut.
  Read from the C source; the C reader was not run.

### KD-PS15

- Kind: design choice.
- Defined in: `rtklib2_formats::pos` (file `crates/rtklib2-formats/src/pos.rs`).
- C place: `src/solution.c`: function `outsols`, line 1745.
- C does: In the form east, north, up with no base station C writes the header and no
  solution line, with no message.
- rtklib2 does: `PosWriter::with_options` gives an error and writes nothing.
- Effect: A run of `rnx2rtkp` in single mode with the option `-a` writes a file that
  holds only a header. A stored run of the tests shows it.

## Option files

### KD-OF7

- Kind: design choice.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `str2opt`, lines 281-286; function `str2enum`, line 232.
- C does: Takes `nan`, an infinite or hexadecimal number, a whole number out of range and
  a word that runs over the list of words (`off,1:on` is `off`). In runs of the C
  program `nan` or an infinite number gave no solution line and no message, `0x14` was
  20, and 99999999999 as `pos1-navsys` switched all systems on.
- rtklib2 does: Does not use such a value: the earlier value stays, and a note says so.
- Effect: A file with such a value does not give the options that C takes from it.

### KD-OF8

- Kind: design choice.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `opt2str`, line 306.
- C does: Writes a number with 15 digits (`%.15g`), so a value with 16 or 17 digits
  changes in its last place.
- rtklib2 does: Writes the fewest digits that give the same value.
- Effect: A written file gives the same numbers back. Up to 15 digits the text equals the
  text of C. Read from the C source.

## RINEX

### KD-O1

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rinex/header_text.rs`.
- C place: `src/rinex.c`: function `outrnxobsh`, lines 2301-2319.
- C does: A text field of a RINEX header (`%-20.20s`) is cut and padded by bytes.
- rtklib2 does: Counts characters.
- Effect: Equal to C for ASCII. A text with a non-ASCII character is cut at another
  place.

### K3 (RINEX observation)

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rinex/obs.rs`.
- C place: `src/postpos.c`: function `inputobs`, lines 280 and 327.
- C place: `src/rtklib.h`: constant `DTTOL`, line 260.
- C does: C `inputobs` groups the records that `sortobs` sorted and merges records that
  are less than `DTTOL` (0.025 s) apart into one epoch.
- rtklib2 does: Each epoch record of the file is one epoch, also when two records have
  the same time. Merging needs a time per satellite.
- Effect: Two records less than 0.025 s apart stay two epochs.

### K19

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::read_obs` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/rtkcmn.c`: function `cmpobs`, lines 3097-3104; function `sortobs`,
  lines 3110-3128 (`qsort` at line 3118, removal of equal records at lines 3120-3128).
- C place: `src/postpos.c`: function `readobsnav`, line 782.
- C does: The RINEX reader of C keeps both records; `rnx2rtkp` calls `sortobs` after
  reading (`src/postpos.c` line 782), and so does the real-time server (`src/rtksvr.c`
  line 175). `sortobs` sorts all records with `qsort` by time, receiver and satellite,
  then keeps the first record of each run with the same satellite, receiver and time. Of
  two records of one satellite in one epoch the sorted order decides which one stays.
  The C standard leaves the order of equal elements of `qsort` unspecified, so which
  record stays is not defined.
- rtklib2 does: Of two records of one satellite in one epoch record the reader keeps the
  first in the file and drops the later one. The RTK engine, given two records of one
  satellite in one epoch, sorts by satellite and keeps the first. The single point
  engine drops both when they stand side by side, as the single point solution of
  RTKLIB-EX does. The records of two epoch records with the same time stay, one in each
  epoch (row K3).
- Effect: The solution of a file with such records can differ from C where the two
  records differ. The case is read from the sources and not measured on real data. No
  such file was seen.

### K20

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::read_obs` (file
  `crates/rtklib2-formats/src/rinex/obs.rs`).
- C place: `src/rinex.c`: function `decode_obsdata`, line 834.
- C does: Keeps only the bits 0 and 1 of the loss of lock digit (`&3`).
- rtklib2 does: The reader stores the whole digit of the file (0 to 9). The engines
  read only the bits 0 and 1 (row D14 on the page of fixed defects), and a field with a
  blank value is empty when these two bits are 0.
- Effect: A position is the same as in C. A caller of the library that reads the stored
  digit sees the bits 2 and 3 that C removes.

### KD-NW1

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outrnxnavh`, lines 2736-2745.
- C does: The navigation writer writes any version number.
- rtklib2 does: A version outside 2.10 to 2.12 and 3.00 to 3.05 gives
  `Error::UnsupportedVersion`.
- Effect: No file with a version that no reader knows.

### KD-NW2

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outrnxnavb`, lines 2812-2814; function
  `outrnxhnavb`, line 3049.
- C does: C writes a record into the open file whatever its system. For a GLONASS or
  SBAS record in the wrong writer it returns 0. Only a caller of the library functions
  can give such a record.
- rtklib2 does: A record whose system does not fit `NavFileKind` gives
  `Error::NavFileKind`. Version 2 `Mixed` takes GPS only. Version 3 `Mixed` takes GPS,
  Galileo, QZSS, BeiDou and NavIC. An `SbasEphemeris` goes into `NavFileKind::Sbas`, and
  into `Mixed` from version 3.00.
- Effect: No record in a file of the wrong kind.

### KD-O2

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsh`, lines 2299-2300.
- C does: The observation writer writes any version number.
- rtklib2 does: A version outside 2.10 to 2.12 and 3.00 to 3.05 gives
  `Error::UnsupportedVersion`.
- Effect: No file with a version that no reader knows.

### KD-O3

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outobstype_ver2`, lines 2099-2104; function
  `obsindex`, lines 2407-2420; function `outrnxobsb`, lines 2553-2570.
- C does: C writes one type list for version 2 and any text as a type. A name with the
  second character A to D fits no signal before 2.12, so C writes its column blank. For
  a kind letter other than C, P, L, D, S C writes no field, so the fields after it move.
  The C programs build the type list from the signal codes, so only a caller of the
  library functions can give such a text.
- rtklib2 does: Type lists that do not fit the version give `Error::ObsTypes`. A text
  that is no observation type gives `Error::ObservationType` when it is parsed.
- Effect: No shifted column and no blank column in the output.

### KD-O4

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsb`, line 2550.
- C place: `src/convrnx.c`: function `scan_file`, lines 851-853.
- C does: C takes the phase shift of a type from `opt->shift`. `convbin` never sets it,
  so the shift is 0.
- rtklib2 does: The phase shift of every type is 0. The header has no field for it.
- Effect: The same as `convbin` of C. A caller of the writer cannot give a phase shift.

### KD-O5

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsb`, lines 2557-2565.
- C does: The signal strength digit (flag after a value) is written from the deviations
  `Pstd` and `Lstd`.
- rtklib2 does: Writes no digit. `SignalObs::pseudorange_std` and `phase_std` are not
  written.
- Effect: The digit is blank in every file.

### KD-O7

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rtklib.h`: constant `MAXCOMMENT`, line 282; field `comment` of type
  `rnxopt_t`, line 1171.
- C does: C keeps at most 100 comments (`MAXCOMMENT`) of 64 characters each
  (`comment[MAXCOMMENT][64]`), and writes each comment cut to 60 characters.
- rtklib2 does: Has no limit of comments and no limit of 64 characters for a comment.
- Effect: More comments than C can write.

### D9

- Kind: stricter input check.
- Defined in: `rtklib2_formats::rinex` (file `crates/rtklib2-formats/src/rinex/mod.rs`;
  the readers are in `rinex/obs.rs` and `rinex/nav.rs`).
- C place: `src/rinex.c`: function `readrnxh`, line 673 (the version is read with no
  check); function `decode_obsh`, line 460; function `decode_obsepoch`, lines 743 and
  771; function `readrnxnavb`, line 1421.
- C does: C reads the version with no check. The observation reader takes the RINEX 2
  layout up to 2.99 (`ver<=2.99`, line 743) and the RINEX 3 layout above it. The
  navigation reader takes the RINEX 3 layout from 3.0 (`ver>=3.0`, line 1421) and the
  RINEX 2 layout below it for a GPS or GLONASS file. So C reads a RINEX 4 file with the
  RINEX 3 layout; a version above 2.99 and below 3.00 (for example 2.995) with the
  RINEX 3 layout for observations and the RINEX 2 layout for GPS and GLONASS
  navigation; and a version below 2.00 (RINEX 1) with the RINEX 2 layout. Known from
  the sources; the C program was not run on such a file.
- rtklib2 does: Such a file gives `Error::UnsupportedVersion`. No claim is made on real
  files of RINEX 1.
- Effect: A valid RINEX 4 file is refused, because its layout is not the RINEX 3 layout.
  A file of a version below 2.00 is refused.

### KD-NW3

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_nav` (file
  `crates/rtklib2-formats/src/rinex/write_nav.rs`).
- C place: `src/rinex.c`: function `outnavf_n`, lines 2596-2601.
- C place: `src/rinex.c`: function `outrnxnavb`, lines 2794-2810.
- C does: `outnavf_n` prints a value with `%.0f` of a computed number, so a value that
  is not finite is printed by the C library, with a text that depends on the system
  (`nan` or `inf`).
- rtklib2 does: Prints its own text and never panics.
- Effect: The text of a non-finite value is not the C text. A non-finite value reaches
  this writer only from a caller of the library: the decoders give none (rows K5 (UBX
  RXM-RAWX) and KD-U6-6 on the page of fixed defects). Both programs then print a text
  that is not a number; only the text differs. A time with a second that prints as 60
  goes to the next minute (see the row KD-TX1 on the page of fixed defects).

### KD-O8

- Kind: design choice.
- Defined in: `rtklib2_formats::rinex::write_obs` (file
  `crates/rtklib2-formats/src/rinex/write_obs.rs`).
- C place: `src/rinex.c`: function `outrnxobsf`, line 2363; function `outrnx_glo_bias`,
  line 2219; function `outrnxobsb`, lines 2559, 2565, 2568.
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 444-446, 456-457.
- C place: `src/convrnx.c`: function `convobs`, lines 1038-1098.
- C does: A value that is NaN is printed by the C library as `nan` or `-nan`, depending
  on the system. A second that prints as 60 prints as 60.0000000. C has no NaN test on
  this path: `decode_rxmrawx` takes the pseudorange, carrier phase and Doppler as sent
  (it sets the pseudorange to 0 only by the tracking status, and the carrier phase only
  by the tracking status, the value -0.5 and its deviation), `convobs` passes them on
  and `outrnxobsb` writes them.
- rtklib2 does: Prints `NaN`, as the writer of the `.pos` file does. A second that
  prints as 60 goes to the next minute (see the row KD-TX1 on the page of fixed
  defects). An infinite observation value prints as NaN, as C prints it.
- Effect: The text of NaN is fixed on every system. A non-finite value reaches this
  writer only from a caller of the library: the decoders give none (rows K5 (UBX
  RXM-RAWX) and KD-U6-6 on the page of fixed defects). Both programs then print a text
  that is not a number; only the text differs.

## RTCM 3

### KD-RC3

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/station.rs`.
- C place: `src/rtcm3.c`: function `decode_type1007`, lines 543-564; function
  `decode_type1008`, lines 576-601.
- C does: The station texts (antenna descriptor, serial, receiver type and version) keep
  the bytes as they come.
- rtklib2 does: A bad UTF-8 sequence of 1 to 3 text bytes becomes one U+FFFD.
- Effect: Encoding again can change bytes (see KD-RW6). Chosen on purpose.

### KD-RC5

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/decoder.rs`.
- C place: `src/rtcm3.c`: function `adjweek`, line 204; function `adjday_glot`, line
  225; function `decode_type1019`, line 867; function `decode_type1020`, line 941;
  function `decode_type1041`, line 1209; function `decode_type1042`, line 1516; function
  `decode_type1044`, line 1282; function `decode_type1045`, line 1360; function
  `decode_type1046`, line 1441.
- C does: A message that needs the time (observations 1001 to 1004 and 1009 to 1012, MSM
  messages, ephemerides 1019, 1020, 1041, 1042, 1044, 1045, 1046) takes the clock of the
  computer when the decoder has no time.
- rtklib2 does: Gives `Error::Rtcm3` when `Rtcm3Decoder::time` is `None`.
  `Rtcm3Converter` supplies GPST at the first time use. Messages 1045 with
  `galileo_inav_only` and 1046 with `galileo_fnav_only` need no time.
- Effect: The result never depends on the clock of the computer.

### KD-RC6

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/decoder.rs`.
- C place: `src/rtcm3.c`: function `decode_rtcm3`, lines 2737-2740, 2876-2880; function
  `save_msm_obs`, lines 2178-2210.
- C place: `app/consapp/rtkrcv/rtkrcv.c`: function `prstatus`, lines 773-783.
- C does: The option `-RT_INP` sets the time from the input. C counts messages per
  message number (`rtkrcv` prints the counts, `prstatus`) and keeps a signal text per
  system for its monitor windows.
- rtklib2 does: The crate has no clock: the caller sets the time with
  `Rtcm3Decoder::set_time`, and the option text refuses `-RT_INP`. The counts and the
  signal texts are not kept.
- Effect: The message statistics of `rtkrcv` and `rtknavi` have no source here.

### KD-RE1

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/eph.rs`.
- C place: `src/rtkcmn.c`: function `adjgpsweek`, lines 2029-2035.
- C place: `src/rtcm3.c`: function `decode_type1019`, line 866; function
  `decode_type1044`, line 1281.
- C does: The 10-bit GPS week of messages 1019 and 1044 is completed from the clock of
  the computer.
- rtklib2 does: The week is completed from the time of the decoder, with the rule of C
  `adjgpsweek`.
- Effect: The result does not depend on the clock of the computer.

### KD-RE2

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/eph.rs`.
- C place: `src/rtcm3.c`: function `adjbdtweek`, lines 211-217; function
  `decode_type1042`, line 1514.
- C does: The 13-bit BeiDou week of message 1042 is completed from the clock of the
  computer.
- rtklib2 does: The week is completed from the time of the decoder, with the rule of C
  `adjbdtweek`.
- Effect: The result does not depend on the clock of the computer.

### KD-RE3

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/eph.rs`.
- C place: `src/rtcm3.c`: function `decode_type1044`, line 1281.
- C does: The 10-bit week of message 1044 is completed from the clock of the computer.
- rtklib2 does: The week is completed as for message 1019, from the time of the decoder.
- Effect: The result does not depend on the clock of the computer.

### KD-RE5

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/eph.rs`.
- C place: `src/rtcm.c`: function `init_rtcm`, lines 128-129.
- C place: `src/rtcm3.c`: function `decode_type1020`, lines 954-955.
- C does: C starts each GLONASS slot with `toe` 0 (1970-01-01 00:00:00) and health 0, so
  it drops a first record with health 0 whose `toe` is less than 1 s from that time.
- rtklib2 does: The table starts empty, so the first 1020 record of a slot is always
  new.
- Effect: Only a decoder time near 1970-01-01 gives such a `toe`.

### KD-RW1

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/encoder.rs`.
- C place: `src/rtcm3e.c`: function `encode_type1005`, line 535.
- C does: C writes the low 12 bits of the station id.
- rtklib2 does: `Rtcm3Encoder::set_station_id` gives `Error::Rtcm3` for an id above
  4095.
- Effect: No silent cut of an id.

### KD-RW5

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/encoder.rs`.
- C place: `src/rtcm3e.c`: function `encode_rtcm3`, lines 2828-2832.
- C place: `util/rnx2rtcm/rnx2rtcm.c`: function `conv_rtcm`, lines 281-287.
- C does: C counts the messages per message number (`nmsg3`). The program `rnx2rtcm`
  prints the counts.
- rtklib2 does: Keeps no count per message number.
- Effect: The count line of `rnx2rtcm` has no source here.

### KD-RW6

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/rtcm3/encoder.rs`.
- C place: `src/rtcm3e.c`: function `encode_type1007`, lines 594-596.
- C does: C writes the text bytes as they were decoded, also for messages 1008 and 1033.
- rtklib2 does: Writes the text as UTF-8. A U+FFFD from the decoder (KD-RC3) is written
  as the 3 bytes EF BF BD, and a text that grows above 31 bytes loses its end.
- Effect: Bytes differ from C for a text that was not UTF-8.

### KD-CV1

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

### KD-CV2

- Kind: design choice.
- Defined in: `rtklib2_formats::rtcm3` (file `crates/rtklib2-formats/src/rtcm3/mod.rs`).
- C place: `src/streamsvr.c`: function `write_obs`, line 301; function `write_nav`, line
  324; function `write_nav_cycle`, line 389; function `write_sta_cycle`, line 416.
- C does: C skips a failed write with no message.
- rtklib2 does: An encoding failure gives a typed error with the complete prefix that
  was generated and scalar counters. A bad received frame is counted and decoding goes
  on. An unavailable navigation record gives no frame.
- Effect: A failure is seen by the caller.

### KD-RS7

- Kind: design choice.
- Defined in: `rtklib2_core::corrections` (file
  `crates/rtklib2-core/src/corrections.rs`).
- C place: `src/rtklib.h`: type `ssr_t`, lines 844-860.
- C does: The decoder writes the corrections into a table of its own, one row for each
  satellite, and marks the changed rows. The provider and the solution number are dropped.
  A code bias has 32 bits, and the ionosphere correction keeps no time.
- rtklib2 does: Gives each message as a value and leaves the store to the caller. It keeps
  provider and solution number in the message, a code bias in 64 bits and the time of the
  ionosphere correction.
- Effect: The values are those of C. A caller applies each message to its store.

## UBX

### KD-UD1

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
  C in a live session and after a TRK frame. The time of C comes from the stream of the
  converter.

### KD-UD2

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::decoder` (file
  `crates/rtklib2-formats/src/ubx/decoder.rs`).
- C place: `src/rcv/ublox.c`: function `decode_snav`, line 1177.
- C does: C has no queue of early subframe messages and drops nothing.
- rtklib2 does: The queue holds at most `EARLY_SUBFRAME_LIMIT` messages. When it is full
  the oldest message is dropped and counted in `DecoderStats::dropped_subframes`.
- Effect: Only a very long wait for the first time drops messages.

### K1 (UBX RXM-RAWX)

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 503-516, 534-541.
- C does: C keeps only the final write of each observation slot of a satellite.
- rtklib2 does: The default raw decoder keeps the latest measurement of each distinct
  code. The converter mode keeps only the final records, in slot order.
- Effect: It differs only when a receiver sends two codes of one satellite that share
  one slot in an epoch. No source says that a receiver does this.

### K2 (UBX RXM-RAWX)

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 443, 532.
- C place: `src/rtklib.h`: constant `MAXOBS`, line 253.
- C does: C stops when the epoch holds `MAXOBS` (96) satellite records.
- rtklib2 does: Has no limit.
- Effect: An epoch with more than 96 records is read whole.

### K4 (UBX RXM-RAWX)

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmrawx`, lines 450, 472-473.
- C does: C stores the GLONASS channel `freqId - 7 + 8` with no range test.
- rtklib2 does: A channel that does not fit `i8` after `freqId - 7` is not stored. The
  valid `freqId` is 0 to 13.
- Effect: A `freqId` outside 0 to 13 gives no channel.

### KD-U6-3

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rxm_raw` (file
  `crates/rtklib2-formats/src/ubx/rxm_raw.rs`).
- C place: `src/rcv/ublox.c`: function `decode_rxmraw`, lines 360-362; function
  `decode_rxmrawx`, lines 503, 507.
- C does: C writes the lock time of RXM-RAW to `raw->lockt` and passes it to a following
  RXM-RAWX message of the same satellite.
- rtklib2 does: Does not keep the lock time of RXM-RAW.
- Effect: Equal for a log with only one of the two messages.

### KD-U6-4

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

### KD-U6-5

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

### KD-NT2

- Kind: wider counter.
- Defined in: `rtklib2_formats::ubx::nav_time` (file
  `crates/rtklib2-formats/src/ubx/nav_time.rs`).
- C place: `src/rcv/ublox.c`: function `decode_navsol`, line 552; function
  `decode_navtime`, line 570.
- C does: C keeps `iTOW` in an `int`, so a value of 2^31 ms or more (far above one week)
  gives a negative time.
- rtklib2 does: `iTOW` stays an unsigned value.
- Effect: No negative time. A UBX `iTOW` is a time of week, below 604800000 ms, so a
  receiver that follows the UBX interface does not send such a value.

### KS1

- Kind: design choice.
- Defined in: `rtklib2_formats::ubx::rawx` (file
  `crates/rtklib2-formats/src/ubx/rawx.rs`).
- C place: `src/rtklib.h`: macros `NFREQ` and `NEXOBS`, lines 159, 164.
- C place: `src/rcv/ublox.c`: function `sig_idx`, lines 289-299.
- C does: The signals that C keeps depend on the build. With the header defaults `NFREQ`
  3 and `NEXOBS` 0, C drops GPS and QZSS `2S`, Galileo `1B` and `7I` and QZSS `1Z`, and
  every code of frequency index 3 or more (Galileo E6, QZSS L6, BeiDou B3).
- rtklib2 does: Has the slots of the reference build, `NFREQ` 4 and `NEXOBS` 3, and
  keeps all these signals.
- Effect: Equal to the reference build. A C program built with other values keeps other
  signals.

### KD-SF1

- Kind: stricter input check.
- Defined in: `rtklib2_formats::ubx::sfrbx` (file
  `crates/rtklib2-formats/src/ubx/sfrbx.rs`; function `Sfrbx::from_payload`).
- C place: `src/rcv/ublox.c`: function `decode_rxmsfrbx`, lines 1189-1246; the length
  tests of `decode_nav`, line 897, `decode_inav`, lines 934 and 938, `decode_fnav`,
  line 1000, `decode_cnav`, line 1054, `decode_gnav`, line 1119 and `decode_snav`,
  line 1173.
- C does: C does not read `numWords`. Each decoder tests only that the frame is at
  least as long as it needs, and reads its words from the frame.
- rtklib2 does: `Sfrbx::from_payload` gives `Error::Ubx` when the payload has fewer
  than 8 bytes or its size is not `8 + numWords * 4`.
- Effect: A frame whose size matches `numWords` gives the same data. A frame with a
  valid checksum and another payload size is refused here, and C decodes it when the
  frame is long enough for its decoder. This page does not claim that real data holds
  such a frame.

## Converter

### KD-CI1

- Kind: design choice.
- Defined in: File `crates/rtklib2-formats/src/convert/input.rs`.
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

### KD-OT1

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::obstypes` (file
  `crates/rtklib2-formats/src/convert/obstypes.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `setmask`, lines 328, 329, 337,
  339.
- C does: A token of `-mask` or `-nomask` that C cannot read is skipped.
- rtklib2 does: Such a token gives `Error::SignalMask`. An empty piece between commas is
  skipped, as in C.
- Effect: A bad mask is refused.

### KD-OT2

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::obstypes` (file
  `crates/rtklib2-formats/src/convert/obstypes.rs`).
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, lines 606-612.
- C does: C takes `-f` 0 as no frequency and a value above 7 as 7.
- rtklib2 does: `-f` outside 1 to 7 gives `Error::ObsTypes`.
- Effect: A bad count is refused.

### KD-OT3

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::obstypes` (file
  `crates/rtklib2-formats/src/convert/obstypes.rs`).
- C place: `src/convrnx.c`: function `setopt_obstype`, lines 415-421, 422 and 438.
- C does: For version 400 or above C checks the codes against table `ver4code`. C takes
  every version up to 2.99 as version 2 and 3.00 to 3.99 as version 3.
- rtklib2 does: A version 400 or above (RINEX 4) gives `Error::UnsupportedVersion`. The
  type selection takes versions up to 2.99 as version 2 and 3.00 to 3.99 as version 3,
  as C. The writers take only versions 2.10 to 2.12 and 3.00 to 3.05.
- Effect: No RINEX 4 output.

### KD-CS4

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
  ignores the rest. The text is kept in a buffer of 256 bytes (the copy with no length
  check is the row KD-CB1 on the page of fixed defects).
- rtklib2 does: Reads the text word by word. Only `-MULTICODE` is accepted. The other
  words of the C UBX decoder (`-TADJ=`, `-INVCP`, `-MAX_STD_CP=`, `-STD_SLIP=`,
  `-RCVSTDS`, `-TRKM_ADJ=`, `-EPHALL`, `-GALFNAV`, `-GALINAV`) give
  `Error::ReceiverOption` with the reason `not supported`. Any other word gives `unknown
  option`. A text of any length is read.
- Effect: Every accepted text gives the result of C. A text that C cannot hold is the
  case of the row KD-CB1 on the page of fixed defects.

### KD-CS3

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::options` (file
  `crates/rtklib2-formats/src/convert/options.rs`).
- C place: `src/rinex.c`: function `rnxcomment`, lines 1717, 1739-1741.
- C does: A header line is cut at a byte count, which can split a character.
- rtklib2 does: A cut that would split a character moves back to the start of that
  character.
- Effect: The line is shorter than C writes it for non-ASCII text. For ASCII text the
  lines are those of C.

### KD-CS1

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::scan` (file
  `crates/rtklib2-formats/src/convert/scan.rs`).
- C place: `src/convrnx.c`: function `scan_file`, lines 771-773, 774.
- C place: `src/rcv/ublox.c`: function `input_ubxf`, lines 1475, 1480, 1488.
- C does: C skips an input that it cannot open. A read error ends the input as at its
  end, with the data read so far, and C goes on with the next input.
- rtklib2 does: Gives `Error::Io` when an input cannot be opened or read.
- Effect: No silent skip of an input.

### KD-CW2

- Kind: design choice.
- Defined in: `rtklib2_formats::convert::write` (file
  `crates/rtklib2-formats/src/convert/write.rs`).
- C place: `src/convrnx.c`: function `convobs`, line 1087; function `convnav`, lines
  1128-1168; function `convsbs`, line 1226.
- C place: `src/sbas.c`: function `sbsoutmsg`, lines 593-602.
- C place: `app/consapp/convbin/convbin.c`: function `main`, line 701.
- C does: C ignores the result of the observation and navigation writers (`convobs` and
  `convnav` call them and drop the result), so a failed write is not reported. The exit
  code of the program does not depend on it. The SBAS log is the same: `convsbs` calls
  `sbsoutmsg`, which ignores the results of `fprintf`.
- rtklib2 does: A write error of an output stops the second pass with an error, and the
  program ends with exit code 1.
- Effect: A full disk or a failed write is no longer hidden.

## Streams and stream server

### KD-T1

- Kind: design choice.
- Defined in: `rtklib2_formats::timetag` (file `crates/rtklib2-formats/src/timetag.rs`).
- C place: `src/stream.c`: function `writefile`, line 935; function `openfile_`, lines
  641-651.
- C does: Numbers of the time tag file have the byte order of the computer.
- rtklib2 does: Numbers are always little endian.
- Effect: A tag file of a big-endian computer is not read.

### KD-T2

- Kind: design choice.
- Defined in: `rtklib2_formats::timetag` (file `crates/rtklib2-formats/src/timetag.rs`).
- C place: `src/stream.c`: function `writefile`, line 935.
- C does: A position that does not fit 4 bytes is cut to 4 bytes.
- rtklib2 does: With `PositionSize::Four` such a position is an error.
- Effect: A position that does not fit 4 bytes is refused by the format function
  `rtklib2_formats::timetag::encode_record`. The stream writer of `rtklib2-stream` cuts
  the position to its low 32 bits before it calls the function, as C, so a written time
  tag file with 4-byte records holds only the low 32 bits.

### KD-T3

- Kind: design choice.
- Defined in: `rtklib2_formats::timetag` (file `crates/rtklib2-formats/src/timetag.rs`).
- C place: `src/stream.c`: function `openfile_`, lines 641-651, 646.
- C place: `app/consapp/convbin/convbin.c`: function `get_filetime`, lines 393-394.
- C does: On a failed read of the header C sets the tick to 0 and goes on. A time value
  of any size is taken.
- rtklib2 does: `decode_header` needs 76 bytes and the text `TIMETAG RTKLIB`, else it
  gives an error. A second that is not finite or not in 0.0 to 1.0 is an error.
- Effect: A damaged tag file is refused.

### KD-CK2

- Kind: design choice.
- Defined in: `rtklib2_stream::clock` (file `crates/rtklib2-stream/src/clock.rs`).
- C place: `src/rtkcmn.c`: macro `_POSIX_C_SOURCE`, line 146; include of `time.h`, line
  152; function `tickget`, lines 2044, 2051-2052, 2059-2060.
- C place: `src/rtklib.h`: macro `_DARWIN_C_SOURCE`, line 34.
- C place: `src/stream.c`: function `readfile`, line 848.
- C does: The start tick of a time tag file is the system clock in UTC ms on macOS, the
  time since boot on Linux, and `timeGetTime` on Windows. On macOS `_POSIX_C_SOURCE`
  hides `CLOCK_MONOTONIC_RAW` in `time.h`, and `rtklib.h` sets `_DARWIN_C_SOURCE` only
  after that include. On macOS a system clock before 1970 gives the negative
  milliseconds cut to 32 bits (read, not run).
- rtklib2 does: On Apple systems the same as C, but a system clock before 1970 gives the
  tick 0. Elsewhere it is the UTC milliseconds at the creation of the clock plus the
  monotonic time since then, cut to 32 bits. On Windows a sleep of the system counts as
  replay time.
- Effect: The start tick in the header of a written time tag file has another value.
  Ticks of records are differences, as in C.

### KD-CK3

- Kind: design choice.
- Defined in: `rtklib2_stream::clock` (file `crates/rtklib2-stream/src/clock.rs`).
- C place: `src/stream.c`: function `closefile_`, line 689; function `swapclose`, lines
  777-784.
- C does: C has one time offset for the whole program, and the close of each file stream
  resets it.
- rtklib2 does: Each `Clock` value has its own offset, clones share it, and no close
  resets it.
- Effect: A close of one stream does not move the time of another.

### KD-CM1

- Kind: design choice.
- Defined in: `rtklib2_stream::command` (file `crates/rtklib2-stream/src/command.rs`).
- C place: `src/stream.c`: function `gen_hex`, line 3215; function `strsendcmd`, lines
  3263-3283 (`BRATE` 3268-3271); function `set_brate`, lines 3220-3236; function
  `openserial`, lines 396-400.
- C place: `app/consapp/str2str/str2str.c`: function `readcmd`, lines 208-247.
- C place: `src/rtkcmn.c`: function `sleepms`, lines 2072-2075.
- C does: C ignores unknown escapes, generates UBX, STQ and NVS commands, and accepts
  numeric prefixes. `WAIT 0` sleeps 1 ms on Windows. A `BRATE` rate outside the serial
  list closes the port and the new open fails, so the stream stays failed. A zero byte
  cuts the text of the read that holds it.
- rtklib2 does: An unsupported escape, a bad number, an incomplete hex word, a `BRATE`
  rate outside the list or a zero byte fails before a selected section is sent. `WAIT 0`
  takes no time.
- Effect: A bad command text is refused.

### KD-CM2

- Kind: design choice.
- Defined in: `rtklib2_stream::command` (file `crates/rtklib2-stream/src/command.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `readcmd`, lines 216-230.
- C does: C starts `line_start` at zero and uses `fgets` before it splits senders, so a
  short CR-only file on POSIX can send an inner `@` as text.
- rtklib2 does: A column-zero `@` separates sections also on the first line. CR-only
  lines separate sections too. LF, CRLF and CR CR LF work.
- Effect: A command file with CR-only lines is read in the way a user expects.

### KD-CM3

- Kind: design choice.
- Defined in: `rtklib2_stream::command` (file `crates/rtklib2-stream/src/command.rs`).
- C place: `src/stream.c`: function `set_brate`, lines 3220-3237.
- C does: A change of the serial baud rate closes and opens the port.
- rtklib2 does: The baud rate changes in place and keeps frame, flow and timeouts, with
  no buffer discard.
- Effect: No data lost at a baud change.

### KD-S1

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `readserial`, line 532; function `stateserial`, line
  570.
- C does: A serial read error gives 0 bytes and the state stays 2.
- rtklib2 does: `read` gives `Err`, the state is `Error` and `message()` holds the error
  text.
- Effect: The error is seen by the caller.

### KD-S2

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `writeserial`, lines 555-561; function
  `stateserial`, line 570.
- C does: A serial write writes what the device takes, and a failure sets the state -1.
- rtklib2 does: Writes all bytes or gives `Err` (at once on a device error, else after
  the 3 s timeout of `SerialPort::write_all`). The state is `Error`.
- Effect: No silent partial write.

### KD-S3

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `statefile`, line 788; function `readfile`, lines
  837-838.
- C does: On Windows standard input reads nothing. At the end of input C keeps the state
  2 and reads 0 bytes.
- rtklib2 does: Reads standard input on every platform. At the end the state is `Closed`
  and `message()` is `end of input`.
- Effect: The same input works on every system.

### KD-S4

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `readfile`, lines 859-861, 879, 882.
- C does: At the end of a plain file C sets the message `end` in the read that gives the
  last bytes when they are fewer than asked.
- rtklib2 does: The message is `end of file`, set in the first read that gives 0 bytes.
  In both a byte added afterwards is not read.
- Effect: The message text and the read where it appears differ. A C library that does
  not keep the end-of-file indicator would read added bytes (not checked by a run of C).

### KD-S5

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `strstat`, line 3012.
- C place: `src/rtklib.h`: constant `MAXSTRMSG`, line 284.
- C does: C cuts the message at 1023 bytes (`MAXSTRMSG` 1024).
- rtklib2 does: Keeps the whole text.
- Effect: A long message is whole.

### KD-S7

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `openserial`, lines 458, 486; function `readserial`,
  line 532; function `writeserial`, line 561; function `stateserial`, line 570.
- C does: After a write failure C keeps the state -1 but uses the device again in each
  call. After a read failure its state stays 2. The message stays the device name.
- rtklib2 does: After a failure each following `read` and `write` gives `Err` of the
  same kind and text and does not use the device. The state stays `Error` and
  `message()` is the error text.
- Effect: A failed port is not used again.

### KD-S8

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `statefile`, line 788; function `readfile`, line
  835.
- C does: A failed read of standard input gives 0 bytes and the state stays 2.
- rtklib2 does: Gives `Err`, the state `Error` and the error text in `message()`. Each
  following `read` gives `Err` again.
- Effect: The error is seen by the caller.

### KD-S11

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `openfile_`, lines 641-651.
- C does: A header of a time tag file that cannot be read or is short is accepted. After
  a short header or a failed read C keeps the time of the clock and gives all bytes of
  the data file at once.
- rtklib2 does: A header that cannot be read, is shorter than 76 bytes, does not start
  with `TIMETAG RTKLIB`, or has a fraction of a second outside 0 to 1, gives
  `Error::Open` with the name of the time tag file.
- Effect: A damaged time tag file is refused.

### KD-S14

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `readfile`, lines 852, 857, 859-861, 879-883.
- C does: After the end of its time tag file a replay can take the size of the data file
  again as its limit and read bytes that are added afterwards.
- rtklib2 does: Reads no record that is added to the time tag file after the start. A
  read of the data file that ends before the position of its record gives the bytes up
  to that end and the message `end of file`.
- Effect: A replay ends when its time tag file ends. A C library that does not keep the
  end-of-file indicator would read added data (not checked by a run of C).

### KD-S15

- Kind: design choice.
- Defined in: `rtklib2_stream::stream` (file `crates/rtklib2-stream/src/stream.rs`).
- C place: `src/stream.c`: function `openfile_`, lines 669-673; callers `openfile`, line
  736, and `swapfile`, line 774.
- C does: When an output file has no time tag (no `::T`), C opens `<name>.tag` for
  reading and, if that works, removes it. A file that C cannot open for reading stays.
  An empty folder of that name opens for reading and is removed (read, not run).
- rtklib2 does: Removes an old `<name>.tag` file also when it cannot be read. A folder
  of that name stays. This holds at the open and at each swap of the output file.
- Effect: An old tag file that C cannot read is removed here and stays in C. An empty
  folder of that name is removed in C and stays here. Not measured.

### KD-TC1

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `setsock`, lines 1015-1043.
- C does: C sets `SO_RCVBUF` and `SO_SNDBUF` to the buffer size. A failed buffer size or
  `TCP_NODELAY` writes the message `sockopt error: bufsiz` or `sockopt error: nodelay`
  and keeps the socket.
- rtklib2 does: Does not set the buffer sizes: std has no setter. The system sizes stay.
  A failed `TCP_NODELAY` gives no message.
- Effect: Socket buffer sizes are the defaults of the system.

### KD-TC2

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `connect_nb`, lines 1067-1097; function `gentcp`,
  line 1201; function `consock`, line 1452.
- C does: C connects without waiting and shows `connecting...`.
- rtklib2 does: `TcpClientStream` connects with a wait of at most the timeout, in the
  worker thread. The name lookup has no time limit, as in C.
- Effect: A connect that does not finish is stopped after the timeout.

### KD-TC3

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `gentcp`, line 1198.
- C does: C sets the length of the listen queue to 5.
- rtklib2 does: std sets the length.
- Effect: The queue length is the one of the system.

### KD-TC5

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `accsock`, line 1306.
- C does: An error text holds a number (for example `accept error (<n>)`).
- rtklib2 does: The error text holds the text of the std error.
- Effect: Only the text differs.

### KD-TC6

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `gentcp`, lines 1170, 1201, 1211.
- C does: C takes the first IPv4 address of the host name.
- rtklib2 does: `TcpClientStream` tries each address of the host name in order, IPv4 and
  IPv6, until one connects.
- Effect: A host with IPv6 addresses works.

### KD-TC7

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `accsock`, lines 1305-1310; function `waittcpsvr`,
  line 1330; function `wait_ntripc`, lines 2016-2025; functions `readntripc` and
  `writentripc`, lines 2052-2103.
- C does: After a failed `accept` C closes the listener, sets the state 0 and the
  message `accept error (<n>)`, and reads and writes nothing more. The NTRIP caster
  takes its state from the TCP server it holds, so it has the state 0 from the next
  call, but it still reads and writes the clients that were connected before.
- rtklib2 does: From then on `read` and `write` give `Err`, the state is
  `StreamState::Error` and `message()` is `accept error (<error text>)`. The NTRIP
  caster stream has the same rule, also for the clients that were connected before.
- Effect: The failure is seen by the caller.

### KD-TC8

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `gentcp`, line 1206; function `discontcp`, line
  1224; function `waittcpcli`, lines 1498-1499; function `opentcpcli`, lines 1462-1482;
  function `consock`, lines 1431-1460.
- C does: The state of a client is 0 after a disconnect until the next call makes a
  socket, and stays 0 while the name lookup fails. It is also 0 right after the open and
  after a failed connect.
- rtklib2 does: The state is `StreamState::Waiting` from a disconnect or a failed name
  lookup until it is connected, and right after the open and after a failed connect.
- Effect: The state shows that the client waits to connect.

### KD-TC9

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `gentcp`, lines 1201, 1206-1208; function `consock`,
  lines 1438-1441; function `waittcpcli`, lines 1498-1499.
- C does: C looks the host name up each time it makes a socket and sets the disconnect
  time again at each failure. After failed lookups C connects one interval after the
  last failed one.
- rtklib2 does: `TcpClientStream` looks the host name up right before each connect try.
  After failed lookups it connects up to one interval earlier, at the first lookup that
  works (read from the code, not checked by a run).
- Effect: The bytes are the same. A lookup at each poll would ask the name server up to
  100 times a second.

### KD-TC10

- Kind: design choice.
- Defined in: `rtklib2_stream::tcp` (file `crates/rtklib2-stream/src/tcp.rs`).
- C place: `src/stream.c`: function `send_nb`, lines 1126-1147; function `writetcpsvr`,
  lines 1365-1390; function `writetcpcli`, lines 1540-1558; function `writentrip`,
  lines 1840-1847; function `writentripc`, lines 2078-2103.
- C does: A readiness check or a send that a signal interrupts gives -1 and C does not
  try again. C then closes that client of a TCP server or of an NTRIP caster, or
  disconnects a TCP client (also the NTRIP client and server, which write through the
  TCP client). A send that gives 0 bytes keeps the client of a TCP server and the TCP
  client; the NTRIP caster closes a client whose send takes fewer bytes than the block.
- rtklib2 does: A write that a signal interrupts is tried again, in `TcpServerStream`,
  `TcpClientStream` (also under the NTRIP client and server streams), the NTRIP caster
  stream and `NtripClient::write_all`. A client of `TcpServerStream` whose socket takes
  0 bytes of a block gets `WriteZero` and is closed; the other clients go on.
  `TcpClientStream` keeps the connection after 0 bytes, as C. The NTRIP server stream
  closes a write that is not complete (row KD-NS3).
- Effect: No change of data on a working connection. A signal during a write does not
  drop a client here. Not measured.

### KD-UDP1

- Kind: design choice.
- Defined in: `rtklib2_stream::udp` (file `crates/rtklib2-stream/src/udp.rs`).
- C place: `src/stream.c`: function `genudp`, lines 2154-2157.
- C does: C requests both buffer sizes from its stream buffer.
- rtklib2 does: On Apple systems an output raises its system send buffer to the stream
  buffer size when the current value is smaller, and never lowers it. Other systems keep
  the default sizes.
- Effect: Buffer sizes can differ from C.

### KD-UDP2

- Kind: design choice.
- Defined in: `rtklib2_stream::udp` (file `crates/rtklib2-stream/src/udp.rs`).
- C place: `src/stream.c`: function `genudp`, lines 2165-2167.
- C does: The recorded C build enables `SO_REUSEADDR`.
- rtklib2 does: Does not set it: std UDP bind has no portable setter. One listener owns
  its address.
- Effect: Two programs cannot listen on one address through this library.

### KD-UDP3

- Kind: design choice.
- Defined in: `rtklib2_stream::udp` (file `crates/rtklib2-stream/src/udp.rs`).
- C place: `src/stream.c`: function `genudp`, lines 2149-2189; function `writeudpcli`,
  lines 2279-2286.
- C does: C `sendto` can wait without limit.
- rtklib2 does: An output waits at most one stream-timeout budget per whole packet (10 s
  for `None` or 0). Expiry returns 0 with the message `write timeout` and no `Error`
  state. The stream server counts the whole packet once in `dropped` and goes on.
- Effect: A blocked send does not stop the stream. No timing bound under kernel pressure
  is claimed.

### KD-UDP4

- Kind: design choice.
- Defined in: `rtklib2_stream::udp` (file `crates/rtklib2-stream/src/udp.rs`).
- C place: `src/stream.c`: function `genudp`, lines 2144, 2154-2157, 2177-2182; function
  `readudpsvr`, lines 2231-2232; function `stateudpsvr`, lines 2235-2237; function
  `writeudpcli`, lines 2279-2286.
- C does: C maps an empty receive to -1, returns the native failure and keeps the state
  2, and goes on after a failed buffer or broadcast option.
- rtklib2 does: An empty packet read gives 0. A non-transient I/O error and an oversized
  write are typed and sticky with the `Error` state. A failure of a buffer or broadcast
  option stops the open.
- Effect: Errors are seen by the caller.

### KD-SV2

- Kind: design choice.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrstart`, lines 699, 700.
- C does: C opens no log for a file stream, and opens any log text as a file name with
  no check of the open.
- rtklib2 does: A log for a file stream or for standard input or output, a log path that
  is not a file, and a log that cannot open are start errors.
- Effect: A wrong log setting is refused.

### KD-SV3

- Kind: design choice.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrthread`, lines 503, 507-519, 542, 503-554.
- C place: `src/stream.c`: function `openfile_`, lines 608-610.
- C does: C reads and writes all streams in one thread, so a write that waits stops the
  input and every output.
- rtklib2 does: Each stream and each log has its own thread. An output or a log gets its
  blocks through a queue of 64 blocks. For a file or standard input the input thread
  waits while a queue is full, so no block is dropped. For another input a block is
  dropped for that stream only and its length is added to `dropped`. The relay back is
  written by the input thread, as in C.
- Effect: A slow output does not stop the other outputs and the reads of a live input.

### KD-SV4

- Kind: design choice.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrthread`, lines 507, 507-519, 527-539,
  545-550; function `strsvrstop`, lines 736-752.
- C place: `src/stream.c`: function `strread`, lines 2934-2937.
- C does: C writes each block to every output before it reads the next one, so no block
  waits at the stop. C writes no input block that it reads after the stop, but reads
  back from each output and writes those bytes at once. C counts an input block before
  it checks the stop, so a stop between the two loses a block that the byte count showed
  (read, not run). C sends the stop commands while its thread still runs, so the thread
  may send one more periodic GGA request after a stop command (read, not run). C waits
  for its thread with no limit (on Windows at most 10 s).
- rtklib2 does: At the stop the worker threads write the queued blocks for at most the
  write-out time (the timeout of the options, 10 s for `None` or 0). Blocks that still
  wait after that time are not written and are added to `dropped`. The stop is checked
  before the status shows the bytes of a block, so a block that the status showed before
  the stop goes to its queues. A block whose read ends after the stop is not written. No
  GGA request follows the stop commands. The stop can take longer when a stream call
  waits: a TCP server `write` up to 32 times the timeout, a TCP or NTRIP client connect,
  a serial port that takes no bytes for 3 s.
- Effect: A stop never waits for ever, and queued data is written when the outputs take
  it.

### KD-SV5

- Kind: wider counter.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/rtklib.h`: fields `inb` and `inr` of type `stream_t`, lines 1283-1284.
- C place: `src/stream.c`: function `strsum`, lines 3088-3096.
- C does: Byte counts and rates are `uint32_t` and are given as `int`, so they turn
  negative from 2 GiB.
- rtklib2 does: Byte counts and rates are `u64` and do not wrap.
- Effect: Counts stay right after 2 GiB.

### KD-SV6

- Kind: design choice.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrthread`, line 553; function `strsvrstart`,
  line 658.
- C place: `src/rtkcmn.c`: function `sleepms`, lines 2072, 2075.
- C does: C takes any cycle and waits the rest of it with `sleepms`: on Windows 1 ms
  when the rest is under 5 ms, on other systems not at all when the rest is 0 ms or
  less.
- rtklib2 does: A cycle under 1 ms is raised to 1 ms, so that no thread turns without a
  wait.
- Effect: No busy loop.

### KD-SV7

- Kind: design choice.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `src/streamsvr.c`: function `strsvrthread`, lines 507-517.
- C place: `src/stream.c`: function `readfile`, lines 866-872.
- C does: C writes each block to the outputs right after the read, in one thread.
- rtklib2 does: Each output writes in its own thread, a little afterwards. When the
  input has read the next block by then and moved the clock, a block close to a swap
  time (`::S`) can go to the next file, and its tag record gets a higher tick.
- Effect: A block next to a swap time can land in the next file.

### KD-NR1

- Kind: design choice.
- Defined in: `rtklib2_stream::server` (file `crates/rtklib2-stream/src/server.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `main`, lines 332-353.
- C place: `src/streamsvr.c`: function `strsvrstart`, lines 660-662.
- C place: `src/stream.c`: function `strsendnmea`, lines 3196-3197.
- C does: C accepts unchecked values for an active GGA request and ignores the result of
  the control write.
- rtklib2 does: An active GGA request needs a finite ECEF and geodetic position and a
  whole-millisecond cycle in the signed C range. The command line program needs an
  explicit position for a positive cycle. Native control errors stay visible and the
  program exits 1 after a clean shutdown.
- Effect: A bad request setting is refused.

### LD1

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/rtkcmn.c`: function `adjgpsweek`, lines 2029-2034.
- C does: The GPS week of a subframe comes from the computer clock (`adjgpsweek`).
- rtklib2 does: The GPS week comes from the receiver time.
- Effect: The week does not depend on the clock of the computer.

### LD2

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/sbas.c`: function `sbsdecodemsg`, line 912.
- C place: `src/rcv/ublox.c`: function `decode_snav`, line 1177.
- C does: An SBAS message of type 9 before the first time is decoded with time 0 and
  gives no record that `selseph` takes.
- rtklib2 does: The message waits for the first time and then gives a record (see
  KD-UD1).
- Effect: With SBAS in the systems an epoch can use that satellite before the next
  message of type 9 of its PRN, and C cannot.

### LD3

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/rtksvr.c`: function `update_eph`, lines 188-199; function
  `rtksvrthread`, lines 713-728.
- C does: The store keeps a current and a previous record per satellite. The server
  makes no time check of an epoch.
- rtklib2 does: Keeps up to 64 candidates and one expired record sorted first per
  satellite. An earlier epoch (a receiver reset) is solved when its requested states
  need no lost record; otherwise the session stops.
- Effect: A selection can use older records that C dropped. Missing history or full
  storage stops the session.

### LD4

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/pntpos.c`: function `gettgd`, lines 82-86, 89-92.
- C place: `src/rtksvr.c`: function `update_eph`, lines 205-220.
- C does: The group delay is the one of the current record. For GLONASS it is `dtaun` of
  the current record of the slot.
- rtklib2 does: The group delay is the one of the first record in stable sorted order. A
  late earlier record can replace it. GLONASS is the same as C.
- Effect: A late record can change the group delay of a satellite.

### LD5

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/rtksvr.c`: function `rtksvrthread`, line 715.
- C does: The session keeps at most `MAXOBS*2` observations.
- rtklib2 does: Has no limit.
- Effect: More observations than C can be used.

### LD6

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/rtksvr.c`: function `rtksvrthread`, lines 730-738, 744-748.
- C does: C writes a solution only when the status is not `SOLQ_NONE`, and a null
  solution at most once a second when there is none.
- rtklib2 does: There is an event for every epoch, also without a solution.
- Effect: A caller sees epochs without a solution.

### LD7

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/rtksvr.c`: function `rtksvrthread`, lines 733-734.
- C does: C sets the clock of the computer (`timeset`).
- rtklib2 does: The session does not set the clock of the computer.
- Effect: No change of the system time.

### LD9

- Kind: design choice.
- Defined in: `rtklib2_stream::session` (file `crates/rtklib2-stream/src/session.rs`).
- C place: `src/rtksvr.c`: function `rtksvrthread`, lines 697, 713-727.
- C does: C decodes all bytes of one read first and then solves the epochs of that read,
  so it also uses navigation data that came after an epoch in the same read.
- rtklib2 does: An epoch uses only the navigation data of the frames before it.
- Effect: Results can differ from C for an epoch in a read that holds navigation data
  after the epoch.

### LD10

- Kind: design choice.
- Defined in: `rtklib2_stream::rtk_session` (file `crates/rtklib2-stream/src/rtk_session.rs`).
- C place: `src/rtksvr.c`: function `rtksvrthread`, lines 689-720; function `decoderaw`,
  lines 443-456; function `update_obs`, lines 160-178.
- C does: Decodes all bytes of one read of every stream first. Then each rover epoch of
  the read uses the first base epoch of the read. That epoch stays until a later read has
  a base epoch. A base epoch without records replaces it too.
- rtklib2 does: A rover epoch uses the last complete base epoch with records that was
  pushed before it, and the base position and navigation data that were pushed before it.
- Effect: With at most one base epoch in each read the pairs are the same, when the base
  data come first. In other cases the age and the solution can differ. The result here
  does not depend on the size of the pieces. When two base epochs come between two rover
  epochs, the slip flags of the first are not used (C uses one base epoch of each read,
  too).

### LD11

- Kind: design choice.
- Defined in: `rtklib2_stream::rtk_session` (file `crates/rtklib2-stream/src/rtk_session.rs`).
- C place: `src/rtksvr.c`: function `rtksvrstart`, lines 1034-1039.
- C does: Starts the RTCM decoder with the time of the computer, for a file stream with the
  time of the file.
- rtklib2 does: Takes the time from the rover epochs, or from `RtkSession::set_base_time`.
  Base messages that need a time and come before it give no data and are counted. A base
  time more than half a day away is replaced with a new decoder, and the filter starts
  again with the first base epoch of the new decoder.
- Effect: The first base epochs can be missing. With RTCM 3 base data, the ambiguities are
  estimated again after such a jump of the base time, or after more than half a day
  without base data. Base data as decoded events do not start the filter again. The
  result never depends on the clock of the computer.

### LD12

- Kind: design choice.
- Defined in: `rtklib2_stream::rtk_session` (file `crates/rtklib2-stream/src/rtk_session.rs`).
- C place: `src/rtksvr.c`: function `update_antpos`, lines 271-275 and 278-310; function
  `rtksvrthread`, lines 701-712.
- C does: Can take the mean of single point positions as the base position. With antenna
  type `*` it takes the antenna type, delta and height of the base from the stream. It can
  also take the fixed position of the rover from the rover stream.
- rtklib2 does: Takes the base position from messages 1005 and 1006 or from the options.
  Antenna values and the fixed position of the rover come only from the options.
- Effect: A base without a position message needs a fixed position. The height of message
  1006 is shown and not applied.

### KD-P1

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `app/consapp/str2str/str2str.c`: help text array `help`, lines 74-77.
- C does: C does not check the direction of a stream path.
- rtklib2 does: Gives `Error::DirectionNotAllowed` for `ntrips`, `ntripc` and `udpcli`
  as input and for `udpsvr` as output.
- Effect: A wrong direction is refused.

### KD-P2

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `decodefmt`, line 171.
- C does: C keeps an unknown `#name` in the path.
- rtklib2 does: Does the same when the name after the last `#` is empty or has a byte
  that is not an ASCII letter or digit. A name of ASCII letters and digits that is not a
  format name gives `Error::UnknownFormat`.
- Effect: A `#` inside a password is kept.

### KD-P3

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `decodepath`, lines 191-199.
- C does: C compares only the first 4 to 6 characters of the text with a scheme, so
  `serialx://` is serial.
- rtklib2 does: Compares the whole scheme before `://`.
- Effect: A wrong scheme is refused.

### KD-P4

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `openserial`, lines 352-355, 363-365, 370-373.
- C does: C takes the baud rate from the list of its platform (macOS lists only up to
  230400).
- rtklib2 does: Takes the 13 values of the Linux list (300 to 921600) on every platform.
  A rate that the system refuses fails at open.
- Effect: One list on every system.

### KD-P5

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `openserial`, lines 388, 424-425, 432, 480-483.
- C does: C on Unix sets 7 data bits for 7 and 8 for every other value, takes every
  parity letter except `O` and `E` as none, and every stop bit value except 2 as 1. On
  Windows C passes data bits, parity and stop bits to `BuildCommDCB`. Only the flow
  control text `rts` turns flow control on. Another text, also `rts:extra`, does not
  turn it on; on Unix C then keeps the flow control that the device had.
- rtklib2 does: Takes 5 to 8 data bits, `N`, `O` and `E` (either case) and 1 or 2 stop
  bits. Other values are errors, also a flow control text other than `rts`.
- Effect: A wrong serial setting is refused.

### KD-P6

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `decodetcppath`, lines 989, 991, 996, 998, 1003,
  1005.
- C does: C cuts the user, password and mountpoint to 255 bytes, the string to 255
  bytes, and the port and the address to 255 bytes.
- rtklib2 does: Keeps the whole text.
- Effect: A long text is whole.

### KD-P7

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `openfile`, lines 705-711.
- C does: C ignores a left-out or bad number of a `::` file option and an unknown `::`
  option.
- rtklib2 does: Gives `Error::InvalidPathPart`. `::P=` takes only 4 or 8.
- Effect: A wrong option is refused.

### KD-P8

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `gentcp`, lines 1180-1190; function `opentcpsvr`,
  line 1239; function `opentcpcli`, line 1472; function `openntripc`, lines 1893, 1896,
  1905; function `genudp`, line 2164; function `openudpsvr`, lines 2201, 2203, 2208;
  function `openudpcli`, line 2263.
- C does: C ignores a user, a password, a mountpoint and a string in `tcpsvr`, `tcpcli`,
  `udpsvr` and `udpcli`, a host in `ntripc`, and a UDP input host (it binds every IPv4
  interface). `tcpsvr` binds to a host that the text gives.
- rtklib2 does: Plain socket fields give `Error::InvalidPathPart`. Caster URLs and a UDP
  input accept an optional numeric IPv4 host (omitted means every IPv4 interface). A
  host name or IPv6 gives `InvalidPathPart`. A host in a `tcpsvr` text gives
  `InvalidPathPart`. A port is required and an empty port gives `Error::InvalidPort`.
- Effect: A wrong path is refused.

### KD-P9

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `openserial`, line 388.
- C does: A serial text with a left-out field between two colons (`port::8`): C stops
  reading at the empty field and keeps the defaults of the rest.
- rtklib2 does: Takes the default for that field only and reads the next ones.
- Effect: The fields after it are used.

### KD-P10

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `openfile_`, lines 607-611; function `openfile`,
  line 719.
- C does: A file text with an empty path and options (`::T`, `file://::x2`) uses
  standard input or output and opens no tag file.
- rtklib2 does: Gives `Error::InvalidPathPart`. An empty file text with no option
  (`file://`) is `StreamPath::Stdio`, as in C.
- Effect: A wrong path is refused.

### KD-P11

- Kind: design choice.
- Defined in: `rtklib2_stream::path` (file `crates/rtklib2-stream/src/path.rs`).
- C place: `src/stream.c`: function `openserial`, line 388; function `opentcpsvr`, line
  1239; function `opentcpcli`, line 1472; function `openudpsvr`, line 2203; function
  `openudpcli`, line 2263.
- C does: C reads a number with `sscanf %d`: it takes leading blanks and a sign, stops
  at the first byte that is not a digit (`80x` is 80), and gives a port of 0 or above
  65535 to the socket call.
- rtklib2 does: Takes only ASCII digits for a port, a baud rate, data bits and stop
  bits. A port is 1 to 65535 (`Error::InvalidPort`). A serial value outside its list
  gives `Error::InvalidSerialSetting`.
- Effect: A bad number is refused.

### KD-CK1

- Kind: design choice.
- Defined in: `rtklib2_stream::clock` (file `crates/rtklib2-stream/src/clock.rs`).
- C place: `src/rtkcmn.c`: function `epoch2time`, line 1626; function `timeget`, lines
  1793, 1804.
- C does: C gives the time 0 for a year after 2099 and reads the clock in microseconds
  (on Windows in milliseconds).
- rtklib2 does: `Clock` gives each time that `Time` can take, with the resolution of the
  system clock.
- Effect: No time 0 for a late year.

## NTRIP

### KD-N2

- Kind: design choice.
- Defined in: `rtklib2_formats::ntrip` (file `crates/rtklib2-formats/src/ntrip.rs`).
- C place: `src/stream.c`: function `rsp_ntripc`, lines 1962, 1968-1973.
- C does: C drops a client at once with no answer when its request lacks one of four
  parts (`GET`, the line end after it, `User-Agent:`, the line end after it), also when
  the rest of the request is still on its way.
- rtklib2 does: `caster_decision` gives `CasterDecision::NeedMore`. A request that never
  gets the parts waits until 32767 bytes (then `Reject` with no answer) or until the
  caller closes.
- Effect: A request in several reads is accepted. With all four parts in one read both
  decide the same.

### KD-N3

- Kind: design choice.
- Defined in: `rtklib2_formats::ntrip` (file `crates/rtklib2-formats/src/ntrip.rs`).
- C place: `src/stream.c`: constant `MAXSTATMSG`, line 105; function `rspntrip_s`, lines
  1657-1660; function `rspntrip_c`, lines 1714-1717.
- C does: C refuses at once with the bytes it has: the server text is the first at most
  32 bytes up to CR. The client text is from `HTTP/` up to CR, or up to byte 128 of the
  buffer when no CR came.
- rtklib2 does: `client_answer` and `server_answer` refuse with a text only when the
  line end is there (CR, or a 0 byte). `server_answer` also refuses when 32 bytes came
  (`MAXSTATMSG`).
- Effect: With the whole status line in one read both give the same text.

### KD-N4

- Kind: design choice.
- Defined in: `rtklib2_formats::ntrip` (file `crates/rtklib2-formats/src/ntrip.rs`).
- C place: `src/stream.c`: constants `NTRIP_RSP_UNAUTH`, `NTRIP_RSP_ERR_PWD` and
  `NTRIP_RSP_ERR_MNTP`, lines 119-121; function `rspntrip_s`, lines 1659-1660, 1668;
  function `rspntrip_c`, lines 1704, 1716-1717, 1725.
- C does: The refusal is a status text in `msg`. For a source table answer to a
  mountpoint request the text is `no mountp. reconnect...`, and for an answer that is
  too long it is `response overflow`.
- rtklib2 does: A typed `Refusal` stands for the text. `Display` gives the peer text for
  `Unauthorized`, `BadPassword`, `BadMountpoint`, `Http` and `Error`. `NoMountpoint`
  gives `source table answer to a mountpoint request`, and `TooLong` gives `answer of
  32767 bytes with no status`.
- Effect: Only the text of two refusals differs.

### KD-N6

- Kind: design choice.
- Defined in: `rtklib2_formats::ntrip` (file `crates/rtklib2-formats/src/ntrip.rs`).
- C place: `src/stream.c`: function `rspntrip_s`, lines 1659-1660; function
  `rspntrip_c`, lines 1716-1717.
- C does: C copies the bytes of the peer text into `msg` as they are.
- rtklib2 does: `Display` of `Refusal::Http` and `Refusal::Error` shows each control
  character as `\u{..}`. The value in the variant stays as received.
- Effect: A peer text cannot move the cursor or change the colors of a terminal.

### KD-NC1

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `rspntrip_c`, lines 1686-1731; function `waitntrip`,
  lines 1736-1765.
- C does: C sends the request and keeps trying in its stream loop; `msg` holds the text.
  An answer `ERROR - Bad Password` is no client answer in C, so C waits for more bytes
  and then connects again.
- rtklib2 does: `NtripClient::connect` and `source_table` wait for the answer and give a
  typed error: a refusal, a close before the answer, or no answer in `timeout`.
- Effect: The caller sees why a connect failed.

### KD-NC2

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: constant `NTRIP_AGENT`, line 108; function `reqntrip_s`, line
  1599; function `reqntrip_c`, line 1618.
- C does: The agent text is `RTKLIB/EX_2.5.1`.
- rtklib2 does: The agent text is `rtklib2/<crate version>` in GET `User-Agent` and
  SOURCE `Source-Agent`, after `NTRIP `.
- Effect: A caster sees another agent name.

### KD-NC3

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `app/qtapp/srctblbrows_qt/browsmain.cpp`: function `getsrctbl`, lines 46-83.
- C place: `app/qtapp/appcmn_qt/tcpoptdlg.cpp`: function `btnNtripClicked`, lines
  196-226.
- C does: C has no function for a source table. The table readers of the Qt programs
  read it as stream data with an empty mountpoint, stop at the text `ENDSOURCETABLE`
  anywhere, at 512000 bytes (`MAXSRCTBL`) or after 10 s, and use the part they have.
- rtklib2 does: `source_table` asks with an empty mountpoint, stops at the line
  `ENDSOURCETABLE`, and gives an error for a close before that line, for no end in
  `timeout`, and when `MAX_SOURCE_TABLE` bytes came with no such line.
- Effect: No silent short table.

### KD-NC4

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: variable `proxyaddr`, line 277; function `opentcpcli`, lines
  1471, 1472-1476; function `openntrip`, lines 1789-1800; function `strsetproxy`, line
  3167.
- C does: C has one proxy for all streams (`proxyaddr`, set by `strsetproxy`).
- rtklib2 does: The proxy is a field of each `NtripSettings` and of each `StreamOptions`
  value. The text is read as a `tcpcli` text: `addr:port` with a port. A user, a
  password or a mountpoint in it gives an error. A port is ASCII digits, 1 to 65535. The
  GET URL is `http://<caster>:<port>`. A SOURCE request includes no proxy URL.
- Effect: Streams can use different proxies.

### KD-NC5

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `gentcp`, lines 1159, 1170, 1201, 1211.
- C does: C makes an IPv4 socket and takes the first address of `gethostbyname`.
- rtklib2 does: The client tries each address of the host name in order, IPv4 and IPv6,
  until one connects. `timeout` is for all of them together. The name lookup has no time
  limit, as in C.
- Effect: A caster with IPv6 addresses works.

### KD-NC6

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: variable `toinact`, line 272; function `waittcpcli`, lines
  1504-1511.
- C does: C closes a connection that read and sent no byte for `toinact` ms (default
  10000) and connects again.
- rtklib2 does: Has no inactivity timeout: `NtripClient::read` gives `Ok(0)` as long as
  the connection is open. The caller decides.
- Effect: A silent caster is not dropped by the single-connection client.

### KD-NC8

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `waitntrip`, line 1745; function `openntrip`, line
  1767; function `statentrip`, lines 1849-1852; function `openntripc`, line 1885;
  function `statentripc`, lines 2105-2108.
- C does: After a connection loss the NTRIP state is 2 until the next `readntrip` or
  `writentrip` call, where `waitntrip` sets it to 0. Right after the open the state is
  0 until the first call, for the NTRIP client, server and caster.
- rtklib2 does: The state is `StreamState::Waiting` as soon as the TCP connection is
  lost, and right after the open.
- Effect: Only the state differs, until that call.

### KD-NS1

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `rspntrip_s`, lines 1657-1665; function
  `statentrip`, line 1851.
- C does: After a SOURCE refusal C resets the NTRIP and TCP state to 0.
- rtklib2 does: A SOURCE refusal gives a recoverable `Error` until the next retry. Bad
  Password and Bad Mountpoint stay recognizable. Other peer ERROR text is suppressed,
  and the password is hidden in the status text.
- Effect: The caller sees the refusal.

### KD-NS2

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `waitntrip`, line 1745.
- C does: `waitntrip` resets the state without clearing `nb`, so an incomplete answer
  can stay after a disconnect.
- rtklib2 does: An incomplete source answer is cleared on disconnect. Old answer bytes
  cannot authorize a fresh connection. The case was not measured against a real caster.
- Effect: A new connection starts clean.

### KD-NS4

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `writentrip`, line 1844.
- C place: `src/streamsvr.c`: function `strsvrthread`, lines 529-531.
- C does: A write does not probe the read side. An output reads only when its state is 2
  or more.
- rtklib2 does: A source read and write probe a visible end of the stream without
  consuming return data. Waiting or `Error` source outputs also progress once per idle
  server cycle. Application bytes before OK are dropped with no replay.
- Effect: A closed caster is seen. Unread native data can hide an end of stream.

### KD-CAS1

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `rsp_ntripc`, lines 1968-1973.
- C does: C closes a client with a request that lacks parts at once.
- rtklib2 does: An incomplete GET request waits up to 5 s from accept, without a reset
  for dripped bytes. The parser rules are those of KD-N2.
- Effect: A slow client has a short time to finish its request.

### KD-CAS2

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `send_srctbl`, lines 1948-1949; function
  `rsp_ntripc`, lines 2003, 2010-2012; function `writentripc`, lines 2089-2097.
- C does: C sends replies once. A short ICY answer can authorize. A data write can
  block.
- rtklib2 does: Complete replies and data use one bounded write budget per client, also
  for the first backpressure. A failure closes only that client.
- Effect: One slow client does not block the others.

### KD-CAS4

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `wait_ntripc`, line 2023.
- C place: `src/streamsvr.c`: function `strsvrthread`, line 530.
- C does: C copies an earlier TCP state and gates return reads on it.
- rtklib2 does: The status counts authorized clients at once. Idle outputs progress
  requests and closure. Bytes before the join are not replayed.
- Effect: The client count is right at once.

### KD-CAS3

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `writentripc`, lines 2089, 2102; function
  `strwrite`, lines 2984-2986.
- C does: The write count that C returns is the count of the last client.
- rtklib2 does: The write count is the largest accepted prefix across clients, counted
  once per input block.
- Effect: Healthy payload bytes stay unchanged.

### KD-NC7

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: variable `buffsize`, line 275; function `setsock`, lines
  1032-1033; function `send_nb`, lines 1126-1147; function `strsetopt`, line 3120.
- C does: `send_nb` does not wait: it sends what the socket takes now, maybe nothing or
  a part, and the rest is lost. C sets the socket buffers to 32768 bytes.
- rtklib2 does: `NtripClient::write_all` waits until the system has taken all bytes, at
  most the `timeout` of `connect` for the whole call, else `Err` of kind `TimedOut`.
  Each socket write gets at most 32768 bytes. The system buffer sizes stay.
- Effect: No silent loss of the end of a write. `Ok` does not say that the caster has
  read the bytes.

### KD-NS3

- Kind: design choice.
- Defined in: `rtklib2_stream::ntrip` (file `crates/rtklib2-stream/src/ntrip.rs`).
- C place: `src/stream.c`: function `send_nb`, lines 1126-1147; function `reqntrip_s`,
  lines 1598-1608; function `waitntrip`, lines 1745-1749; function `writentrip`, lines
  1840-1846.
- C does: A non-waiting send can send only a part. For a source request C sees the short
  count (line 1603) and sends the whole request again on the same connection at the next
  call, so the caster gets the part and then the whole request. For data the rest of the
  block is dropped and only the sent bytes are counted.
- rtklib2 does: Each source request or ready data write uses one bounded budget, at most
  32768 bytes per native write. An incomplete transaction closes. Data returns its
  accepted prefix and drops the rest, with no replay and no delivery acknowledgement. A
  wait is limited to 10 s for `None` or 0.
- Effect: The loss is counted. Inactivity follows the shared TCP rule.

## Programs

### KD-CB2

- Kind: design choice.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `app/consapp/convbin/convbin.c`: help text array `help`, line 64; function
  `cmdopts`, line 596; function `main`, line 692.
- C does: `--version` prints `convbin RTKLIB EX 2.5.1`. The header line `PGM / RUN BY /
  DATE` holds `CONVBIN EX 2.5.1`. The synopsis line of the help names `convbin`.
- rtklib2 does: `--version` prints `rtklib2 <version>`, and the program text of the
  header line is `rtklib2 <version>`. The help names only the options and formats of
  this program, and its synopsis line names `rtklib2 convbin`.
- Effect: The program name and version differ in these places.

### KD-CB3

- Kind: design choice.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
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

### KD-CL1

- Kind: design choice.
- Defined in: program `rtklib2 str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `app/consapp/str2str/str2str.c`: function `printhelp`, line 140; function
  `decodepath`, lines 200-202; function `main`, lines 313, 319, 320, 373, 382-395.
- C place: `src/rtklib.h`: constant `STRFMT_RTCM2`, line 485.
- C place: `src/streamsvr.c`: function `strsvrthread`, line 533; function `strsvrstart`,
  line 699.
- C does: C takes argument bytes as given. For an unknown option, an option with no
  value and a fifth `-out` it prints the help and exits 0. It ignores an argument
  without a starting `-`, exits 1 for a stream path with an unknown scheme, converts to
  RTCM 3 or exits 1 for an unsupported output format, reads numbers with `atoi` (lines
  349-354), and ignores a bad `-b` or log for a file stream.
- rtklib2 does: An option error stops with exit code 2 and a message: an argument that
  is not UTF-8 text, an unknown option, a missing value, a bad number, a bad stream
  path, an unsupported C option or output format, a bad conversion setting, a fifth
  `-out`, `-b` that names no output, a bad `-log`, or a command file that names an
  absent output.
- Effect: A wrong command line is refused. A number that does not fit a C `int` has no
  defined result in C (`atoi`, C11 7.22.1); it is a bad number here. `#rtcm2` is relayed
  without conversion in C because its format number is 0.

### KD-CL2

- Kind: design choice.
- Defined in: program `rtklib2 str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
- C place: `app/consapp/str2str/str2str.c`: help text array `help`, lines 48-133;
  function `main`, line 370.
- C does: `--version` prints `str2str RTKLIB EX 2.5.1`. The help line of the file path
  says `::xseppd`.
- rtklib2 does: `--version` prints `rtklib2 <version>`. The help names only the options
  of this program, also `-d`, which the C help does not name. The file path line says
  `::xspeed`.
- Effect: The text of the help and the version differ.

### KD-CL3

- Kind: design choice.
- Defined in: program `rtklib2 str2str` (file `crates/rtklib2-cli/src/str2str.rs`).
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

### KD-CB4

- Kind: design choice.
- Defined in: program `rtklib2 convbin` (file `crates/rtklib2-cli/src/convbin/mod.rs`).
- C place: `src/rtklib.h`: constant `MAXEXFILE`, line 275.
- C place: `src/rtkcmn.c`: function `expath`, lines 3342-3398 (Windows branch 3346-3365,
  folders skipped at line 3362; Unix branch 3366-3391; sort 3392-3398).
- C place: `app/consapp/convbin/convbin.c`: function `cmdopts`, line 644.
- C does: C keeps at most 1024 matches of a file pattern (`MAXEXFILE`) and drops the
  rest with no message. The first file for the format is taken in system order. On
  Linux and macOS it also keeps entries that are not regular files and reads no data
  from them. On Windows it keeps leading dots, takes the folder only up to a
  backslash, skips folders after the first match, and gives the pattern itself when
  nothing matches.
- rtklib2 does: Keeps every match, sorted by bytes, on every system.
  Without `-r` the format comes from the first file in byte order. The rules of C on
  Windows are not copied. Entries that are not regular files are skipped. A matched
  name that is not UTF-8 text is an error.
- Effect: No input file is dropped silently.

### KD-RX2

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: function `main`, line 211.
- C does: After most errors of the options or the files the program ends with exit code 0.
- rtklib2 does: A wrong command line ends with exit code 2 before any file is opened,
  another error with exit code 1.
- Effect: A script sees 0 only after a run that is done, or after help or version.

### KD-RX3

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: functions `printhelp`, line 92, and `main`,
  lines 188-192.
- C does: `--version` prints `rnx2rtkp RTKLIB EX 2.5.1`. An unknown option or an option
  with no value prints the help and exits 0.
- rtklib2 does: `--help`, `-?` and `-h` as the only argument print the help of the options
  of this program. `--version` prints `rtklib2 <version>`. An unknown option and an
  option with no value are errors. The trace option `-x` is not supported.
- Effect: A wrong option is named and nothing runs.

### KD-RX4

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: function `showmsg`, line 81.
- C does: Prints a status line for each epoch.
- rtklib2 does: Prints no status lines. Each note of the option file reader goes to
  standard error as `<file>: <note>`, and one line at the end says how many epochs have a
  solution. A run with time marks adds the line `time marks: <n>`. With several runs each
  last line starts with the name of its output. A file of a name over a span that is not
  there is named as `file not found, left out: <name>`, but not when a run without `-o`
  fails.
- Effect: The text on the screen differs. The files are not affected.

### KD-RX5

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `app/consapp/rnx2rtkp/rnx2rtkp.c`: function `main`, line 208.
- C does: The program sets no signal handler. A signal ends it at once, and its file can
  end inside a line.
- rtklib2 does: After the inputs are read, `SIGINT` and `SIGTERM` stop the run cleanly:
  the solutions of the epochs before the stop are written and the exit code is 1. A
  combined run that is stopped has no solution line, and its count of epochs is twice that
  of the rover, one for each pass. In a call of several runs, a signal while a later run
  reads its inputs ends the call after the reading, and the files of that run are not made
  or changed. `SIGHUP` keeps its action.
- Effect: A stopped run leaves whole lines. Read from the C source.

### KD-RX7

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `src/postpos.c`: function `setpcv`, lines 943-984; function `openses`, lines
  909-913.
- C does: An antenna type with no entry in the antenna file gives no message (only a trace
  line). An antenna file that cannot be opened ends the program, also when no type is
  named.
- rtklib2 does: Names the type on standard error for the rover or the base and goes on
  with the antenna delta only. Reads the file only for a relative run that names a type,
  and names each entry that it leaves out.
- Effect: A wrong antenna name is seen. The solutions are those of C.

### KD-RX8

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `src/postpos.c`: function `execses`, lines 1138-1143; `src/rtkpos.c`: function
  `rtkopenstat`, lines 182-201.
- C does: With a status level above 0 and no output file name, the program writes a file
  `.stat` in the working folder.
- rtklib2 does: The run is an error before the inputs are read, with exit code 1.
- Effect: No file that is not asked for. Measured with the C program on a made-up command
  line, not seen in a log of real use.

### KD-RX9

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `src/rtkcmn.c`: function `reppath`, lines 3510-3551; `src/postpos.c`: functions
  `execses_r`, lines 1229-1278, `execses_b`, lines 1280-1337, and `postpos`, lines
  1482-1488.
- C does: A key word with no value stays in the name of the output, which is written under
  that name. An input with `%r` or `%b` and no list runs nothing, with exit code 0. A list
  whose key word is in no input is ignored, and a list replaces its key word in the output
  name only when an input has it. After a run with no data the next one is run, and the
  exit code is that of the last run, 0 for a run with no data. Without an output name the
  texts of all runs go to standard output.
- rtklib2 does: A key word with no value is an error, and so is a list of several names
  that no input takes. One name of a list replaces its key word in the output name in
  every case. An error of one output is named on its own line; the other outputs are done,
  the exit code is 1 and a file of an earlier call at that name stays. Without `-o` the
  names must give one run.
- Effect: No file with a key word in its name, and no call that does nothing without a
  word. A script sees 0 only when every output was made. Read from the C source.

### KD-RX10

- Kind: design choice.
- Defined in: program `rtklib2 rnx2rtkp` (file `crates/rtklib2-cli/src/rnx2rtkp/mod.rs`).
- C place: `src/postpos.c`: function `readotl`, lines 987-995; function `execses`, lines
  1076-1085; `src/rtkcmn.c`: function `geterp`, lines 2913-2956.
- C does: A BLQ file that is not there, or has no record of the marker, gives no message,
  and the ocean loading is 0. A missing ERP file gives the message `no erp data` only
  when a file is named. The Earth orientation values of a run far from the dates of the
  file go on with the last rates, with no message.
- rtklib2 does: A relative run with a tide of `pos1-tidecorr` names on standard error: no
  ERP data, an ERP file that cannot be read, a run more than 1 day outside the dates of
  the ERP data, no ocean loading of the marker of rover or base, and a BLQ file that
  cannot be read. The run goes on.
- Effect: A wrong file, marker name or date is seen. The solutions are those of C.

### KD-ST6

- Kind: design choice.
- Defined in: `rtklib2_stream::post_files` (file
  `crates/rtklib2-stream/src/post_files.rs`).
- C place: `src/rtkpos.c`: function `rtkopenstat`, lines 182-201; function `swapsolstat`,
  lines 325-346; `src/postpos.c`: function `execses`, lines 1138-1143.
- C does: Time key words that are left in the name of the status file (a run without
  `-ts`) are replaced with the time of the computer clock, and then a new file is started
  at midnight. When the new name is the same, the earlier lines are lost. A status file
  that cannot be opened gives only a trace line, and the run goes on without it.
- rtklib2 does: One file for each `.pos` file, with its name plus `.stat`. The command
  refuses a time key word in `-o` without `-ts`. A status file that cannot be opened is
  an error with exit code 1, and no output of that run is made or changed.
- Effect: No difference for a run with `-ts` or a name with no key word, and a file that
  can be opened. Read from the C source.

## Kept as in C

These behaviors of the C code are kept on purpose.

### Precise point positioning rules

- Kind: kept as in C.
- Defined in: `rtklib2_core::ppp` (file `crates/rtklib2-core/src/ppp.rs`).
- C place: `src/ppp.c`: functions `corr_meas`, `detslp_gf`, `udbias_ppp`, `udtrop_ppp` and
  `ppp_res`.
- C does: With 2 or more frequency slots a jump of all codes by whole milliseconds starts
  all phase biases again, because the wide-lane test sees it first. A loss of lock flag of
  one slot starts the bias at once, and the geometry-free test does so again at the next
  epoch after a real slip. When the code row of a satellite is above its limit before the
  update, its phase row stays in that round. The variance of the ionosphere-free
  combination is 9 times that of one measurement (RTK of rtklib2 takes the exact factor).
  The estimated zenith delay starts at 0 above 10 km or below -100 m. The noise of a phase
  bias is in m. With precise products the standard deviation of each satellite clock
  enters every phase and code row. With the option that leaves out eclipsed satellites a
  satellite without a known antenna type counts as Block IIA (`src/ppp.c`, lines 207-240).
- rtklib2 does: The same, so that results can be compared with those of RTKLIB-EX.
- Effect: As above.

### Sun and moon position

- Kind: kept as RTKLIB-EX.
- Defined in: `rtklib2_core::earth::sun_moon_positions` (file
  `crates/rtklib2-core/src/earth/sun_moon.rs`).
- C place: `src/rtkcmn.c`: functions `sunpos_eci` and `moonpos_eci`, lines 3966-4071;
  function `sunmoonpos`, lines 4082-4104.
- C does: The low-precision series give coordinates of date. `eci2ecef` then applies the
  precession from J2000 to them again.
- rtklib2 does: The same, so that results can be compared with those of RTKLIB-EX.
- Effect: Against the DE405 values of the unit test `t_ppp.c` for 2010-12-31 the sun is
  0.15 degrees and the moon 0.14 degrees off. The mean error of the sun grows: 0.21 degrees
  in 2015, 0.30 in 2021, 0.38 in 2027. A solid earth tide computed from these positions
  changes by at most 3.6 mm (mean 0.9 mm, 1,440 hours of 2026, against the build of
  RTKLIB-EX with the SOFA routines).

### Earth rotation files

- Kind: kept as in C.
- Defined in: `rtklib2_formats::erp` (file `crates/rtklib2-formats/src/erp.rs`),
  `rtklib2_core::earth::EarthOrientationTable` (file
  `crates/rtklib2-core/src/earth/orientation.rs`) and `rtklib2_core::earth::gmst` (file
  `crates/rtklib2-core/src/earth.rs`).
- C place: `src/rtkcmn.c`: function `readerp`, lines 2823-2831; function `geterp`, lines
  2925-2940; function `utc2gmst`, lines 1978-1992.
- C does: A version line counts only as `version 2` or `VERSION 2`. Before the first record
  and after the last one the values are extrapolated with no limit of the distance. The
  sidereal time is negative before 2000.
- rtklib2 does: The same.
- Effect: A file with another spelling of the version line gives no record. Values far from
  the records can be far from the true ones.

### Precise orbits and clocks

- Kind: kept as in C.
- Defined in: `rtklib2_core::precise` (file `crates/rtklib2-core/src/precise.rs`).
- C place: `src/preceph.c`: function `combpeph`, lines 270-297; function `pephclk1`,
  lines 652-699; function `pephpos`, lines 567-649; function `peph2pos`, lines 815-854;
  `src/rinex.c`: function `combpclk`, lines 1836-1868.
- C does: Of two records of one satellite and time the later one wins with all its
  values, so a record with no clock removes the clock of the earlier one. The clock files
  have no test of gaps. Near the ends of the orbit records the polynomial is less exact.
  On an epoch of the clock files, and outside them, a satellite whose record there has no
  clock gets a clock of 0 in `peph2pos`, also when the orbit file has one, while
  `pephclk` gives the one of the orbit file.
  An SP3 file has accuracy codes in its `++` header lines; C does not read them. Times
  of an SP3 file in the system `GLO` count as GPS time.
  With precise products the engines do not look at the health flags of the broadcast
  ephemeris, and they still apply its group delay.
- rtklib2 does: The same. A state with such a clock of 0 has no clock.
- Effect: Add the files of the days before and after a run. Leave out an unhealthy
  satellite with the satellite options.

### Antenna corrections

- Kind: kept as in C.
- Defined in: `rtklib2_core::rtk` (file `crates/rtklib2-core/src/rtk.rs`) and
  `rtklib2_formats::antex` (file `crates/rtklib2-formats/src/antex.rs`).
- C place: `src/postpos.c`: function `setpcv`, lines 943-984; `src/rtkpos.c`: function
  `zdres`, lines 1067-1069; `src/pntpos.c`: function `rescode`, lines 277-369.
- C does: An antenna that is not in the file keeps its antenna delta. The single point
  position has no antenna term, so it is that of the antenna phase center. With the type
  `*` the delta of the option file is dropped for that of the header, also when it is zero.
- rtklib2 does: Does the same.
- Effect: With a delta, the relative solution is that of the station mark when the base
  position is that of the mark of the base. The single point positions, among them the lines
  of `out-outsingle` and the base position of `ant2-postype=single`, are those of the antenna
  phase center.

### Doubtful lines of an option file

- Kind: kept as in C.
- Defined in: `rtklib2_formats::options` (file
  `crates/rtklib2-formats/src/options.rs`).
- C place: `src/options.c`: function `searchopt`, line 271; function `str2opt`, lines
  284-285; function `str2enum`, line 232; function `buff2sysopts`, lines 408-464.
- C does: A part of a key is enough: the first key of the table that holds it is taken.
  An empty word is the first word of the list, and the beginning of a word is that word.
  Text with no digit for a number is 0. Text after a number is ignored (`17,5` is 17).
  An empty field of a signal strength mask falls out, and the later levels move one step
  down in elevation. In `pos1-exclsats` only a blank separates, so a comma ends the
  reading of a word.
- rtklib2 does: Does the same, and gives a note with the line number (not for `off` as
  `pos1-tidecorr`).
- Effect: Old files read as in C, and the caller can see each guess.

### KD-PP4

- Kind: kept as in C.
- Defined in: `rtklib2_core::post` (file `crates/rtklib2-core/src/post.rs`).
- C place: `src/postpos.c`: function `procpos`, lines 481-489 and 519-521; function
  `combres`, lines 584-586, 606-633, 642-651 and 667-669.
- C does: The one line of a static run with `out-solstatic` `single` has the time of the
  first epoch that reached the filter, also when that epoch has no solution. In a run that
  goes back, a later solution with an earlier time takes that place.
- rtklib2 does: Does the same but in one case: in a combined run with dynamics, when neither
  pass solves the first epoch and the forward pass has no single point position or no
  velocity there, RTKLIB-EX takes the time of a later epoch and rtklib2 that of the first.
  Read in the source, seen in no data.
- Effect: The time of the line can be that of an epoch without a solution: with a base
  that starts late, a forward run writes the time of the first rover epoch and the age 0.

### K14

- Kind: kept as in C.
- Defined in: `rtklib2_core::spp` (file `crates/rtklib2-core/src/spp.rs`).
- C place: `src/ephemeris.c`: function `ephpos`, lines 554, 588, 589.
- C does: The satellite velocity and the clock drift are the difference of two states 1
  ms apart. A difference in the last bits of a position is divided by 1 ms.
- rtklib2 does: Does the same.
- Effect: The receiver velocity can differ from C by more than the last bits. The
  reference test compares it within one print step of the `.pos` file.

### Old values in the solution status file

- Kind: kept as in C.
- Defined in: `rtklib2_formats::status` (file
  `crates/rtklib2-formats/src/status.rs`).
- C place: `src/rtkpos.c`: function `rtkoutstat`, lines 217-323; function `rtkpos`,
  lines 2412-2415; function `relpos`, lines 2000-2007 and 2031-2034; `src/pntpos.c`:
  function `pntpos`, lines 670-676 and 699-711.
- C does: The position, ionosphere, troposphere and receiver bias lines, and with dynamics the
  velocity line, print the states of the filter also when the status of the epoch is single
  point. The fields of the fixed states keep the last fix in the float epochs after it.
  The ambiguity number of a satellite stays until the next integer search. In an epoch
  with the status single point, the satellite lines can keep the slip, lock, outage and
  count fields, the bias and the residuals of the frequencies after the first of an
  earlier epoch. Without a base epoch the valid mark, and the signal strength of the
  frequencies after the first, are old too. No mark stands between two passes over the
  data.
- rtklib2 does: Does the same.
- Effect: The status file has the values that C writes. A reader must not take them all
  as values of the epoch.

### Corrections of orbit and clock

- Kind: kept as in C.
- Defined in: `rtklib2_core::ephemeris::Navigation::satellite_state_from` (file
  `crates/rtklib2-core/src/ephemeris/corrected.rs`).
- C place: `src/ephemeris.c`: function `satpos_ssr`, lines 623-718; function `seleph`,
  lines 432-471; function `var_urassr`, lines 132-138.
- C does: For a negative issue number of the ephemeris, C takes the nearest record
  (`seleph`, line 453; `selgeph`, line 483); a decoded message holds no such number. The
  post processing of C takes the stored phase biases of the corrections off the carrier
  phase, unless the option `-ENA_FCB` is set (`src/postpos.c`, lines 463-466).
  A correction is used up to 90 s after its epoch, whatever its update interval;
  a high-rate clock for less than 10 s, also after a new clock message. With an update
  interval of 1 s or more the rates count from the middle of the interval, also for the
  shortest interval of 1 s. The velocity and the clock drift have no correction rates.
  The age of the accuracy value, the datum flag and the check value of SBAS are not looked
  at. The health of the broadcast record counts. The record of a correction is the first
  one with its issue number, not the nearest one (for BeiDou see
  [KD-RS6](fixed-c-defects.md#kd-rs6)).
- rtklib2 does: Does the same. The antenna offsets of the centre of mass form are used
  when the caller gives antennas; RTKLIB-EX reads no antenna file for a single point run.
  Two things differ: a negative issue number finds no record, SBAS apart (SBAS takes the
  nearest record, whatever the number), and no phase bias is applied.
- Effect: Old corrections stay in use for 90 s. The values were compared with RTKLIB-EX
  for made-up corrections only.

### Messages of state space corrections

- Kind: kept as in C.
- Defined in: `rtklib2_formats::rtcm3::SsrMessage` (file
  `crates/rtklib2-formats/src/rtcm3/ssr.rs`).
- C place: `src/rtcm3.c`: functions `decode_ssr1` to `decode_ssr7`, lines 1637-2056.
- C does: Of a cut message the records that fit are taken, and an unknown satellite or
  signal is left out. The epoch of a BeiDou message counts as GPS time. A BeiDou orbit
  record of an RTCM number has two issue fields of 10 and 8 bits, and the second one is
  the issue of the ephemeris.
- rtklib2 does: Does the same.
- Effect: A provider that counts the BeiDou epoch in BeiDou time, or that puts the issue
  elsewhere, is read wrong by both. No recording of these messages was compared.
