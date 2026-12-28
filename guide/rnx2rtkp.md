# Compute positions from RINEX files

This guide is for version 0.3.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [str2str](str2str.md),
[GUI](gui.md), [limits and differences](differences.md),
[fixed C defects](fixed-c-defects.md).

`rtklib2 rnx2rtkp` reads RINEX observation and navigation files and writes a `.pos` file
with the positions of a receiver (the rover), as the program `rnx2rtkp` of RTKLIB-EX
does.

## Start

```sh
rtklib2 rnx2rtkp --help
```

The synopsis is `rtklib2 rnx2rtkp [option ...] file file [...]`. Four calls that work:

```sh
# Single point positions of one receiver
rtklib2 rnx2rtkp -p 0 -o rover.pos rover.obs nav.nav

# Positions relative to a base station with a known position (ECEF, m)
rtklib2 rnx2rtkp -p 2 -i -r X Y Z -o out.pos rover.obs base.obs nav.nav

# Positions relative to a base station; the base position is the mean of its
# single point solutions
rtklib2 rnx2rtkp -o out.pos rover.obs base.obs nav.nav

# Two rovers in one call: east.pos and west.pos
rtklib2 rnx2rtkp --rover "east west" -o %r.pos %r.obs base.obs nav.nav
```

The defaults are those of RTKLIB-EX. A relative run without options is kinematic, takes
the base position as the mean of the single point solutions of the base, and searches the
integer ambiguities with `fix-and-hold`, GLONASS on.

## Inputs

- The first observation file holds the rover data. A relative run needs a second one with
  the data of the base station. A third observation file is an error.
- At least one navigation file.
- Other input files of the program `rnx2rtkp` are refused: SP3 and clock files, code bias
  files, SBAS message logs, RTCM 3 logs, and packed files (`.gz`, `.Z`, `.zip`, `.tar`,
  Hatanaka). Unpack a file first.
- All files are used, in any number.
- A name may hold `*` and key words, see [Names](#names).
- A missing or unreadable file is an error (for names over a time span see
  [Names](#names)), and so are no rover epoch in the time span, no base epoch there in a
  relative run, and navigation files with no record. No output is made then. Navigation
  files are read whole: records of another time are no error, and the epochs they do not
  fit have no solution.
- Both receivers are in memory for the whole run. One receiver of a station with all
  systems takes about 60 MB for a day at 30 s and about 1.8 GB for a day at 1 Hz (from
  the layout of the data types, not measured).

## Options

An option that is given twice counts with its last value. A value that cannot be read as
a whole is an error.

| Option | Meaning [default] |
| --- | --- |
| `-k file` | Option file; the other options change what it says |
| `--rover list` | Rover names for `%r`, blanks between them: `"0759 3040"` [none] |
| `--base list` | Base station names for `%b`, blanks between them [none] |
| `-o file` | Output file [standard output] |
| `-ts y/m/d h:m:s` | Start time, GPST |
| `-te y/m/d h:m:s` | End time, GPST. A date with no day is the last day of the month |
| `-ti tint` | Time step (s) [each epoch] |
| `-p mode` | 0 single, 1 DGPS, 2 kinematic, 3 static, 4 static start, 6 fixed, as number or word [2] |
| `-m mask` | Elevation mask (deg) [15] |
| `-sys G,R,E,J,C,I` | Systems [G,R,E,C] |
| `-f freq` | Frequencies of the relative modes: 1 L1, 2 L1+L2, 3 L1+L2+L5, 4 with L6 [2] |
| `-v thres` | Threshold of the integer ambiguity check, 0 off [3.0] |
| `-b` | Backward run |
| `-c` | Combined run: forward and backward, one result |
| `-i` | Instantaneous integer ambiguity search |
| `-h` | Fix and hold integer ambiguity search [on] |
| `-bl len std` | Baseline length and its deviation (m) |
| `-r x y z` | Base position, ECEF (m); it sets the rover position of the mode fixed too |
| `-l lat lon hgt` | As `-r`, latitude and longitude (deg), height (m) |
| `-e` | ECEF positions |
| `-a` | East, north, up from the base station (relative runs) |
| `-n` | NMEA sentences in place of solution lines ([NMEA output](#nmea-output)) |
| `-g` | Degrees, minutes, seconds |
| `-t` | Time as date and time of day [week and seconds] |
| `-u` | Time in UTC [GPST] |
| `-d col` | Decimals of the time [3] |
| `-s sep` | Field separator [blank] |
| `-y level` | Solution status file, needs `-o`: 0 or below off, 1 states, 2 and more also the satellites (`out-outstat`) [0] |

## Names

- `*` in the file name part of an input stands for any text; the program takes the files of
  such a name itself, on every system (quote the name for a shell). They are used in the
  order of the bytes of their names, so `B.obs` comes before `a.obs`. A pattern that
  matches no file is an error. A `*` in a folder name is not expanded.
- Input names and `-o` may hold `%r` (rover), `%b` (base station) and key words of time:
  `%Y` year, `%y` two digits of it, `%m` month, `%d` day, `%h` hour, `%M` minute, `%S`
  second, `%n` day of the year, `%W` GPS week, `%D` day of the GPS week (0 to 6, 0 is
  Sunday), `%H` hour as a letter from `a`, `%t` quarter of an hour, `%ha`, `%hb` and
  `%hc` hour in steps of 3, 6 and 12.
- Key words of time need `-ts`. With `-ts` and `-te` an input name gives the files of the
  whole span (a name with `brdc` two more hours); `-o` takes the time of the start. A file
  of such a span that is not there is left out and named; when none is there, the run ends
  with an error. A run without `-o` that fails does not name the files that were left out.
- `--rover` and `--base` give one run for each rover of each base station, the base
  stations first. A name given twice is an error, and so is `%r` or `%b` with no name, also
  in `-o`: RTKLIB-EX writes a file with the key word in its name then. A list of several
  names that no input takes is an error.
- Two stations that would write one file are an error before any run: put `%r` or `%b`
  into `-o`, before its extension. `out.%r` is refused, because the events file is named
  from `-o` without the extension, `out_events.pos` for each rover.
- One name gives at most 100,000 names over a span, and one call at most 100,000 runs.
- The program has no option for sessions of a given length, as `rnx2rtkp` has none. Sessions
  are in the library; there the epoch on the border of two sessions has one line in a file
  of both.

## Base position

A relative run takes the base position from `-r` or `-l`. Without them it comes from
`ant2-postype` of an option file:

| `ant2-postype` | Base position |
| --- | --- |
| `llh`, `xyz` | `ant2-pos1` to `ant2-pos3` |
| `single` (default without `-k`) | Mean of the single point solutions of the base; its error shifts all positions of the rover |
| `posfile` | The station position file of `file-staposfile`: a list of lines `latitude longitude height name`, or a SINEX file. The name is the marker name of the base file, else the first 4 characters of its file name |
| `rinexhead` | The header of the base file; the antenna height of the header is not added |

With `-k`, an option file without the key `ant2-postype` has `llh`.

`rtcm` is refused. The line `ref pos` of the output shows the position that was used.

## Modes `dgps` and `fixed`

`-p 1` (`pos1-posmode` `dgps`) uses the code measurements only; its solutions have the
status DGPS (Q=4).

`-p 6` (`fixed`) takes the position of the rover as known. Each solution line shows that
position; the filter estimates the other values, such as the ambiguities and the
atmosphere, and the status file holds them. A fixed solution (Q=1) can differ from it by a
very small amount. The rover position comes from `ant1-postype` of an option file:

| `ant1-postype` | Rover position |
| --- | --- |
| `llh`, `xyz` | `ant1-pos1` to `ant1-pos3` |
| `single` | Mean of the single point solutions of the rover |
| `posfile` | The station position file of `file-staposfile`, with the marker name of the rover file, else the first 4 characters of its file name |
| `rinexhead` | The header of the rover file; the antenna height of the header is not added |

`rtcm` is refused. A run with no rover position ends with an error and writes no output.
`-r` and `-l` give one position to both receivers, so the baseline is zero: for two
receivers, give both positions in an option file.

## Option file

`-k` reads an option file of RTKLIB (`.conf`). Notes of the reader, for example an unknown
key, go to standard error as `<file>: <note>` and the run goes on. A note never holds the
value of an unknown key. Keys that the file does not have keep their RTKLIB-EX defaults.
Values that this version cannot do are listed as `option not supported: key=value` and
the run ends before any data is read. The list is in the
[library guide](library.md#option-values-that-are-not-supported).

`pos1-soltype` takes `forward`, `backward`, `combined` and `combined-nophasereset`. With
`combined-nophasereset` the filter of the forward pass goes on in the backward pass; no
command line option gives it.

With `out-solstatic` `single` a run in the mode static or static start writes one solution
line: the last solution, in the order of the run, whose quality is as good as that of the
one before or better. Its time is that of the first epoch that the relative step took up,
also when that epoch has no solution; a backward run gives the time of the solution. The
end line then reads `solutions: 1 of <n> epochs`. Time marks give the same lines as in a
run without this value. The other modes take no note of it.

## Antennas

An option file can name the antennas: `ant1-anttype` and `ant2-anttype`, a name or `*`
for the type and delta of the observation header, `file-rcvantfile` (ANTEX or NGS), the
deltas `ant1-antdele`, `-antdeln`, `-antdelu` and those of `ant2`, and `pos1-posopt2` for
the phase center variation. A relative run applies them; a single point run does not. A
type with no entry in the file is named on standard error, and the delta alone is used.

## Tides

A relative run can move rover and base by their tides. The positions of the output stay
those of the marks without tides. A single point run applies no tide.

- `pos1-tidecorr` of an option file is a number, 0 by default: 1 the solid earth tide,
  2 ocean loading, 4 the pole tide. Add the numbers of the tides that you want: 7 is all.
- `file-eopfile` names ERP files (version 2) with the pole and UT1-UTC. The name may hold
  `*` and key words of time, which are those of the start of the run. A file whose last
  extension has neither `.erp` nor `.ERP` is not read. The files are used in the order of
  their names; the first one that cannot be read ends the list.
- `file-blqfile` names one BLQ file with the ocean loading values. The values of a receiver
  are those of the station that has the name of the marker (`MARKER NAME`) of its
  observation header. The name counts up to the first blank and 16 characters, without
  case.
- The files are read only for a relative run with a tide, and `file-blqfile` only with the
  number 2 in `pos1-tidecorr`.
- What the files do not give is named on standard error, after the name of the output, and
  the run goes on without it: an ERP file that cannot be read; no ERP data at all, then
  UT1-UTC is 0 and there is no pole tide; a run more than 1 day outside the dates of the ERP data; and
  for each of rover and base an empty `file-blqfile`, a file that cannot be read or a
  marker with no values.

## Output

- With `-o`, the program writes that file. It makes missing folders of the path. It
  replaces an existing file, but only after the inputs and the base position are known.
- Without `-o`, the same text goes to standard output and no file is made.
- An output that names an input, an option file or a data file that the options name is
  refused, also when the name is written another way. No byte of it changes. On Windows a
  hard link to an input is not seen as the same file.
- The header of the file is as RTKLIB-EX writes it; the program line is
  `rtklib2 <version>`. With `out-outopt` `on` in an option file it has the lines of the
  processing options, with the names and deltas of the antennas that the run uses.
- Without `-o` the names must give one run.
- Each run writes its own files. An error of one output, for example a rover with no data
  or a base with no position, is a line `<output>: <error>`; the other outputs are done and
  the exit code is 1. A file of an earlier call at that name stays, and the line says so:
  `; the file of an earlier call stays`. Only a stop ends the call.
- When the rover data has time marks (epoch flag 5) in the time span, the program writes a
  second file, the events file, with one line for each mark: the position at the time of
  the mark, or `Q=0, Time mark is not valid`. Its name is that of `-o` with the last
  extension cut and `_events.pos` added: `-o out.pos` gives `out_events.pos`. It has the
  header and the form of the solution file and follows the same rules for inputs. A run that
  is not stopped then ends with the line `time marks: <n>` on standard error. Without `-o`
  no events file is made, and none when the output is there and is no regular file, for
  example `/dev/null` or a named pipe. A run without time marks leaves an events file of an
  earlier run as it is and says so. After a stop the file has the marks whose next epoch
  the run took up; after a stop of a combined run it has the header only.
- With `-y 1` or `out-outstat` `state` the program also writes the solution status file:
  the states of each epoch that has a solution. With `-y 2` or `residual` it also has one
  line for each satellite and frequency. Its name is that of `-o` plus `.stat`:
  `-o out.pos` gives `out.pos.stat`. It replaces an old one and follows the same rules for
  inputs. `-y` stands over `out-outstat`; 0 writes no status file and leaves an old one.
  Without `-o` a level above 0 is an error. The status file is made also when `-o` is no
  regular file, for example beside a named pipe or a link to a device. For `-o /dev/null`
  its name is `/dev/null.stat`; without the right to write in `/dev` the run ends with an
  error. A combined run writes the lines of the forward pass and then those of the
  backward pass.

## NMEA output

`-n` (`out-solformat` `nmea`) writes NMEA 0183 sentences in place of solution lines.

- Each epoch gives three sentences: RMC, GGA and GST. There is no header. Times are UTC and
  positions latitude and longitude. The command writes no GSA and GSV; the library does
  (see [NMEA output](library.md#nmea-output)).
- `out-nmeaintv1` of an option file is the interval of the sentences (s): 0 writes every
  epoch, a positive number the epochs at a multiple of it, a number below 0 none.
  `out-maxsolstd` leaves out epochs with a larger deviation.
- `out-nmeaintv2` is the interval of the GSA and GSV sentences. The command writes
  neither, so it changes nothing there. A GSA sentence names at most 12 satellites.
- The events file holds the three sentences of each time mark that has a position, also at a
  time that is not a multiple of the interval, and the line of words of a mark without one.
  A positive interval leaves no mark out.
- The speed of RMC is the horizontal speed. Below 1 m/s the course is that of the last
  faster epoch of the file. The mode letter is `A` for a single point, `D` for a DGPS, `F`
  for a float and `R` for a fixed RTK solution.
- The RMS field of GST is always 0.000 and the HDOP field of GGA always 1.0, as in
  RTKLIB-EX. The angle of GST is the direction of the longer axis of the error ellipse,
  from north. In the mode `fixed` the position is given: the axes print as 0.0001 and the
  angle says nothing.

## Exit codes and stop

| Code | Meaning |
| --- | --- |
| 0 | The run is done, also when no epoch has a solution; or help or version |
| 1 | An error of the options, the files or the run, or a stopped run |
| 2 | A wrong command line; no file was opened |

All messages go to standard error. At the end of a run one line says
`solutions: <n> of <m> epochs`. With several runs there is such a line for each output,
after its name: `east.pos: solutions: <n> of <m> epochs`.

`SIGINT` (Ctrl-C) and `SIGTERM` stop a run once its inputs are read: the solutions of the
epochs before the stop are written, the last line is `stopped: <n> of <m> epochs` and the
exit code is 1. A combined run that is stopped has no solution line, only the header; it
solves each epoch twice, so `<m>` is twice the count of rover epochs. The status file holds
the epochs that were solved before the stop, also in a combined run, whose solution file
has only the header then. Until the inputs of one run are read, the signal ends the
program and nothing is written. While a later run reads its inputs, the call ends after the
reading, and the files of that run are not made or changed.

## Examples

```sh
rtklib2 rnx2rtkp -k run.conf -o out.pos rover.obs base.obs nav.nav
rtklib2 rnx2rtkp -p 0 -sys G -ts 2005/4/2 0:10:00 -te 2005/4/2 0:20:00 -t rover.obs nav.nav
rtklib2 rnx2rtkp -p 3 -i -a -l 35.13 139.62 75.8 -o out.pos rover.obs base.obs nav.nav
rtklib2 rnx2rtkp -p 0 -o out.pos "rover*.obs" nav.nav
rtklib2 rnx2rtkp -ts 2005/4/2 0:00:00 -te 2005/4/2 6:00:00 --rover "0759 3040" \
    -o %r_%Y%n.pos "%r%n%H.%yo" base.obs nav.nav
```

## Limits

This version refuses, each with a message:

- the modes `movingbase` and PPP (`-p 5`, `7` to `9`);
- the other values of the [list of option values that are not
  supported](library.md#option-values-that-are-not-supported), for example precise
  ephemerides.

A single point run is always forward, so `-b` and `-c` change nothing there, as in
RTKLIB-EX.

It does not have the trace file (`-x`).
