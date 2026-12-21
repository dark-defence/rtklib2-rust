# Convert receiver logs to RINEX

This guide is for version 0.1.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [str2str](str2str.md), [GUI](gui.md),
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
The name can be a pattern with wildcards. Put a pattern in quotes, so that your shell
does not expand it.

## Inputs

- UBX logs from u-blox receivers (`-r ubx`). The decoder reads the messages RXM-RAWX,
  RXM-RAW, RXM-SFRBX, RXM-SFRB, NAV-SOL, NAV-TIMEGPS and TIM-TM2.
- RTCM 3 logs (`-r rtcm3`).

Without `-r`, the format comes from the file extension: `.ubx` for UBX and `.rtcm3` for
RTCM 3. With a pattern, the first file in byte order gives the format. Another format is
an error.

## Outputs

The program writes up to nine files. If you name no output file, it uses the input name
with these endings: `.obs`, `.nav`, `.gnav`, `.hnav`, `.qnav`, `.lnav`, `.cnav`, `.inav`
and `.sbs`. A file with no record is removed at the end.

| Option | Output |
| --- | --- |
| `-o file` | RINEX observation file |
| `-n file` | RINEX navigation file |
| `-g file` | RINEX GLONASS navigation file |
| `-h file` | RINEX HNAV file |
| `-q file` | RINEX QNAV file |
| `-l file` | RINEX LNAV file |
| `-b file` | RINEX CNAV file |
| `-i file` | RINEX INAV file |
| `-s file` | SBAS message file |

Use `-d dir` for the output folder (the folder of the input by default). Use `-c staid`
to name the files by the RINEX name convention with that station id.

RINEX versions: use `-v` with 2.10, 2.11, 2.12, 3.00, 3.01, 3.02, 3.03, 3.04 or 3.05.
The default is 3.04. Another number is an option error. What the writer produces depends
on the constellation and the file kind: a RINEX 2 navigation file holds GPS, GLONASS and
SBAS records, and Galileo records from 2.12, while its QZSS, BeiDou and NavIC navigation
files stay empty.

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

- SBAS: the program writes SBAS type 9 broadcast messages. It decodes no SBAS correction
  message.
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

- A wildcard keeps every match. Matches are sorted by bytes on every system. Entries
  that are not regular files are skipped. A file name that is not UTF-8 is an error.
- Before any data is written, the program checks that no output is the same file as an
  input or as another output. The check also sees case and Unicode aliases on file
  systems that have them. A conflict ends the run with exit code 1, and no existing file
  is truncated.
- To make the check, the program can create absent output files in advance and the
  missing parent folders of the output paths. If the run ends because of a conflict, it
  removes only the files and the empty folders that it made itself. A crash can leave
  such files and folders. Limits of the check: existing Windows hard links,
  cross-filesystem views and changes made by another program at the same time.
- An output that holds no record is removed by the name of the file that was written.
  The input is never removed.
- A write error stops the run with exit code 1.
- An option error stops the run with exit code 2, before any file is read or written.

## Examples

```sh
rtklib2 convbin -r ubx -v 3.04 -od -os rover.ubx
rtklib2 convbin -r ubx -o rover.obs -n rover.nav -s rover.sbs rover.ubx
rtklib2 convbin -r ubx -y S -d out 'logs/*.ubx'
```

The first line converts one log into `rover.obs`, `rover.nav` and the other files that
hold records, with Doppler and SNR. The second names three outputs. The third converts
all matching logs, excludes SBAS satellites and writes into the folder `out`.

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
