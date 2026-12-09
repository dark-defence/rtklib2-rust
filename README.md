# rtklib2-rust

An open-source Rust library for standard and precise GNSS positioning. It is a
rewrite of RTKLIB in Rust. The aim is a library that GNSS engineers can use in their
own projects with little effort.

## Status

<!-- port-map:begin -->
Table counts public C API of RTKLIB-EX v2.5.1 (commit 62d4677): 297 of 334 functions of
`src/rtklib.h`. Left out 37: Rust or its standard library replaces them, or they are
dead code or stubs in C. All 1729 C functions: `testdata/port-map/port-map.tsv`.

🟩 ported, 🟨 partly, ⬜ not yet. Bar: 10 squares per row.

| Area | Status | ported | partly | not yet | total |
|:---|:---|---:|---:|---:|---:|
| **All** | 🟩🟩🟨⬜⬜⬜⬜⬜⬜⬜ | 56 | 44 | 197 | 297 |
| Atmosphere models | 🟩🟩🟩🟩🟩🟩🟩🟩⬜⬜ | 4 | 0 | 1 | 5 |
| Broadcast orbits, almanac, TLE | 🟩🟩🟩🟩🟨🟨🟨⬜⬜⬜ | 4 | 4 | 4 | 12 |
| Common utilities | 🟩🟩🟩🟨⬜⬜⬜⬜⬜⬜ | 12 | 6 | 24 | 42 |
| Earth models, geoid, datums | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 12 | 12 |
| Navigation message frames | 🟨🟨🟨🟨🟨🟨⬜⬜⬜⬜ | 0 | 7 | 4 | 11 |
| Option files | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 9 | 9 |
| PPP | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 3 | 3 |
| Post-processing (rnx2rtkp) | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 5 | 5 |
| Precise products and antennas | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 15 | 15 |
| RINEX reading | 🟨🟨🟨🟨⬜⬜⬜⬜⬜⬜ | 0 | 2 | 3 | 5 |
| RINEX writing, convbin | 🟩🟨⬜⬜⬜⬜⬜⬜⬜⬜ | 1 | 1 | 10 | 12 |
| RTCM 2 | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 3 | 3 |
| RTCM 3 decoding | 🟩🟩🟩🟩🟨🟨🟨⬜⬜⬜ | 1 | 1 | 1 | 3 |
| RTCM 3 encoding | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 1 | 1 |
| RTK fix, ambiguity resolution | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 4 | 4 |
| RTK float and RTK modes | 🟨🟨🟨🟨🟨🟨🟨🟨🟨🟨 | 0 | 2 | 0 | 2 |
| Real-time server, rtkrcv | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 16 | 16 |
| Receiver: NovAtel, Unicore | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 4 | 4 |
| Receiver: Septentrio | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 3 | 3 |
| Receiver: other makers | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 17 | 17 |
| Receiver: u-blox | 🟩🟩🟩🟩🟨🟨🟨⬜⬜⬜ | 1 | 1 | 1 | 3 |
| SBAS | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 12 | 12 |
| Satellites, signals, obs data | 🟩🟩🟩🟩🟩🟩🟨🟨⬜⬜ | 9 | 4 | 3 | 16 |
| Single point positioning | 🟨🟨🟨🟨🟨🟨🟨🟨🟨🟨 | 0 | 3 | 0 | 3 |
| Solution output | 🟨🟨🟨⬜⬜⬜⬜⬜⬜⬜ | 0 | 5 | 10 | 15 |
| Solution reading and export | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 12 | 12 |
| Stream server (str2str) | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 5 | 5 |
| Streams, NTRIP, downloads | 🟨🟨🟨⬜⬜⬜⬜⬜⬜⬜ | 0 | 5 | 11 | 16 |
| Time and coordinates | 🟩🟩🟩🟩🟩🟩🟩🟩🟨⬜ | 24 | 3 | 4 | 31 |

<details>
<summary>Status meaning</summary>

Public C API: each function that a line of `src/rtklib.h` starting with `EXPORT`
declares, at its one definition in `src/` that is not `static` and not in a `LAPACK`
block; column `api` is `yes` on its row. Callbacks that a program writes (`showmsg`,
`settspan`, `settime`) are not in it. 334 functions in 42 files. Table counts 297 of
them, all but the left-out ones (last item below), and shows the 29 of 30 areas that
have a counted function. Squares split by largest remainder; status above 0 gets one
square at least. A test makes table and this text from the data file.

Whole data file: 1729 C function definitions in 69 files, 30 areas: `Done` 140, `Partly`
132, `Planned` 328, `New` 896, `Out` 233.

- Ported (56, `Done` in data file): Rust code in a library crate does the work of the C
  function. Named test (column `check`) checks result against output of C program built
  from reference commit, C unit test (`test/utest`), or cited standard. Some tests need
  receiver logs not in repo; their names start with `local_`. Port differs from C on
  purpose in a case its checks do not have, or inside stated tolerance of a check;
  rustdoc in the file of the Rust item (column `rust`) names the known difference.
- Partly ported (44, `Partly`): Rust code does part of the work, or all of it without
  named check. Column `note`: what is missing.
- Not ported yet (197, `Planned`, `New` or `Out`): data file does not count the work as
  ported. Rust code for a part can exist without check; column `note` says so where
  known. Its `Out` rows (16) have no task and wait for an open project question (column
  `question`).
- Left out (37, `Out`): port needs no Rust function of its own. Column `note` starts
  with the reason: `replaced by Rust means:` (31; Rust or its standard library replaces
  it, for example `Drop`, `Vec`, `Mutex`), `dead code in C:` (4; C build does not use
  it), `stub in C:` (2; C has only a stub). For 2 of them column `question` names an
  open project question.

Column `issue`: owner of the row's work in project tracker (not public): a task, or the
epic of the port when no task owns it yet. A check covers data and options of its test,
not every input of the function.

Crate doc of `rtklib2` (`crates/rtklib2/src/lib.rs`) says what the library does today.

</details>
<!-- port-map:end -->

## Checks against the C program

The Cargo checks run on GitHub Actions on Linux, macOS and Windows, each on x86-64 and
ARM64; the tests run there in a debug and in a release build. The libraries build for
Android and iOS; nothing is linked or run there. The crate `rtklib2-core` also builds
without `std` (feature `libm`) for the bare-metal target `thumbv7em-none-eabihf`;
nothing runs there.

<details>
<summary>How tests compare with C</summary>

The tests compare the results epoch by epoch with the stored output of the C program
RTKLIB-EX for the stored data sets (GPS data of slice S2 with a base receiver, and one
hour of the stations STR1 and STR2 of Geoscience Australia); each test names the values
that it holds within a tolerance and the values that it only prints. The single point
`.pos` file written for the GPS data is compared with the stored C file line by line (a
standard deviation can differ in the last digit, because C stores it as `float`). The
stored C output was made on macOS on ARM64. On the other targets of CI one value of the
RTK status, the variance of a phase bias, is held only to the print step of the C trace
(0.001 m^2), not to the one of the C status file (0.000001 m^2): there it differed from
the stored output by up to 0.0000094 m^2 (measured on 2026-12-07). One reading is that
the last bits of the system math library cause this. A run of the C program on Linux on
ARM64 (built with GCC in an Ubuntu 24.04 container, 2026-12-07) supports this reading
for that target: the C output there also differed from the stored output, and the port
agreed with that C output within the bounds that the tests use on macOS on ARM64, also
for this variance. In one of the 20 RTK runs of slice S4, `rtk_gps_kin` (kinematic, with
dynamics; its filter is ill-conditioned, so a last bit can change its later epochs), the
C output on that target also had another solution status than the stored output in 1 of
its 120 epochs. Against that C output, a debug and a release build of the port both gave
the whole text of the C line in every solution line of the 20 RTK runs of slice S4. All
of this is measured on the stored runs on that target; see
`testdata/reference/commands.txt`, section 16. A run of the C program on Windows 11 on
ARM64 (built with MSVC in a virtual machine, 2026-12-07) supports this reading for that
target: the C output there also differed from the stored output, and the port agreed
with that C output within the bounds that the tests use on macOS on ARM64, also for this
variance. In the run `rtk_gps_kin` the C output on that target also had another solution
status than the stored output in 1 of its 120 epochs. Against that C output, a debug and
a release build of the port both gave the whole text of the C line in every solution
line of the 20 RTK runs of slice S4. All of this is measured on the stored runs on that
target; see `testdata/reference/commands.txt`, section 17. On Windows on x86-64, macOS
on Intel and Linux on x86-64 the reading is not checked by a run of the C program. NavIC
follows the rules of the C program, but no stored data set checks it. Results can differ
in the last bits between targets and, on macOS and iOS, between a debug and a release
build. In the RTK filter such a difference can grow: on macOS on ARM64, with the 20 RTK
runs of slice S4 of the tests, a release build gives the text of the stored C output in
every solution line (a test holds this), and a debug build gave it only in 3 runs. In
the debug build the positions stayed less than 0.0001 m away from the C output, but
other values moved, for example a standard deviation by up to 0.22 m and the time of a
solution by up to 0.005 s (measured on 2026-12-07, on that target only).

</details>

## Origin and thanks

This project is based on [RTKLIB](https://github.com/tomojitakasu/RTKLIB) by
Tomoji Takasu. The fork RTKLIB-EX comes from the RTKLIB branch `rtklib_2.4.3`
(version 2.4.3 b34). The reference of this port is the fork
[RTKLIB-EX](https://github.com/rtklibexplorer/RTKLIB), tag `v2.5.1`.

Many thanks to Tomoji Takasu for writing RTKLIB and for sharing it with the GNSS
community as open source. This project would not exist without that work.

Many thanks also to rtklibexplorer and to the contributors of RTKLIB-EX for
their work on the fork.

## Programs

`rtklib2-gui` is a desktop program for u-blox receivers. It shows the fix, the
signals, the sky, a dashboard, the device and the messages. It records the bytes
that it reads to a file, and it reads and changes the configuration of the
receiver. It is a program, not part of the library, and it is not published on
crates.io.

Start it with `cargo run -p rtklib2-gui --release`. It needs Rust 1.95 or newer.

The program is built and its tests run on Linux, macOS and Windows, each on x86-64
and ARM64. It was tried with a u-blox ZED-F9P (HPG 1.32) over USB on macOS: the
connection, the fix and sky views, the dashboard and device views, and the
recording of the bytes. The configuration screen is checked by unit tests. Its
writes to the BBR and Flash layers, the return to defaults and the resets have not
been tried on a receiver. No other receiver and no other system with a receiver was
checked.

## License

This project is under the BSD 2-Clause License. See the file `LICENSE`.
RTKLIB and RTKLIB-EX are also distributed under the BSD 2-Clause License,
Copyright (c) 2007-2020, T. Takasu.
