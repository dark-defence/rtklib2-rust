# rtklib2-rust

An open-source Rust library for standard and precise GNSS positioning. It is a
rewrite of RTKLIB in Rust. The aim is a library that GNSS engineers can use in their
own projects with little effort.

## Status

<!-- port-map:begin -->
![Port of RTKLIB-EX v2.5.1 to Rust: 116 ported, 98 partly, 1287 not yet, 228 no task, of 1729 C functions](testdata/port-map/port-map.svg)

Picture counts C function definitions of RTKLIB-EX v2.5.1 (commit 62d4677) per area.
Status of each function: `testdata/port-map/port-map.tsv`.

<details>
<summary>Status meaning</summary>

Reference of this port: RTKLIB-EX v2.5.1. Picture counts its 1729 function definitions
in 69 files, 30 areas. Top bar: whole port. Each table bar: one area. Full bar length:
all C functions of its row. A test makes picture and this text from the data file.

- Ported (116, `Done` in data file): Rust code in a library crate does the work of the C
  function. Named test (column `check`) checks result against output of C program built
  from reference commit, C unit test (`test/utest`), or cited standard. Some tests need
  receiver logs not in repo; their names start with `local_`. Port differs from C on
  purpose in a case its checks do not have, or inside stated tolerance of a check:
  column `note` names the known difference.
- Partly ported (98, `Partly`): Rust code does part of the work, or all of it without
  named check. Column `note`: what is missing.
- Not ported yet (1287, `Planned` or `New`): data file does not count the work as
  ported. Rust code for a part can exist without check; column `note` says so where
  known.
- No task (228, `Out`): port has no task for it. Column `note`: reason, for example dead
  code or stub in C, or job Rust does by itself. For 44 of them a project question is
  still open (column `question`).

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
