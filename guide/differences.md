# Limits and differences from RTKLIB-EX

This guide is for version 0.1.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [str2str](str2str.md),
[GUI](gui.md), [fixed C defects](fixed-c-defects.md).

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
