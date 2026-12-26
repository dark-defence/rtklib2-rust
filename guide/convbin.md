# Convert receiver logs to RINEX

This guide is for version 0.2.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [str2str](str2str.md), [rnx2rtkp](rnx2rtkp.md), [GUI](gui.md),
[limits and differences](differences.md), [fixed C defects](fixed-c-defects.md).

`rtklib2 convbin` converts a receiver raw data log to RINEX files and an SBAS message
log. It does not open a receiver. It reads files only.

## Start

Show the help with `--help`. The short option `-h` is the help only when it is the last
argument and has no value. With a value, `-h` names the HNAV output file (see the table
of outputs below).

```sh
rtklib2 convbin --help
```

The synopsis is `rtklib2 convbin [option ...] file`. The program accepts one input name.
The file name part of it can hold the wildcard `*`. Other signs, such as `?`, and a `*`
in a folder name are plain text. Put a pattern in quotes, so that your shell does not
expand it.

## Inputs

- UBX logs from u-blox receivers (`-r ubx`). The decoder reads the messages RXM-RAWX,
  RXM-RAW, RXM-SFRBX, RXM-SFRB, NAV-SOL, NAV-TIMEGPS and TIM-TM2.
- RTCM 3 logs (`-r rtcm3`).

Without `-r`, the format comes from the file extension: `.ubx` for UBX and `.rtcm3` for
RTCM 3. With a pattern, the first file in byte order gives the format. Another format is
an error.

## Outputs

The [desktop program](gui.md#make-rinex-files) makes the files of
`rtklib2 convbin -od -os -oi` with a button.

The program writes up to nine files. With a RINEX 3 version (the default), the
navigation records of all systems go to the `-n` file. The files `-g`, `-h`, `-q`, `-l`,
`-b` and `-i` are RINEX 2 files. If you name no output file and give no `-c`, the
program uses the input name with the endings `.obs`, `.nav` and `.sbs`, and for a RINEX
2 version also `.gnav`, `.hnav`, `.qnav`, `.lnav`, `.cnav` and `.inav`. If you name an
output file and give no `-c`, only the named files are written.

The program replaces existing output files without a question, also under the default
and `-c` names. At the end of a successful run it also removes most outputs that got no
record. So an old file can be lost even when nothing is written in its place. With a
RINEX 2 version, the default and `-c` names cover all nine files. To keep old files,
give new names, or use `-d` with an empty folder. On Windows, write the paths with `\`
when you use `-d`.

| Option | Output |
| --- | --- |
| `-o file` | RINEX observation file |
| `-n file` | RINEX navigation file (GPS in RINEX 2, all systems in RINEX 3) |
| `-g file` | RINEX 2 GLONASS navigation file |
| `-h file` | RINEX 2 SBAS navigation file |
| `-q file` | RINEX 2 QZSS navigation file |
| `-l file` | RINEX 2 Galileo navigation file (from 2.12) |
| `-b file` | RINEX 2 BeiDou navigation file |
| `-i file` | RINEX 2 NavIC navigation file |
| `-s file` | SBAS message file |

Use `-d dir` for the output folder (the folder of the input by default). Use `-c staid`
to name the files by the RINEX name convention with that station id.

RINEX versions: use `-v` with 2.10, 2.11, 2.12, 3.00, 3.01, 3.02, 3.03, 3.04 or 3.05.
The default is 3.04. Another number is an option error. RINEX 2 has one navigation file
for each system: GPS, GLONASS, SBAS, and Galileo from 2.12. It writes nothing to the
QZSS, BeiDou and NavIC files, nor to the Galileo file before 2.12.

Other useful options:

- `-od` adds Doppler and `-os` adds the signal strength (SNR) to the observation file.
- `-f n` gives the number of frequencies. `-ti` sets the interval and `-tt` the epoch
  tolerance.
- `-mask` and `-nomask` choose signals. `-x` excludes a satellite and `-y` excludes
  systems (`G`, `R`, `E`, `J`, `S`, `C`, `I`).
- `-hc`, `-hm`, `-hn`, `-ht`, `-ho`, `-hr`, `-ha`, `-hp` and `-hd` set header lines.
- `--glofcn` gives GLONASS frequency numbers.

## How it works: two passes

Pass 1 scans the inputs and collects the values for the headers. Pass 2 writes the
observation file, the navigation files, the SBAS message log and the time marks. For
this reason the headers are written once, with the final values.

- SBAS: the SBAS message log gets each SBAS message that passes the time screen and has
  a valid satellite number, unless `-x` excludes that satellite. Only type 9 messages
  give SBAS records in the navigation file, and only when `-y` does not exclude SBAS. No
  correction message is decoded.
- UBX time marks: a TIM-TM2 time mark becomes an event record in the observation file.
  With `-sortsats` the mark of the last TIM-TM2 message stays in the record.
- `-halfc` applies the half-cycle correction. A signal that the receiver sent with no
  phase keeps a blank phase, and no half-cycle value is made for it.
- `-sortsats` sorts the observations by satellite index.

## Time

The time screen uses `-ts`, `-te` and `-span`. An RTCM 3 log has no full date, so the
program needs a reference time. It takes the first usable source of this list.

1. `-tr`
2. `-ts`
3. `-te`
4. a usable time tag file of the first input
5. the UTC modification time of the first input file (the first one in byte order)

Time tags use whole seconds. If no source is usable, the program stops with an error
that asks for `-tr`. A copied log can have a new modification time, so a copied archive
can need `-tr`.

```sh
rtklib2 convbin -r rtcm3 -tr 2025/01/01 00:00:00 -d out base.rtcm3
```

## Receiver options

`-ro` passes options to the decoder. For UBX the only option is `-MULTICODE`. For RTCM 3
the options are `-STA=n`, `-EPHALL`, `-GALINAV`, `-GALFNAV`, `-INVPRR` and the code
selection options `-GLss`, `-RLss`, `-ELss`, `-JLss`, `-SLss`, `-CLss` and `-ILss`. A
word that the decoder does not know is an option error. `-INVPRR` changes the sign of
the MSM7 rate. `-RT_INP` is refused.

## File rules

- The program matches every input name against the names in its folder, also a name with
  no `*`. Matching ignores ASCII case and skips names that start with a dot. So a file
  whose name starts with a dot is never an input, and on a file system that tells case
  apart, `rover.ubx` also takes `ROVER.ubx`. All matches are the inputs of one
  conversion with one set of output files. The default output names come from the input
  name with each `*` replaced by `0`. Matches are sorted by bytes on every system.
  Entries that are not regular files are skipped. A file name that is not UTF-8 is an
  error.
- Before any data is written, the program checks that no output is the same file as an
  input or as another output. The check also sees case and Unicode aliases on file
  systems that have them. A conflict ends the run with exit code 1, and no existing file
  is truncated.
- To make the check, the program can create absent output files in advance and the
  missing parent folders of the output paths. If the run ends because of a conflict, it
  removes only the files and the empty folders that it made itself. A crash can leave
  such files and folders. Limits of the check: existing Windows hard links,
  cross-filesystem views and changes made by another program at the same time.
- An output that got no record is removed by the name of the file that was written. It
  can stay, empty or with only a header, when the RINEX version or the options leave out
  data that the log has. The input is never removed.
- A write error stops the run with exit code 1.
- An existing output loses its old content when the program opens it. A run that fails
  after that can leave outputs empty or partly written.
- An option error stops the run with exit code 2, before any file is read or written.

## Examples

```sh
rtklib2 convbin -r ubx -v 3.04 -od -os rover.ubx
rtklib2 convbin -r ubx -o rover.obs -n rover.nav -s rover.sbs rover.ubx
rtklib2 convbin -r ubx -y S -d out 'logs/*.ubx'
```

The first line converts one log into `rover.obs`, `rover.nav` and the other files that
hold records, with Doppler and SNR. The second names three outputs. The third reads all
matching logs as one input, excludes SBAS satellites and writes one set of files into
the folder `out`: `out/0.obs`, `out/0.nav` and `out/0.sbs` when they hold records.

## Limits

- No RINEX 4 output. No RTCM 2 and no receiver format other than UBX and RTCM 3.
- RINEX observation files that use BeiDou or NavIC time are refused by the library
  reader. See [limits and differences](differences.md).
- The writer has no phase-shift input, and it leaves the signal strength digits blank.
  Its navigation files have no time-system correction and no leap-second header lines.
- The status lines of the C program (`scanning:` lines and running counts) are not
  printed.
- The help text of the program and its messages are the reference for the options. Run
  `rtklib2 convbin --help` for the options of your build.
