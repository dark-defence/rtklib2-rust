# Limits and differences from RTKLIB-EX

This guide is for version 0.1.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [str2str](str2str.md), [GUI](gui.md).

## Reference and what "match" means

The reference is RTKLIB-EX 2.5.1 at commit `62d4677ed8425a4e2748c6d390b500d1afb493fc`.
The cases in this page are deliberate differences. They are always on. No option or switch
restores the behavior of C.

When a test says that the output matches RTKLIB-EX, it means that the two programs agree
on the stored data. It does not mean that the position is accurate. It is also not a
promise of byte identity with RTKLIB-EX. The README section
[Checks against the C program](../README.md#checks-against-the-c-program) describes the
comparison and its limits. Two RTK runs have their own checks, because of the changes
named below. Debug builds and other targets have no whole-line assertion: the math
library and the optimizer can change last bits, and an ill-conditioned filter can
amplify them. The platform runs in the README that predate the RTK changes do not prove
that the current version agrees on those targets.

## What version 0.1.0 does not have

- No fixed ambiguity solution, no backward or combined processing, no moving base.
- No PPP and no positioning with precise products. No antenna models.
- No RTK SNR mask and no RTK option for excluded satellites.
- The position writer has no velocity columns.
- No SBAS correction service and no SBAS log reader. SBAS type 9 broadcast records give
  SBAS satellite positions only.
- No RINEX 4, no RTCM 2 conversion, no general receiver format support, and no decoding of
  UBX TRK-MEAS and TRK-D5.
- NavIC has no stored positioning comparison.
- RINEX observation files that use BeiDou or NavIC time are refused. This is separate from
  BeiDou or NavIC satellite records inside a file with a supported time system.
- The RINEX reader does not store the GLONASS channel table of an observation header. The
  observation writer has no phase-shift input and leaves the signal strength digits
  blank. The navigation writer omits the time-system correction and the leap-second
  header lines.
- GUI: see [the GUI guide](gui.md) and the README for the hardware that was tried.

## RTK differences

The labels KD-RK1 to KD-RK16 are defined in the module documentation of `rtklib2::rtk`.
Each row says when the difference applies and what the result is.

| Label | When it applies | Result |
| --- | --- | --- |
| KD-RK1 | Base interpolation | Consecutive base epochs are kept, also epochs off the rover time grid. C can keep an older base epoch. A missing base epoch or an early end before the relative step can change results too. |
| KD-RK2 | Base interpolation with the ionosphere-free combination | A slip on either contributing base slot, in the current or the saved record, clears the interpolated phase. C checks the first slot only. |
| KD-RK3 | Base interpolation with a phase slip | Code stays interpolated while the phase is cleared. C clears both. |
| KD-RK4 | Base interpolation, satellite with no record on the previous side | Its residual is suppressed. C keeps the residual at the base time while other satellites move to the rover time. |
| KD-RK5 | Ionosphere-free combination | The code-change, loss-of-lock, geometry-free and Doppler slip checks, and the clearing of slip flags, cover both contributing slots. C can miss the second slot when only one frequency is requested. |
| KD-RK6 | Ionosphere-free combination | Phase and time are saved for each tested slot. Second-slot Doppler checks can run. A repeated use of a base epoch does not read its loss-of-lock flag again as a new slip. |
| KD-RK7 | Reference choice with the ionosphere-free combination | Either contributing slot can mark a satellite as slipped. C checks the first slot only. |
| KD-RK8 | Reference choice in each group | The highest valid satellite without a slip is chosen. The highest valid slipped satellite is used only if all valid satellites have slips. C can keep the first slipped candidate. Residuals, rejection tests and deviation digits can change. |
| KD-RK9 | Ionosphere-free phase variance | Either contributing slot can set the half-cycle flag. The variance is added once for each flagged receiver. C checks the first rover slot only. |
| KD-RK10 | Phase variance with a base half-cycle flag | The base flag adds variance too, once for each flagged receiver. C counts the rover only. |
| KD-RK11 | Ionosphere-free variance | The sum of the squared coefficients of the actual frequency pair of each satellite is used. C uses the factor 9 for every pair. |
| KD-RK12 | Baseline constraint with fewer than four double differences | The constraint row does not count toward the minimum of four rows. C can accept three double differences plus the constraint. |
| KD-RK13 | Baseline constraint at zero baseline length | The constraint row is skipped. C divides by zero. |
| KD-RK14 | One frequency with an estimated ionosphere | The ionosphere state of a satellite restarts after more than 120 missed epochs on slot 0. C also requires an outage on the unused slot 1. |
| KD-RK15 | Estimated ionosphere at zero baseline length | No state starts until the baseline is positive, then the initial variance is used. C can start a state with zero variance and miss the initialization that follows. |
| KD-RK16 | Bias options in every mode | `bias_std` and `bias_noise` are in cycles. For ionosphere-free states in metres, they are converted with the cycle length of the satellite combination. The noise uses the last known combination length if the current record has none. A satellite with no earlier combination has no bias and keeps the C noise number. C treats the options as metres in this mode. |

The interpolation age still follows the smaller time difference, as in C. The process
noise of an estimated ionosphere still uses the rover elevation, as in C. Not every
changed branch has a stored comparison on real data.

## Differences in files and messages

- **Unknown GLONASS delay in RINEX 3.05.** KD-GL1, defined in the documentation of
  `rtklib2::rinex::read_nav`, reads the exact marker `.999999999999E+09` seconds as
  unknown. For an unknown delay it writes `.999999999999D+09`, as RINEX 3.05 Table A10
  says (see the [RINEX 3.05 specification](https://files.igs.org/pub/data/format/rinex305.pdf#page=75)).
  The exponent letters `E`, `e`, `D` and `d` are accepted. A known zero stays different
  from unknown. The handling of blank fields is unchanged. Older supported versions have
  no such field. The first stored record still supplies the delay for positioning. **Older
  readers, including the RTKLIB-EX 2.5.1 reference, can read this marker as a real delay
  and spoil single-frequency positioning. Check the reader before you process such
  files.** The change covers this field only.
- **GLONASS RTCM 1020.** KD-RE6, in the documentation of `rtklib2::rtcm3`, reads `M` after
  the 11-bit day number `NT`. RINEX 3.05 navigation flags and re-encoded messages can
  change. KD-RW8, defined in the documentation of `rtklib2::rtcm3::Rtcm3Encoder`, writes the
  third string `ln` from its own health bit 3. C copies bit 2, which `Cn_a` uses, and loses
  the independent `ln` value.
- **Time and path boundaries.** KD-TX1, in the documentation of `rtklib2::time`, carries a
  printed second 60 to the next minute. KD-PS1, in `rtklib2::pos`, carries a rounded time of
  week 604800.0 in the position header into the next week. KD-KW3, in
  `rtklib2::keywords`, uses the carried whole second for every path keyword. KD-KW4, also
  in `rtklib2::keywords`, uses a consistent whole-second day and span start. This avoids
  day 7 or a wrong day of year at the edge of a week or a year.
- **GGA boundaries.** KD-R37-6, in the documentation of `rtklib2::nmea`, carries minutes that
  round to 60 into the next degree. The caller supplies the UTC calendar fields and the
  geoid separation. Without a separation, the GGA altitude is the ellipsoidal height and
  the separation is zero. GGA keeps its own rules for second rounding and the final digit.
- **BeiDou navigation.** KB1 and KB3 are defined in the documentation of
  `rtklib2::navmsg::beidou`. KB1 chooses the week of `toe` that is nearest to the
  transmission. At a rollover, `toe`, `toc` and the week can differ by two weeks from C,
  while the transmission time stays. KB3 emits no BeiDou UTC values and does not copy D2
  page 102 into the subframe storage of the next satellite. Following ephemeris and
  ionosphere events can therefore differ. The D2 eccentricity is unsigned here. C uses a
  signed high part.
- **Missing MSM phase.** KD-RW11, in `rtklib2::rtcm3::Rtcm3Encoder`, keeps a missing source
  phase or an unavailable wavelength from turning into an encoded phase through a retained
  offset in MSM2 to MSM7. Another measured contribution that maps to the same cell can
  still supply a phase. Slip, lock, offset and half-cycle processing go on, also in the
  next measured epoch. An out-of-range fine rate uses the missing marker. KD-RW9, in the
  same documentation, also keeps the valid active cell 64, which C skips. There is no
  claim of byte identity for the conversion.
- **Invalid measurements.** Non-finite UBX observations become missing. RTK refuses
  non-finite inputs or a non-finite final state, and it restores the state from before the
  refused call. RTCM station coordinates and ephemeris values that cause undefined integer
  casts in C return errors. MSM observations that are non-finite or out of the range of the
  C integer become missing. Invalid legacy casts return an error without a change of frame
  or history.
- **GLONASS channels.** Without an ephemeris, the channel of an observation header cannot
  supply the G1 and G2 frequency here. With an elevation mask at or below zero, C can still
  create a phase-bias state with that channel. Without the ionosphere-free combination,
  the float position and the events can differ. With the combination, the common offset
  cancels except for the last bits, but the biases and the events can still differ.
- **Text and input.** RTCM station text uses UTF-8. A byte sequence that is not valid
  becomes U+FFFD, so encoding message 1007, 1008 or 1033 again can change bytes, enlarge
  the text or cut its end. RINEX errors can stop reading where C skips a line or reads
  zero. RINEX special records, duplicate handling, limits and number formatting have
  documented differences. The observation reader keeps nearby epoch records separate,
  unlike C post-processing.
- **UBX and conversion time.** UBX decoding waits for the first usable time before it
  decodes queued early subframes. The queue is bounded and drops its oldest entries when
  full. The converter seeds the time at each file open. Its stream time can differ from C
  around event-free frames, which changes the seeding of the next files, time screens, SBAS
  times and path names. Time updates derived from TRK messages do not exist. Required
  UBX frame fragments survive ordinary file boundaries, and recovery after a rejected
  frame can keep valid frames inside the rejected bytes. A damaged payload is not
  repaired.
- **Conversion output.** Headers are written once with final values, so no stale rewritten
  bytes remain. `-sortsats` keeps the last TIM-TM2 mark. `-halfc` leaves an absent phase
  blank instead of making a half-cycle value. Write errors stop the conversion. Generic
  SBAS records from RTCM 1019 are skipped by the navigation writer and by the storage of
  the approximate position, which avoids an undefined C path. The UBX type 9 route stays
  supported.
- **Conversion files.** All wildcard matches are kept in byte order on every system. The
  identity checks of the outputs refuse collisions before data is written or a file is
  truncated. They may reserve absent files and create missing parent folders. A crash can
  leave these reservations. Existing Windows hard links, cross-filesystem views and races
  with other programs remain limits. Empty outputs are removed by the name that was
  written, and the input is kept.

## Differences in stream behavior

- Serial, files, standard I/O, TCP server, TCP client and the NTRIP GET client support input
  and output. The UDP server is input only. The UDP client, NTRIP SOURCE and the GET caster
  are output only. See [str2str](str2str.md) for ports and the security notes.
- For RTCM input, the receiver options are `-STA`, `-EPHALL`, `-GALINAV`, `-GALFNAV`,
  `-INVPRR` (MSM7 rate sign) and the code selection per band. `-RT_INP` is refused. A
  standalone decoder needs a reference time from the caller for messages that depend on
  time. `convbin -ro` accepts only `-MULTICODE` for UBX. `str2str -opt` always turns on all
  ephemerides, so UBX also allows a redundant `-EPHALL`. Put `-msg` before the outputs that
  it affects. A raw relay has no conversion suffix.
- Outputs and logs use bounded queues, and the stop writes them out for a limited time.
  See [str2str](str2str.md).
- Time tag files: large file positions avoid the signed 32-bit `long` limit of C, but the
  default four-byte records still keep only the low 32 bits of a position above 4 GiB. The
  tick source and the timing of threaded replay and swap can differ from C.
- Live single point positioning uses navigation data from frames before each epoch. The C
  real-time server can also use navigation data that arrives afterwards in the same read. The
  bounded history can keep older records than the current and previous pair of C. The group
  delay comes from the first record in stable sorted order, which a late earlier record
  can replace. C uses the current record of the server. These choices can change live
  results.
