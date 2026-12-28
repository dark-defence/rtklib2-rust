# Relay and convert streams

This guide is for version 0.3.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [rnx2rtkp](rnx2rtkp.md), [GUI](gui.md),
[limits and differences](differences.md), [fixed C defects](fixed-c-defects.md).

`rtklib2 str2str` reads one input stream and writes it to up to four output streams. It
is a resident program: it runs until you stop it. Each output can relay the raw bytes or
convert UBX or RTCM 3 input to RTCM 3.

## Start

Show the help with `-h`. The program prints its version with `--version`.

```sh
rtklib2 str2str -h
rtklib2 str2str --version
```

The synopsis is `rtklib2 str2str [-in stream] [-out stream [-out stream...]] [options]`.
If you leave out `-in`, the program reads standard input. If you leave out `-out`, it
writes standard output.

## Stream kinds

| Kind | Path | Direction |
| --- | --- | --- |
| Serial | `serial://port[:brate[:bsize[:parity[:stopb[:fctr]]]]]` | input and output |
| File | `[file://]path[::T][::+start][::xspeed][::S=swap][::P=n]` | input and output |
| Standard I/O | no path | input and output |
| TCP server | `tcpsvr://:port` | input and output |
| TCP client | `tcpcli://addr:port` | input and output |
| NTRIP client (GET) | `ntrip://[user[:passwd]@]addr[:port][/mntpnt]` | input and output |
| UDP server | `udpsvr://[addr]:port` | input only |
| UDP client | `udpcli://addr:port` | output only |
| NTRIP SOURCE | `ntrips://:pw@caster[:port]/mountpoint[:STR]` | output only |
| NTRIP GET caster | `ntripc://[user:passwd@][addr][:port]/mountpoint[:srctbl]` | output only |

Default ports: 2101 for the NTRIP GET client and for the GET caster, and 80 for SOURCE.
The port of a TCP client is required, on input and on output. A GET caster serves one
mountpoint and holds up to 32 clients that are pending or authorized.

## Convert or relay

An output with the suffix `#rtcm3` converts the final input to RTCM 3. The input must be
UBX or RTCM 3. Mark the input format with the suffix `#ubx` or `#rtcm3`. An output with
no format suffix relays the raw bytes.

- `-msg list` gives the message numbers, each with an optional period in seconds, for
  the outputs that follow it. The default is `1004,1019`. Put `-msg` before the outputs
  that it should affect. Each output keeps its own list and its own station data and
  counts its own losses.
- `-sta id` sets the local station id, from 1 to 4095. The value 0 copies the remote
  station.
- `-opt text` gives receiver options to the input decoder. A conversion always turns on
  all ephemerides, so for UBX the word `-EPHALL` is allowed and redundant.
- `-a` gives antenna metadata, `-i` gives receiver metadata and `-o` gives the antenna
  delta in metres (east, north, up).
- Observation periods use the GPS time of week. Station and navigation messages are sent
  on a tick count, only after input blocks arrived. If no input arrives, no output is
  made. A station period of zero means 30 s.
- A bad received message counts as a loss and does not stop the run. If an encoder
  fails, the program keeps the valid prefix, reports the accepted and discarded input
  and the generated, written and dropped bytes, and exits with code 1 after you stop it.
- Invalid settings end the run with exit code 2 before any stream is opened.

Raw relay and conversion can run side by side on different outputs.

```sh
rtklib2 str2str -in file://input.ubx#ubx -msg 1004,1019 \
  -out file://base.rtcm3#rtcm3 -out file://raw.ubx
rtklib2 str2str -in '#ubx' -out ntripc://user:pw@127.0.0.1:2101/MOUNT:RTCM3#rtcm3
```

The first line reads a UBX file, writes a converted RTCM 3 file and a raw copy. The
second line reads UBX from standard input and serves RTCM 3 to GET clients on the local
machine. Connect the GET clients before you send UBX bytes on standard input.

## Security

- No TLS is supported. Use only a network that you trust.
- GET credentials are encoded, not encrypted. A SOURCE password is sent as plain text.
- A TCP server listens on all interfaces.
- A UDP input and a GET caster accept a numeric IPv4 address to bind. If you leave it
  out, the program binds all IPv4 interfaces. To serve only the local machine, give
  `127.0.0.1` explicitly.

## Queues and slow outputs

Each output and each log has a bounded queue. If an output is slow, live input can drop
blocks for that output, while the other outputs go on. A file input and standard input
wait for the output queues instead. UDP can still drop an expired packet. A successful
write means that the stream accepted the bytes. It does not mean that the peer
acknowledged them, and it does not prove that every original measurement survived a
conversion. A SOURCE or caster output does not replay the data that was sent before the
connection. A one-connection NTRIP client has no inactivity timeout, and a host name
lookup has no time limit.

## Stop

Stop the program with Ctrl-C in the foreground, or send SIGINT or SIGTERM to a program
in the background. SIGHUP is ignored. At stop the program works in this order.

1. It runs the commands of the stop section of the command files.
2. It writes the blocks that wait in the queues, for at most the time of `-s` (default
   10000 ms). The value 0 gives 10 seconds, and a value under 1000 ms gives 1 second. It
   checks the deadline before each block. The blocks that remain count as dropped.
3. It closes the streams.

A write that is already running can finish after the deadline, so the total stop time
has no universal limit.

## Time tag files

A file path with the option T (see the table of stream kinds) makes a time tag file next
to the data. Its numbers are little-endian. `::P=4` (the default) or `::P=8` sets the
size in bytes of each file position in the tag records. Positions are not cut to the
signed 32 bits of the C type `long`, but a four-byte record holds only the low 32 bits
of a position above 4 GiB, so use `::P=8` for a larger file. A replay must give the same
`::P` as the run that wrote the files. The start tick and the timing of threaded replay
and file swap can differ from C. Use the same time rules when you exchange replay files.

## Position and GGA

`-n msec` sets the GGA request cycle (0 turns it off; a positive value under 1000 is
raised to 1000). A positive cycle needs an explicit fixed position: `-p lat lon hgt`
(degrees and ellipsoidal height in metres) or `-px x y z` (ECEF in metres). The last
`-p` or `-px` wins. All numbers must be finite. A position also works with `-n 0` or
without `-n`. The GGA sentence goes to the input after the periodic commands. Its
altitude is above the geoid: the height of `-p` or `-px` minus the value of the built-in
geoid model, which stands in the sentence too.

```sh
rtklib2 str2str -in ntrip://127.0.0.1:2101/MOUNT -n 10000 -p 0 0 0 \
  -out file://corrections.bin
```

## File names

At start, the program checks that the input, the outputs, the logs and the time tag side
files do not name the same file. A conflict ends the run before any stream opens and
before any file is truncated. The check does not cover the names that a file swap makes
after the start, so a swap can overwrite another file of the same run. At start it also
cannot promise to find new case or Unicode aliases, Windows hard links, cross-filesystem
views and changes made by other programs. Keep the input, the outputs, the logs and the
swap paths distinct.

After the check, the program opens the input, then the outputs, then the logs. When it
opens a file output or a log file, it empties the file if the file exists, and it makes
the missing folders of the path. With the option T, it also empties an existing time tag
file `<file>.tag` next to the file and writes a new header into it. If the path has no
option T, it removes an existing file `<file>.tag` next to the file. A swap (option S)
opens its new file in the same way. If one stream cannot open, the run ends with exit
code 1. The files that were opened before that stream stay empty.

## Live positioning

The live single point and RTK sessions of the library use the navigation data of frames
that came before each epoch. See [limits and differences](differences.md) for how this
differs from the C real-time server.

## Limits

- The C options `-l`, `-t`, `-fl` and `--daemon` do not exist. The help text of the
  program is the reference for the options: run `rtklib2 str2str -h`.
- Conversion is for UBX and RTCM 3 input and RTCM 3 output only.
- An option error stops the program with exit code 2, before any stream opens.
