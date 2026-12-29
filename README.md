<p align="center">
  <img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/logo.svg" width="120" alt="Logo of rtklib2-rust: a satellite sends its signal to a receiver">
</p>

<h1 align="center">rtklib2-rust</h1>

<p align="center"><b>RTKLIB in Rust: a library and ready programs for GNSS positioning.</b></p>

<p align="center">
An open-source rewrite of RTKLIB for standard and precise GNSS positioning.<br>
Read receiver logs, make RINEX files, relay receiver streams, compute positions.<br>
Tests compare the results with the C program RTKLIB-EX.
</p>

<p align="center">
<a href="#from-source"><img src="https://img.shields.io/badge/Rust-1.89%2B-b7410e?style=flat-square&amp;logo=rust&amp;logoColor=white" alt="Rust 1.89+"></a>
<a href="https://github.com/dark-defence/rtklib2-rust/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-BSD--2--Clause-1f5f8b?style=flat-square" alt="License BSD-2-Clause"></a>
<a href="https://crates.io/crates/rtklib2"><img src="https://img.shields.io/crates/v/rtklib2?style=flat-square&amp;label=crates.io" alt="Version on crates.io"></a>
<a href="https://docs.rs/rtklib2"><img src="https://img.shields.io/docsrs/rtklib2?style=flat-square&amp;label=docs.rs" alt="Build of docs.rs"></a>
<a href="https://github.com/dark-defence/rtklib2-rust/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/dark-defence/rtklib2-rust/ci.yml?branch=main&amp;style=flat-square&amp;label=CI" alt="State of CI on main"></a>
</p>

<p align="center">
<a href="https://github.com/dark-defence/rtklib2-rust/releases/latest"><img src="https://img.shields.io/badge/Download-programs-b7410e?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Download programs"></a>
<a href="https://docs.rs/rtklib2"><img src="https://img.shields.io/badge/Read-API%20docs-1f5f8b?style=for-the-badge&amp;logo=docsdotrs&amp;logoColor=white" alt="Read API docs"></a>
<a href="https://github.com/dark-defence/rtklib2-rust/blob/main/guide/library.md"><img src="https://img.shields.io/badge/Read-user%20guide-0f7a4a?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="Read user guide"></a>
</p>

<p align="center">
<a href="https://github.com/dark-defence/rtklib2-rust/blob/main/guide/gui.md"><img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-fix-and-sky.png" width="880" alt="Window of rtklib2-gui with the state of the fix and a sky plot"></a><br>
The desktop program <code>rtklib2-gui</code>.
</p>

## Why rtklib2

The aim is a library that GNSS engineers can use in their own projects with little
effort.

- **Checked against C.** Tests compare results epoch by epoch with stored output of
  RTKLIB-EX. In release builds on macOS ARM64, every solution line of all stored RTK
  float runs with broadcast ephemeris but two, and of seventeen stored runs with integer ambiguity search, must equal
  the stored text. Where fix KD-RK18 changes a run, that text comes from RTKLIB-EX with
  one function changed, for auto calibration also with one line changed. See [the
  checks](#checks-against-the-c-program).
- **C defects fixed.** [A list][guide-fixed-c-defects] names each defect of the C code
  that rtklib2 fixes, and its effect.
- **One library entry.** Add `rtklib2` and get RINEX, UBX, RTCM 3, positioning and
  streams.
- **Many systems.** Tests run on Linux, macOS and Windows, on x86-64 and ARM64. The
  libraries also build for Android and iOS, and the core for a bare-metal ARM target.
  Nothing runs on those three.
- **Safe Rust.** The compiler forbids `unsafe` in the code of this project.
  Dependencies can hold it.
- **Ready programs.** Download `rtklib2` and `rtklib2-gui` for six targets. No Rust
  needed.

**Limits of 0.3.0:** no PPP, no moving base, no SBAS corrections, no RINEX 4, no packed
input files. See [limits and differences][guide-differences].

## A tour

The desktop program `rtklib2-gui` shows and records the data of a u-blox receiver, takes
corrections from an NTRIP caster, opens recordings, solution files and KML files, and
shows them on a map and in plots.

<table>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-map.png" width="420" alt="Ways of two receivers at sea along the coast of New Zealand"><br>
<b>Map.</b> Positions of every receiver.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-satellites.png" width="420" alt="Satellites with their paths around the globe, one with its values"><br>
<b>Satellites.</b> Where they are around the Earth.
</td>
</tr>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-compare.png" width="420" alt="Two tracks and a known point, with distances, lines and an ellipse"><br>
<b>Compare.</b> Distances between tracks, or to a known point.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-plots.png" width="420" alt="East, north and up of two solution files over time"><br>
<b>Plots.</b> Solution files over time.
</td>
</tr>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-recording.png" width="420" alt="Three tracks of a recording on a map with a time bar and Play"><br>
<b>Recording.</b> Open it and play it again.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-rinex.png" width="420" alt="Window that lists the RINEX files to make from a recording"><br>
<b>Make RINEX files.</b> From a recording.
</td>
</tr>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-dashboard.png" width="420" alt="Plots of satellites, signal strength, accuracy, PDOP and position scatter"><br>
<b>Dashboard.</b> Ten minutes of the fix as plots.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-signals.png" width="420" alt="Bars of signal strength for each satellite and signal"><br>
<b>Signals.</b> Strength of every signal.
</td>
</tr>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-messages.png" width="420" alt="Table of UBX messages with count and rate"><br>
<b>Messages.</b> What the receiver sends, and how often.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-device.png" width="420" alt="Version strings and radio state of a receiver"><br>
<b>Device.</b> Version and radio state.
</td>
</tr>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-configuration.png" width="420" alt="Receiver settings by name, with a button for rover or base"><br>
<b>Configuration.</b> Settings by name, rover or base.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-rtklib2.png" width="420" alt="Position of rtklib2 next to the position of the receiver"><br>
<b>rtklib2.</b> The library computes its own position, live.
</td>
</tr>
<tr>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-corrections.png" width="420" alt="NTRIP caster with data rate, messages and base station"><br>
<b>Corrections.</b> Data of a base station from an NTRIP caster.
</td>
<td width="420" valign="top">
<img src="https://raw.githubusercontent.com/dark-defence/rtklib2-rust/95e25f5ad9220f51911130e80b84a57a8ea34dd4/guide/images/gui-rtk.png" width="420" alt="RTK position of rtklib2 with the state of the base station"><br>
<b>RTK.</b> A position relative to a base station, live.
</td>
</tr>
</table>

## Features

| Area | Highlights |
| --- | --- |
| Positions | Single point from code, velocity from Doppler. DGPS with code only, or a check against a known rover position. Live RTK of a u-blox rover with an RTCM 3 base. RTK with a fixed base, forward, backward or combined over stored epochs, static, kinematic or static start, one to four frequencies. Integer ambiguity search in each epoch, continuous, instantaneous or fix-and-hold (the default, as in RTKLIB; BeiDou left float unless switched on). GLONASS: on, off, auto calibration or fix-and-hold (the default of the library; `rtklib2 rnx2rtkp` without an option file takes `on`, as RTKLIB). Receiver antennas in RTK (ANTEX and NGS files). Positions at time marks. |
| Satellites | Single point checks against C cover GPS, GLONASS, Galileo, BeiDou and QZSS. SBAS type 9 orbits. NavIC follows the C rules, no stored data checks it. |
| RINEX | Reads 2.00 to 2.99 and 3.00 to 3.05. Writes 2.10 to 2.12 and 3.00 to 3.05, also from UBX and RTCM 3 logs (`rtklib2 convbin`). |
| Receiver data | Decodes UBX and RTCM 3. Encodes RTCM 3. |
| Streams | Serial, files, TCP, UDP and NTRIP. One input, up to four outputs, relayed or converted (`rtklib2 str2str`). |
| Results | Writes `.pos` text of RTKLIB (degrees, XYZ, baseline, degrees-minutes-seconds, GPST, UTC, JST), with velocity columns and the lines of the processing options. Writes heights above the ellipsoid or above the geoid (EGM96), and NMEA sentences. Writes the solution status file of RTK and single point runs. Reads `.pos` text, with velocity columns, and GSI daily coordinates. Reads and writes option files (`.conf`). Computes `.pos` files from RINEX files (`rtklib2 rnx2rtkp`). |
| Small targets | `rtklib2-core` builds without `std` (with `alloc`, feature `libm`). |
| Desktop program | Shows u-blox receivers, recordings, solution and KML files on a globe and in plots, with satellites and comparison. Records, makes RINEX files and changes receiver settings. Takes corrections from an NTRIP caster and sends them to the receiver on request. Computes a live position, single point or RTK. |

## Get rtklib2

### Programs

To start the desktop program, take the file for your system from the
[releases list][releases].

| System | File | How to start |
| --- | --- | --- |
| macOS 11 or newer, Intel and Apple Silicon | `rtklib2-gui-<version>-macos-universal-unsigned.dmg` | Open it, drag **rtklib2 GUI** to **Applications** and start it there |
| Windows, x86-64 and ARM64 | `rtklib2-gui-<version>-windows-setup-unsigned.exe` | Run it, then start **rtklib2 GUI** from the Start menu. It needs no administrator rights |
| Ubuntu 22.04 or newer, x86-64 (`amd64`) and ARM64 (`arm64`) | `rtklib2-gui_<version>_<cpu>.deb` | `sudo apt install ./rtklib2-gui_<version>_<cpu>.deb`, then start **rtklib2 GUI** from the list of programs |

`unsigned` in a name says that the file has no signature that the system knows. The
system then warns before the first start: [what to do][guide-gui-start]. Each file has a
`.sha256` file beside it.

For the command line, other Linux systems and scripts there are archives, on the same
list. They are named `rtklib2-0.3.0-<target>.tar.gz` (Windows: `.zip`) and have a
`.sha256` file. Each holds `rtklib2` and `rtklib2-gui`. The six targets are Linux, macOS
and Windows on x86-64 and ARM64.

- `rtklib2 str2str` relays one input to up to four outputs. Selected outputs convert UBX
  or RTCM 3 to RTCM 3, with message lists, station metadata and visible loss counts.
  [Guide][guide-str2str].
- `rtklib2 convbin` converts a UBX or RTCM 3 log to RINEX files and an SBAS message log.
  [Guide][guide-convbin].
- `rtklib2 rnx2rtkp` computes receiver positions from RINEX files, single point or
  relative to a base station. It takes unpacked RINEX files: packed files (`.gz`, `.Z`,
  `.zip`, `.tar`, Hatanaka) are refused. [Guide][guide-rnx2rtkp].
- `rtklib2-gui` is a desktop program for u-blox receivers, their recordings, solution
  files and KML files. It shows the fix, the signals and the satellites of receivers,
  draws tracks on a globe and in plots, and compares them. It records the bytes of a
  receiver, makes RINEX files from a recording, and reads and changes the configuration
  of the receiver. It computes a live position, single point or RTK with the base data of
  a caster. It takes corrections from an NTRIP caster, shows and records them, and
  sends them to the receiver when you ask it to. It is a program, not part of the library,
  and it is not published on crates.io. [Guide][guide-gui].

`rtklib2-gui` changes message outputs of the receiver: its automatic requests use RAM
only, and its Configuration view can also write BBR and Flash on request. Read its guide
before you connect a receiver.

The map takes its pictures from the services of Esri over the internet, only while the
view **Map** is open with an online ground map, which is the choice at the start. The
service sees which place is viewed. The ground map **World, built in** asks nobody. An
NTRIP caster that you name gets the user name and the password without encryption, and
the position of the receiver while its box is on. See
[what leaves your computer][guide-gui-network].

The program is built and its tests run on Linux, macOS and Windows, each on x86-64 and
ARM64. It was tried with a u-blox ZED-F9P (HPG 1.32) over USB on macOS: the connection,
the fix and sky views, the dashboard, device and messages views, the recording of the
bytes, the raw and the processed position in the list of receivers, and in the
Configuration view reading RAM, Flash and Default and writing to RAM: the switch from
base to rover and back, a short survey, the point taken from it into the fields, and the
corrections on USB. The receiver rejected the read of BBR. Unit tests check the rest of
that view. **Restart** was tried once: the receiver gave no data until its USB cable was
taken out and put back. Writes to the BBR and Flash layers, the return to defaults and
the other resets have not been tried on a receiver. No other receiver and no other system
with a receiver was checked. Automated tests check the view **Corrections** and RTK in
the view **rtklib2**.

### Library

```sh
cargo add rtklib2@0.3.0
```

See [all versions on crates.io][versions]. API docs on docs.rs, latest published
version: [`rtklib2`][docs], [`rtklib2-core`][docs-core],
[`rtklib2-formats`][docs-formats] and [`rtklib2-stream`][docs-stream].

### From source

Rust 1.89 builds the libraries and `rtklib2`. `rtklib2-gui` needs Rust 1.95 or newer and
a C compiler for `ring`, the cryptography library of its HTTPS client; on Windows on
ARM64 the program `clang` too. See the [GUI guide][guide-gui].

```sh
cargo run --locked -p rtklib2-cli --release -- str2str -h
cargo run --locked -p rtklib2-cli --release -- convbin --help
cargo run --locked -p rtklib2-cli --release -- rnx2rtkp --help
cargo run --locked -p rtklib2-gui --release
```

## Quick start

The commands replace existing output files without a question. `str2str` runs until you
stop it with Ctrl-C.

```sh
# One UBX log to RINEX 3.04 files
rtklib2 convbin -r ubx -v 3.04 -od -os rover.ubx

# One UBX file to RTCM 3 and a raw copy
rtklib2 str2str -in file://input.ubx#ubx -msg 1004,1019 \
  -out file://base.rtcm3#rtcm3 -out file://raw.ubx

# Positions relative to a base station with a known position (ECEF, m)
rtklib2 rnx2rtkp -p 2 -i -r X Y Z -o out.pos rover.obs base.obs nav.nav
```

Single point positions from two RINEX files:

```rust,no_run
use rtklib2::rinex::{read_nav_file, read_obs_file};
use rtklib2::spp::{Spp, SppOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let observations = read_obs_file("rover.obs")?;
    let navigation = read_nav_file("rover.nav")?;
    let mut spp = Spp::new(SppOptions::default());
    for epoch in &observations.epochs {
        // An epoch with no solution gives an error. Go on with the next epoch.
        if let Ok(solution) = spp.solve(epoch, &navigation) {
            println!("{:?} {:?}", epoch.time, solution.position);
        }
    }
    Ok(())
}
```

The [API docs][docs] have more examples, also for RTK.

## Architecture

| Crate | What it holds |
| --- | --- |
| `rtklib2` | One public entry to the three libraries below. Most users add only this. |
| `rtklib2-core` | Time, coordinates, broadcast orbits, single point and RTK. No file or network access. |
| `rtklib2-formats` | RINEX, UBX, RTCM 3, conversion, protocol text. |
| `rtklib2-stream` | Serial, files, TCP, UDP, NTRIP, stream server, live single point and RTK sessions. |
| `rtklib2-cli` | Program `rtklib2` with `convbin`, `str2str` and `rnx2rtkp`. |
| `rtklib2-gui` | Desktop program for u-blox receivers. Not on crates.io. |

## Status

<!-- port-map:begin -->
Table counts public C API of RTKLIB-EX v2.5.1 (commit 62d4677): 294 of 334 functions of
`src/rtklib.h`. Left out 40: Rust or its standard library replaces them, or they are
dead code or stubs in C. All 1729 C functions: `testdata/port-map/port-map.tsv`.

🟩🟩🟩🟩🟨🟨⬜⬜⬜⬜ 127 ported, 58 partly, 109 not yet.

<details>
<summary>Table by area</summary>

🟩 ported, 🟨 partly, ⬜ not yet. Bar: 10 squares per row.

| Area | Status | ported | partly | not yet | total |
|:---|:---|---:|---:|---:|---:|
| **All** | 🟩🟩🟩🟩🟨🟨⬜⬜⬜⬜ | 127 | 58 | 109 | 294 |
| Atmosphere models | 🟩🟩🟩🟩🟩🟩🟩🟩⬜⬜ | 4 | 0 | 1 | 5 |
| Broadcast orbits, almanac, TLE | 🟩🟩🟩🟩🟨🟨🟨⬜⬜⬜ | 4 | 4 | 4 | 12 |
| Common utilities | 🟩🟩🟩🟨🟨⬜⬜⬜⬜⬜ | 15 | 8 | 20 | 43 |
| Earth models, geoid, datums | 🟩🟩🟩🟩🟩🟩🟨⬜⬜⬜ | 7 | 1 | 4 | 12 |
| Navigation message frames | 🟨🟨🟨🟨🟨🟨⬜⬜⬜⬜ | 0 | 7 | 4 | 11 |
| Option files | 🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 | 9 | 0 | 0 | 9 |
| PPP | 🟨🟨🟨🟨🟨⬜⬜⬜⬜⬜ | 0 | 1 | 1 | 2 |
| Post-processing (rnx2rtkp) | 🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 | 4 | 0 | 0 | 4 |
| Precise products and antennas | 🟩🟩🟩🟩🟩🟩🟨⬜⬜⬜ | 8 | 2 | 5 | 15 |
| RINEX reading | 🟨🟨🟨🟨⬜⬜⬜⬜⬜⬜ | 0 | 2 | 3 | 5 |
| RINEX writing, convbin | 🟩🟩🟩🟩🟨🟨🟨🟨🟨🟨 | 5 | 7 | 0 | 12 |
| RTCM 2 | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 3 | 3 |
| RTCM 3 decoding | 🟩🟩🟩🟩🟩🟩🟩🟨🟨🟨 | 2 | 1 | 0 | 3 |
| RTCM 3 encoding | 🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 | 1 | 0 | 0 | 1 |
| RTK fix, ambiguity resolution | 🟩🟩🟩🟩🟩🟩🟩🟩🟩🟩 | 4 | 0 | 0 | 4 |
| RTK float and RTK modes | 🟨🟨🟨🟨🟨🟨🟨🟨🟨🟨 | 0 | 2 | 0 | 2 |
| Real-time server, rtkrcv | 🟩🟨⬜⬜⬜⬜⬜⬜⬜⬜ | 1 | 1 | 13 | 15 |
| Receiver: NovAtel, Unicore | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 4 | 4 |
| Receiver: Septentrio | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 3 | 3 |
| Receiver: other makers | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 17 | 17 |
| Receiver: u-blox | 🟨🟨🟨🟨🟨🟨🟨⬜⬜⬜ | 0 | 2 | 1 | 3 |
| SBAS | 🟩🟩🟩🟩🟩🟨🟨⬜⬜⬜ | 6 | 2 | 4 | 12 |
| Satellites, signals, obs data | 🟩🟩🟩🟩🟩🟩🟩🟨🟨⬜ | 12 | 3 | 1 | 16 |
| Single point positioning | 🟨🟨🟨🟨🟨🟨🟨🟨🟨🟨 | 0 | 3 | 0 | 3 |
| Solution output | 🟩🟩🟩🟩🟩🟩🟩🟩🟩🟨 | 13 | 1 | 0 | 14 |
| Solution reading and export | ⬜⬜⬜⬜⬜⬜⬜⬜⬜⬜ | 0 | 0 | 12 | 12 |
| Stream server (str2str) | 🟩🟩🟩🟩🟨🟨🟨🟨🟨🟨 | 2 | 3 | 0 | 5 |
| Streams, NTRIP, downloads | 🟩🟨🟨🟨🟨🟨⬜⬜⬜⬜ | 2 | 7 | 7 | 16 |
| Time and coordinates | 🟩🟩🟩🟩🟩🟩🟩🟩🟨⬜ | 28 | 1 | 2 | 31 |

<details>
<summary>Status meaning</summary>

Public C API: each function that a line of `src/rtklib.h` starting with `EXPORT`
declares, at its one definition in `src/` that is not `static` and not in a `LAPACK`
block; column `api` is `yes` on its row. Callbacks that a program writes (`showmsg`,
`settspan`, `settime`) are not in it. 334 functions in 42 files. Table counts 294 of
them, all but the left-out ones (last item below), and shows the 29 of 30 areas that
have a counted function. Squares split by largest remainder; status above 0 gets one
square at least. A test makes table and this text from the data file.

Whole data file: 1729 C function definitions in 69 files, 30 areas: `Done` 491, `Partly`
219, `Planned` 11, `New` 752, `Out` 256.

- Ported (127, `Done` in data file): Rust code in a library crate does the work of the C
  function. Named test (column `check`) checks result against output of C program built
  from reference commit, C unit test (`test/utest`), or cited standard. Some tests need
  receiver logs not in repo; their names start with `local_`. Port differs from C on
  purpose in a case its checks do not have, or inside stated tolerance of a check;
  rustdoc in the file of the Rust item (column `rust`) names the known difference.
- Partly ported (58, `Partly`): Rust code does part of the work, or all of it without
  named check. Column `note`: what is missing.
- Not ported yet (109, `Planned`, `New` or `Out`): data file does not count the work as
  ported. Rust code for a part can exist without check; column `note` says so where
  known. Its `Out` rows (16) wait for a decision whether the port needs them.
- Left out (40, `Out`): port needs no Rust function of its own. Column `note` starts
  with the reason: `replaced by Rust means:` (33; Rust or its standard library replaces
  it, for example `Drop`, `Vec`, `Mutex`), `dead code in C:` (5; C build does not use
  it), `stub in C:` (2; C has only a stub).

A check covers data and options of its test, not every input of the function.

Crate doc of `rtklib2` (`crates/rtklib2/src/lib.rs`) says what the library does today.

</details>
</details>
<!-- port-map:end -->

## Checks against the C program

GitHub Actions runs the Cargo checks on Linux and Windows, each on x86-64 and ARM64, and
on macOS x86-64. On macOS ARM64 the same checks run on a Mac of this project before a
change is merged; that run has no public log. The tests run with debug assertions and in
a release build. The libraries build for Android and iOS; nothing is linked or run there.
The crate `rtklib2-core` also builds without `std` (feature `libm`) for the bare-metal
target `thumbv7em-none-eabihf`; nothing runs there.

<details>
<summary>How tests compare with C</summary>

The tests compare the results epoch by epoch with the stored output of the C program
RTKLIB-EX for the stored data sets (GPS data with a base receiver, and one hour of the
stations STR1 and STR2 of Geoscience Australia); each test names the values that it
holds within a tolerance and the values that it only prints. The single point `.pos`
file written for the GPS data is compared with the stored C file line by line (a
standard deviation can differ in the last digit, because C stores it as `float`). The
stored C output was made on macOS on ARM64.

The expected text of the RTK tests is the output of RTKLIB-EX at the named commit. In
the runs where the covariance form of the filter changes that output (known difference
KD-RK18), it is the output of RTKLIB-EX with this one function changed. For the run with
GLONASS auto calibration one line more is changed, the channel step of fix KD-RK20. The
patches are in `testdata/reference/stable/`, and the output of the unchanged program
stays beside it. In one trial run on Linux ARM64 (GCC), with 38 of the option files, the
C text of the changed function differed from the macOS text in 13 of 4333 solution
lines; with the unchanged one, in 1538. The output of that run is not stored. See
`testdata/reference/commands.txt`.

Historical runs on 2026-12-07 support the reading that the last bits of the system math
library cause differences between targets: for Linux ARM64 (GCC, Ubuntu 24.04
container) and Windows 11 ARM64 (MSVC, virtual machine). On each target the C output
differed from the stored macOS output, including the phase bias variance. The port of
that date agreed with the same-target C output within the bounds used by tests then.
In `rtk_gps_kin` (kinematic, with dynamics), C also had another solution status than
the stored output in 1 of 120 epochs on each target. In this run the covariance form of
RTKLIB-EX depends on the last bits. That port gave the whole C solution text in every
line of all 20 RTK runs, in debug and release. See `testdata/reference/commands.txt`,
sections 16 and 17. These measurements predate the RTK changes. They do not show that
the current port repeats those results. On Windows x86-64, macOS Intel and Linux
x86-64, this reading has no check from a run of C.

NavIC follows the C rules, but no stored data set checks it. Last bits can differ
between targets and, on macOS and iOS, between debug and release. With default `std`
math on macOS ARM64, release tests require every solution line of all stored RTK float
runs with broadcast ephemeris but two to equal the whole stored C `.pos` text. This covers 2672 lines of 23 runs
and excludes the headers: 955 lines of 8 runs equal the text of the unchanged program,
and 1717 lines of 15 runs the text of the changed one. The stored run with precise
products is compared within bounds only, because its C output comes from a Linux build.
Two runs have separate checks.

- In `multi_dop`, the changed choice of reference satellite can alter deviation digits.
- In `gps_iflc`, the changed ionosphere-free variance and bias units move positions
  and deviations. The position check allows 0.15 m per axis from C. The deviations
  are only printed as information.

Seventeen stored runs with integer ambiguity search (continuous, instantaneous,
fix-and-hold, also for GLONASS, GLONASS auto calibration, static start, one with
dynamics and 30 s between the epochs, one with the default options and one of a moving
receiver) are compared too.
In release builds on macOS ARM64 all their 2086 solution lines must equal the C text;
115 of them are text of the unchanged program. On every target the tests require the
time, status and satellite count of C, ratio, position and deviations within stated
bounds, and for each search of thirteen runs the satellite pairs, integers and verdict
of the C trace. These checks compare with C only; no test measures the rate of wrong
fixes. The run with dynamics is also checked against surveyed marks, as a guard against
jumps, not as a claim of accuracy. See the [tests of fixed
solutions](https://github.com/dark-defence/rtklib2-rust/blob/main/crates/rtklib2-formats/tests/rtk_fix_reference.rs).

Eight stored runs of the modes `dgps` and `fixed` are compared in the same way. Two of
them equal the C text only after the covariances are rounded to single precision, as C
holds them. The NMEA sentences are compared with stored text of the C code, except for the
fixed defects KD-NM1 to KD-NM6. The live RTK session is compared with two stored runs,
with their epochs given in order.

See the [RTK reference tests](https://github.com/dark-defence/rtklib2-rust/blob/main/crates/rtklib2-formats/tests/rtk_reference.rs) for current
checks and bounds. The module doc of [`rtklib2_core::rtk`](https://github.com/dark-defence/rtklib2-rust/blob/main/crates/rtklib2-core/src/rtk.rs)
describes the known differences. These tests check how closely the port agrees with C.
They do not measure position accuracy.

Matching-line counts in debug and on other targets are printed as
information. No whole-line assertion applies there.

</details>

## Version 0.3.0

If your code writes GGA sentences, or you use `rtklib2 str2str -n`, read [What changes
for users](#what-changes-for-users) first.

### What is new

Library:

- Live RTK: `rtklib2::stream::rtk_session::RtkSession` takes the bytes of a u-blox rover
  and of an RTCM 3 base. It gives a position, or the reason why there is none, for each
  epoch of the rover. It opens no port and no connection.
- Mode `RtkMode::Dgps`: a position relative to a base from code measurements only.
- Mode `RtkMode::Fixed`: the position of the rover is given, to check data against a known
  place.
- NMEA sentences RMC, GGA, GST, GSA and GSV, one by one or as a solution file
  (`PosForm::Nmea`).
- Heights above the geoid from a built-in model, EGM96 on a grid of 1 degree
  (`rtklib2::geoid`, `PosOptions::height`).
- Option files take the values for these modes, for NMEA and for heights above the geoid.

Command:

- `rtklib2 rnx2rtkp` has the modes `-p 1` (DGPS) and `-p 6` (fixed), NMEA output with
  `-n`, and heights above the geoid with `out-height` `geodetic` in an option file.
  [Guide][guide-rnx2rtkp].
- NMEA output fixes six defects of RTKLIB-EX: KD-NM1 to KD-NM6 in the [list of fixed
  defects][guide-fixed-c-defects].

GUI program `rtklib2-gui`:

- New view **Corrections**: takes RTCM 3 data from an NTRIP caster, one connection for
  each receiver. It lists the mountpoints and shows the state, the data rate, the
  messages, the base station and its satellites.
- Sends the corrections to the receiver while a box is on. The box starts off. A warning
  comes when the receiver ignores corrections because its age limit is 0. Sends the
  position of the receiver to the caster only while a second box is on. This box goes on
  by itself when you pick a mountpoint that asks for the position.
- A recording also saves the corrections, in a file of their own (`.rtcm3`).
- The map shows the base station, with a line to the receiver and the distance.
- RTK in the view **rtklib2**, beside single point, with the data of the caster.

### What changes for users

- **Altitude in GGA.** Without a geoid separation of your own (`GgaFix::geoid_separation`
  is `None`), the altitude is now above the geoid, and the separation comes from the
  built-in model. Version 0.2.0 wrote the height above the ellipsoid and 0. This also
  changes the sentence that `rtklib2 str2str -n` and `StreamServer` send. `Some(0.0)`
  gives the altitude and the separation of before. The command has no option for the old
  altitude.
- **Last digit in GGA.** The seventh decimal of the minutes can differ by one: it is now
  rounded as in RTKLIB-EX.
- **Option files.** The values `dgps` and `fixed` of `pos1-posmode`, `nmea` of
  `out-solformat` and `geodetic` of `out-height` now take effect. Version 0.2.0 listed
  them as not supported, and `rtklib2 rnx2rtkp` refused them.
- **Status `Dgps`.** It is also the status of the solutions of the new mode
  `RtkMode::Dgps` (with the option `output_single` a solution can be `Single`).
- **Take the new version.** `cargo update` does not take 0.3.0 into a project that says
  `rtklib2 = "0.2"`: write `rtklib2 = "0.3"` or run `cargo add rtklib2@0.3.0`. No public
  item is removed or renamed. See the [library
  guide](https://github.com/dark-defence/rtklib2-rust/blob/main/guide/library.md#changes-in-version-030).
- **GUI program:** the box **rtklib2 SPP** is now **rtklib2 position**.

### Limits

No PPP and no precise orbits. No moving base. RTK with the ionosphere-free combination
stays float. With a base far away the solution can stay float. No geoid model from a file.
`rtklib2 rnx2rtkp` writes no GSA and no GSV sentences. NMEA sentences are written, not
read. No packed RINEX files, no SBAS corrections, no RINEX 4. The single point solution
has no other choice of ionosphere model (only the values of GPS or QZSS) or of troposphere
model, and no antenna correction. Antenna files give one GPS value for all systems. No
earth tides. Live RTK takes a u-blox rover and an RTCM 3 base, and it has no command of
its own. The base must send its position (message 1005 or 1006), or your code gives it.
Base data older than 30 seconds are not used by default. The position is in the reference
frame of the base; nothing converts it. No test compares with RTKLIB-EX a live run whose
base data are always about 1 second old. In the GUI program: NTRIP 1.0 without encryption,
no automatic reconnect, the options of RTK cannot be changed, and recordings are computed
by single point only. A fix can be wrong; no test measures the rate of wrong fixes.

<details>
<summary>Version 0.2.0</summary>

If your project or your computer has version 0.1.0 or 0.1.1, read **Who must act** below
first.

**What is new**

Library:

- RTK with integer ambiguity search: each epoch, continuous, instantaneous or
  fix-and-hold; GLONASS off, on, auto calibration or fix-and-hold; BeiDou on request.
- RTK backward and combined, static start, and one solution for a static run.
- Receiver antennas in RTK: ANTEX and NGS files and the antenna delta, by name or from
  the observation header.
- New options: weight and mask by signal strength, satellite lists, receiver error,
  Doppler error.
- Runs over all epochs of a file (`rtklib2::post`). The base position can come from the
  data, the header, a station position file or a SINEX file.
- Positions at time marks.
- Reads `.pos` files. Writes more `.pos` forms (XYZ, baseline, UTC, JST,
  degrees-minutes-seconds, velocity, option lines) and the solution status file.
- Reads and writes option files (`.conf`).
- The RINEX reader takes a time span and a step, joins files, and keeps the station data
  and time marks of the header and the epochs.
- Post-processing and RINEX output over files in `rtklib2-stream`; file names with `*`
  and key words.
- QZSS ionosphere values, a UBX-NAV-SVIN decoder and more configuration keys.

Command:

- `rtklib2 rnx2rtkp` computes positions from RINEX files: single point or relative,
  option files, spans of files, several rovers and base stations, a status file and an
  events file. [Guide][guide-rnx2rtkp].
- `rtklib2 str2str` also writes a block that was read before the stop.

GUI program `rtklib2-gui`:

- A map as a globe, colours by track or solution type. The view **Map** asks Esri for
  pictures over the internet, or takes a built-in world: see [what leaves your
  computer][guide-gui-network].
- Several solution, KML, KMZ and recording files at once; drag and drop (not on Wayland).
- Plots: position, difference of two files, satellites and ratio.
- Compares tracks with each other or with a known point that you give, with lines and
  each solution's own estimate as an ellipse.
- Recordings with a time bar and **Play**, and a position computed again without the
  weight by signal strength.
- A window that makes RINEX files from a recording.
- Satellites around the globe, also at past moments.
- Up to eight receivers, with the raw and the processed position.
- Configuration with plain names, a rover and base switch and the progress of a survey.
- The difference plot of the view **rtklib2** marks each change of the weight.
- Its own icon. The weight by signal strength is on at the start, so the first live
  position differs from that of 0.1.1.

**Who must act**

- **Float RTK of 0.1.0 and 0.1.1 with dynamics on (the default) and 15 s or more between
  epochs can give wrong positions.** Take 0.2.0. `cargo update` does not take 0.2.0 into
  a project that says `rtklib2 = "0.1"`: write `rtklib2 = "0.2"` or run
  `cargo add rtklib2@0.2.0`. See KD-RK18 in the [list of fixed
  defects][guide-fixed-c-defects].
- **The RTK default of the library now searches and holds the integers.** A fixed epoch
  has the status `Fix`, not `Float`. To keep every solution float, set `ambiguity.mode`
  to `AmbiguityMode::Off`. A fixed solution is no proof of right integers.
- **Changed names.** `RtkOptions::acceleration_variance_limit` is now
  `position_variance_limit` and also limits the integer search. `SignalObs` has two new
  fields, so a full literal or pattern of it does not compile. See the [library
  guide](https://github.com/dark-defence/rtklib2-rust/blob/main/guide/library.md#changes-in-version-020).
- **GUI program on an Intel Mac:** it needs macOS 11 or newer.

**Limits**

No PPP and no precise orbits. No moving base and no `dgps` or `fixed` mode. RTK with the
ionosphere-free combination stays float. No NMEA output and no height above the geoid
in the output. No packed RINEX files, no SBAS corrections, no RINEX 4. The single point
solution has no other choice of ionosphere model (only the values of GPS or QZSS) or of
troposphere model, and no antenna correction. Antenna files give one GPS value for all
systems. No earth tides. The live position of the GUI program is single point only. No
test measures the rate of wrong fixes.

</details>

<details>
<summary>Version 0.1.1</summary>

Version 0.1.1 repaired one defect of version 0.1.0, on Windows only, and added links to
the API docs. Version 0.2.0 holds the repair too.

- What happens in version 0.1.0: the TCP client and NTRIP client streams can drop a good
  connection with a receive error. `TcpClientStream` and `NtripClientStream` connect
  again after the reconnect time, 10 s by default, and the data of that time is missing.
  `NtripClient` gives the error to its caller. The status text of `TcpClientStream` and
  `NtripClientStream` starts with `recv error`.
- Where: `rtklib2 str2str` with `tcpcli://` and `ntrip://` paths, and the library types
  `TcpClientStream`, `NtripClientStream` and `NtripClient`.
- Cause: the streams used a connection again after a receive timeout.
  [Microsoft says][rcvtimeo] that such a connection is in an indeterminate state and
  should be closed. The streams now wait without a receive timeout.
- Check: a loopback test with the streams of version 0.1.0 ended with receive errors on
  Windows ARM64. It passes there with version 0.1.1. The test saw no error on Windows
  x86-64; this does not exclude it there.

</details>

The release holds four library packages, the package `rtklib2-cli` with the program
`rtklib2`, and the desktop program `rtklib2-gui`.

The differences from RTKLIB-EX are always on, and no switch restores the C behavior.

User guide:

- [Use the library][guide-library]
- [Convert receiver logs to RINEX with `convbin`][guide-convbin]
- [Relay and convert streams with `str2str`][guide-str2str]
- [Compute positions from RINEX files with `rnx2rtkp`][guide-rnx2rtkp]
- [Desktop program `rtklib2-gui`][guide-gui]
- [Limits and differences from RTKLIB-EX][guide-differences]
- [Defects of the C code that rtklib2 fixes][guide-fixed-c-defects]

[docs]: https://docs.rs/rtklib2
[docs-core]: https://docs.rs/rtklib2-core
[docs-formats]: https://docs.rs/rtklib2-formats
[docs-stream]: https://docs.rs/rtklib2-stream
[guide-library]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/library.md
[guide-convbin]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/convbin.md
[guide-str2str]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/str2str.md
[guide-gui]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/gui.md
[guide-gui-network]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/gui.md#what-leaves-your-computer
[guide-gui-start]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/gui.md#start-the-program
[guide-rnx2rtkp]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/rnx2rtkp.md
[guide-differences]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/differences.md
[guide-fixed-c-defects]: https://github.com/dark-defence/rtklib2-rust/blob/main/guide/fixed-c-defects.md
[releases]: https://github.com/dark-defence/rtklib2-rust/releases
[versions]: https://crates.io/crates/rtklib2/versions
[rcvtimeo]: https://learn.microsoft.com/en-us/windows/win32/winsock/sol-socket-socket-options

## Origin and thanks

This project is based on [RTKLIB](https://github.com/tomojitakasu/RTKLIB) by
Tomoji Takasu. The fork RTKLIB-EX comes from the RTKLIB branch `rtklib_2.4.3`
(version 2.4.3 b34). The reference of this port is the fork
[RTKLIB-EX](https://github.com/rtklibexplorer/RTKLIB), tag `v2.5.1`.

Many thanks to Tomoji Takasu for writing RTKLIB and for sharing it with the GNSS
community as open source. This project would not exist without that work.

Two C files that rtklib2 ports, the ones of the u-blox and navigation message decoders,
also name T. Suzuki: Copyright (C) 2014 by T.SUZUKI. Many thanks to T. Suzuki too.

Many thanks also to rtklibexplorer and to the contributors of RTKLIB-EX for
their work on the fork.

## License

This project is under the BSD 2-Clause License. See the file `LICENSE`.
Three files of `rtklib2-core` (`tides/solid.rs`, `tides/ocean.rs` and
`tides/constituents.rs`) are derived from software of the IERS Conventions Center and
are also under its license, see `LICENSE`.
RTKLIB and RTKLIB-EX are also distributed under the BSD 2-Clause License,
Copyright (c) 2007-2020, T. Takasu.
Two of their C files that rtklib2 ports also carry this notice:
Copyright (C) 2014 by T.SUZUKI.
