# Desktop program rtklib2-gui

This guide is for version 0.3.0. The guide of each release stays on the branch
`release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [rnx2rtkp](rnx2rtkp.md),
[str2str](str2str.md), [limits and differences](differences.md),
[fixed C defects](fixed-c-defects.md).

`rtklib2-gui` is a desktop program for u-blox receivers, their recordings, solution files
and KML files. It is a program, not part of the library, and it is not published on
crates.io. It runs on Linux, macOS and Windows. It needs desktop graphics, and access to a
serial port when a receiver is used. On macOS it needs macOS 11 or newer.

## Start the program

**macOS.** Open the `.dmg` file and drag **rtklib2 GUI** to **Applications**. If the name
of the file has `unsigned` in it, macOS stops the first start. Open **System Settings**,
then **Privacy & Security**, scroll down, choose **Open Anyway** and then **Open**. This is
needed once. [What Apple says](https://support.apple.com/102445).

**Windows.** Run the setup file. Windows can show "Windows protected your PC", because the
file has no signature: choose **More info**, then **Run anyway**. The program is installed
for your user only. Remove it in **Settings**, **Apps**.

**Ubuntu.** `sudo apt install ./<file>.deb` also installs the libraries that the program
needs. Remove it with `sudo apt remove rtklib2-gui`.

Before you run a file, you can compare its SHA-256 sum with the `.sha256` file beside it.

You can also use the program from the archive of your system, or build it from a source
checkout. The build needs Rust 1.95 or newer and a C compiler. On Windows on ARM64 the
program `clang` must also be on your PATH.

```sh
rtklib2-gui
cargo run --locked -p rtklib2-gui --release
```

The first line starts a program that is on your PATH. The second line builds and starts
it from a source checkout.

Names of files that follow the program name are opened at the start, for example
`rtklib2-gui run.pos`. A name that starts with `-` is not read as a file.

The program starts with two cards. **Look at files** has the button **Open files...**.
**Use a receiver** has the port list, **Connect** and **Refresh**, the same as the left
panel. The cards go away with a tab, with **Connect** or when you open a file whose name
does not end in `.ubx`.

On Linux under Wayland the task bar shows the icon of the program only when it was
installed from the `.deb` file.

## Before you connect: what the program changes in the receiver

The program can change the message outputs of the receiver without a further question.
Read this section before you choose **Connect**.

- The box **Turn on the GUI messages in RAM** in the left panel starts checked. When the
  connection opens, the program requests six message outputs on USB, in the receiver RAM:
  NAV-PVT, NAV-HPPOSLLH, NAV-DOP, NAV-SAT, NAV-SIG and MON-RF. Clear this box before you
  choose **Connect** if you do not want this change. The box cannot be changed while the
  selected receiver is connected. The two boxes hold for all receivers: a change counts
  from the next **Connect** or **Record**.
- The box **Turn on raw measurements in RAM** in the left panel starts checked. When a
  recording starts successfully, the program requests two message outputs on USB, in
  RAM: RXM-RAWX and RXM-SFRBX. Clear this box before you choose **Record** if you do not
  want this change.
- The switch **rtklib2 position** in the view **rtklib2** starts off. If you turn it on,
  also with the box **Processed** in the block **Receivers**, the program requests the same
  two raw outputs in RAM, independently of the two boxes above. If you leave it on, the
  next connection requests them again. Keep it off if you do not want this change, also
  when both boxes in the left panel are clear. The choice **Single point** or **RTK** and
  the box **Weight by signal strength** of that view send nothing to the receiver.

These requests can fail. The status bar shows the outcome of the latest request to the
selected receiver: acknowledged by the receiver, rejected by the receiver, no answer
within the time limit, or not sent with a reason. A newer status text replaces it. The
poll for MON-VER has no status text of its own. The program does not undo message settings
by itself. The receiver keeps them until it restarts or loses power. These automatic
message requests write only to the RAM layer. They do not write to the BBR layer (memory
that the backup battery of the receiver keeps) or to Flash.

Even when both boxes are clear and the switch is off, a connection sends a poll for the
version message MON-VER to the receiver. The program does not promise a passive
connection.

The view **Configuration** writes only what you choose: see
[Configuration](#configuration).

The corrections of a caster go to the receiver only while the box **Send the corrections
to the receiver** of the view [Corrections](#corrections) is on. The box starts off. The
program then writes the RTCM 3 messages of the caster to the serial port. It changes no
setting of the receiver for this. While the box is on, the program also reads one
setting, the age limit of the receiver for corrections, and repeats this every 30
seconds. The status bar does not show this read.

## What leaves your computer

- **Map pictures.** While the view **Map** is open with **Satellite pictures** (the choice
  at the start), **Streets** or **Topographic**, the program asks the map services of Esri
  for pictures, over HTTPS. The service gets the address from which you connect, the parts
  of the Earth that the map shows, and the name and version of the program. **World, built
  in** asks nobody. See [Map](#map), also for proxies.
- **Powered by Esri** on the map opens the page of Esri in your web browser.
- **An NTRIP caster** that you name in the view [Corrections](#corrections). After
  **Get the list** or **Connect** the caster gets the address from which you connect, the
  user name and the password, **without encryption**, and with **Connect** the name of
  the mountpoint. It gets the position of the receiver only while the box **Send my
  position to the caster (GGA)** is on.
- **The receiver** gets the requests and the settings that this guide names, and the
  corrections while their box is on, over its serial port.

The program opens no other network connection, and it sends no file that you open. It
writes the recordings and the RINEX files that you ask for, and no settings file of its
own.

## Connect and record

1. Under **Connection of** and the name of the receiver (at the start **Connection of
   Receiver 1**), choose its port and the baud rate (the baud rate matters for UART
   adapters only), then choose **Connect**.
2. After the connection is open, the field **File** and the button **Record** under
   **Recording** can be used. Choose a new file name. The program refuses an existing
   file and leaves it unchanged.
3. Choose **Record** to save the bytes that the program receives. Choose **Stop
   recording** to close the file.

While the receiver has a connection to a [caster](#corrections), a recording also saves
the corrections, in a file of their own beside the first one. A leading `ubx_` of the
name becomes `rtcm_` and the ending `.ubx` becomes `.rtcm3`, so
`ubx_20260101_120000.ubx` gets `rtcm_20260101_120000.rtcm3`. A name with another ending
gets `.rtcm3` behind it. The file holds every byte that came from the caster while the
recording ran. Without such bytes no file is made. An existing file stays unchanged: the
view **Corrections** then says why, and the recording of the receiver goes on.

The program proposes a file name with the date and time (UTC). With two receivers or
more, the name of the receiver stands behind them, such as
`ubx_20260101_120000_Rover.ubx`: letters and digits of ASCII, `-` and `_` of the name
stay, and each other character becomes `_`. A name with nothing but `_` left gives the
number of the receiver. A name that you typed stays as it is. The field shows the start
of a long name.

A name without a folder goes to the folder in which the program was started. When you
start it by its icon, this is your home folder.

Closing the program ends all connections and closes their recordings.

After a recording has ended, the line **Last recording** with its name and size stands
under **Recording**, with the buttons **Open**, which opens it as
[a recording](#recordings), and [**Make RINEX...**](#make-rinex-files). The line
stays after **Disconnect**, until the next recording of that receiver ends. Each receiver
has its own line.

## Several receivers

The block **Receivers** at the top of the left panel lists the receivers. The program
starts with one, **Receiver 1**, and at least one stays. **Add** makes the next one, up to
eight. It is selected, not connected, and takes the boxes **rtklib2 position** and
**Weight by signal strength** and the method (**Single point** or **RTK**) of the one that
was selected before. Click a receiver to select it; double-click it to see its track on
the map. With two receivers or more, the selected one has a filled background.

The menu **...** of a receiver renames it, shows it on the map, copies the latitude and
longitude of its newest position, moves it up or down, and removes it. **Go to** and the
double click take **Raw** when its box is on, else **Processed**, else the row **No
weight** of a [recording](#recordings); with all boxes off the view does not change.
**Rename** turns the name into a field: Enter or a click elsewhere takes the new name,
Escape keeps the old one. A name has at most 24 characters. A name that another receiver
has gets a number, such as **Rover (2)**. A connected receiver cannot be removed:
disconnect it first. The last one stays. Removing a receiver drops its tracks and its
data; its recorded files stay.

Each receiver keeps its own port, baud rate, record file and data. **Connect** and
**Record** work on the selected one. One port serves one receiver: the program refuses a
port that another receiver uses, and the list of ports shows who has it. A receiver that
lost its connection says why under its name until its next **Connect**. Each receiver has
its own fields and its own connection in the view [Corrections](#corrections), one caster
at a time. A receiver with such a connection cannot be removed: disconnect it first.

With two receivers or more, the views **Fix and sky**, **Signals**, **Dashboard**,
**Device**, **Corrections**, **Configuration**, **Messages** and **rtklib2** start with
the line **Receiver** that names the one shown and lets you choose another. The status bar
and the dialogs of **Configuration** name the receiver too. The view **Map** shows all
receivers; the view **Plots** shows solution files and [recordings](#recordings), not a
connected receiver. The map shows each receiver with its own name and at most two tracks:
**Raw**, the position that the receiver reports, and **Processed**, the position that
rtklib2 computes from its measurements. A [recording](#recordings) can have a third one,
**No weight**. **Go to receiver** and **Follow** take the selected receiver. The order of
the list is the order on the map: the first lies on top.

With two receivers or more, the head of the view **Map** has **All receivers:** with the
boxes **raw** and **processed**. They show or hide that position of every receiver that
has its rows. A box with a line stands for some on and some off; a click on it or on an
empty box turns all on, a click on a ticked box turns all off. Turning **processed** on
also starts the calculation of rtklib2 of each connected receiver where it is off, as the
box of its row does. A receiver that has rows and is not connected starts at its next
**Connect**. Turning it off only hides. Open files are not touched.

The rows calculate their distances one after another, so with many tracks a number can
follow a moment later.

The names live until the program ends.

Several receivers at the same time were tested with made-up connections only.

## Open files

The program reads solution files (`.pos`), KML files (`.kml`, `.kmz`) and recordings of a
u-blox receiver (`.ubx`). There are three ways to open them, and several files can be
open side by side:

- the button **Open files...**, on the first card, in the left panel and in the view
  **Plots**;
- files dropped on the window (not under Wayland, where the window gets no dropped file);
- names of files that follow the program name.

On Linux the button needs `xdg-desktop-portal` with a backend for your desktop, or
`zenity`. When no file comes back from the dialog, a line below the button says so.

Opening a file does not change it, and the program does not send it anywhere. It shows the
name of the file, not its folder. What a file holds says how it is read, not its name. A
file that cannot be read stays in the list with the reason, and **Remove** takes it away.
All open files together hold at most 4,000,000 points; each coordinate of a KML file
counts as one.

### Recordings

A file with a whole UBX message with a right checksum in its first 64 kB is a recording,
also when its name has another ending. A file that ends in `.ubx`, holds no such message
and is no other file that the program reads says so in its row under **Layers**.

A recording opens as an entry in the list **Receivers**, with the name of the file, and is
selected. It goes to the view **Map**; from **Map** or **Plots** the view stays. **Plots**
shows its two positions beside the solution files, as **log.ubx, raw** and **log.ubx,
processed** for a file **log.ubx**. Nothing is sent to a receiver, and nothing can be sent
from such an entry. The program reads one recording at a time and shows a bar with
**Cancel** while it does; others wait. A position without the weight (see below) waits
in the same way. Receivers and recordings together are at most eight.

The views show the recording at the moment of the [time bar](#time-bar), and at its end
while none is picked. **Configuration** shows no settings for it: a recording has no
receiver to write to. The time axis of the plots in **Dashboard** and **rtklib2** reads
**s before the shown time**. The entry has the rows **Raw** (the position that
the receiver reported) and **Processed** (the position that rtklib2 computes when the
file is read, with weight by signal strength on). A position with no point says **no
position**. Processed needs raw measurements in the recording. To have them, turn on
**raw measurements in RAM** before you record. Below the list, the block **Recording**
shows the first and last time (GPS time), the size, the number of positions, **Make
RINEX...** and **Close**. Close takes the entry away; the file stays.

A recording is computed by single point; its view **rtklib2** shows no choice of the
method. To compute RTK from a recording and the file of its corrections, convert both files
with `rtklib2 convbin`, compute with [`rtklib2 rnx2rtkp`](rnx2rtkp.md) and open the `.pos`
file in the program. Give `rnx2rtkp` the base position with `-r`: without it, the mean of
single point solutions of the base is used, and its error shifts all positions. An RTCM 3
log holds no full date: give its start time with `-tr`, see [Time](convbin.md#time).

The position of **Processed** is computed with the weight by signal strength (see [Single
point](#single-point)). **Compute without weight**
in the block **Recording** computes it again from the same file without that weight. The
first track stays. While this runs, the row **No weight** shows how far it is and
**Cancel**. Then the row has its own mark, box and distance, like the two others, and the
track is on the map and in the view **Plots**, as **log.ubx, no weight**. Its menu has
**Remove**, which brings the button back. The views of the entry, also **rtklib2** and the
moment of the time bar, show the run with the weight; at a moment the track without it has
its mark on the map as the others have. The button is there when **Processed** has a
position. The file must be as it was when the recording was opened.

To show a moment, the program reads the file again from a place before it, so the file
must stay as it was. When it was changed or removed, the block **Recording** says so and
the views keep the last moment; open the file again. A file that another program still
writes shows its end only.

When the time in a file jumps, the program shows the longest stretch and says how many
epochs it left out. A file without a time of a week cannot be shown; it can still be made
into RINEX files.

### Solution files

The program reads the `.pos` solution files that rtklib2 and RTKLIB write. It does not
read files of NMEA sentences (`rtklib2 rnx2rtkp -n`). Lines that cannot be read are
counted and named; the other lines are used. A file of time marks that have no position
says so.

A file of east, north and up values from a base station has a place on the map only when
the file names the base station; its plots work without it. A height above the geoid is
used as if it were a height above the ellipsoid, and the row says so.

### KML files

A KML or KMZ file shows on the view **Map**. It has no plots. Shown are places, lines and
areas, with the colours and line widths of the file, the names of places, folders, and
tracks. In a KMZ file the first file that ends in `.kml` is read; further ones are counted.

The program does not show heights (the map is flat), pictures of icons, descriptions, the
names of lines and areas, and times of a `TimeSpan` or `TimeStamp`. It counts network
links, overlays, models and other things that it leaves out, and names them below the
file. It opens no address that a file names and loads nothing for it. A shape with bad
coordinates is left out and counted. Coordinates with no blanks between the places are
read three numbers at a time, as one place each, and the program says so. A track without
usable times is shown as a line. Some letters of some scripts show as boxes, because the
font of the program lacks them.

A track with a time at every place is drawn as the tracks of a receiver and of a solution
file are: with a mark and a colour of the program, not the colour of the file. Shape and
colour tell the tracks apart, and you can change them in the menu of its row. The line
breaks where a time step is longer than 5.5 times the one before. The parts of a
`MultiTrack` are one track, so a stop between two parts that is not that long is drawn as a
line, although KML wants none there. A track has the solution type **other**: the file says
nothing of it. The first 20 tracks of a file are shown in this way, and further ones as
lines, which the program says.

A border of an area is straight in longitude and latitude, and a line is the shortest way
between its points. A file may hold at most 64 MB of text, 1,000,000 coordinates and 64
levels of elements.

The shapes lie on the ground map. When that map comes from a map service, the service sees
the place of your file too: see [Map](#map).

## Make RINEX files

The button **Make RINEX...** turns a recording into RINEX files. It stands at **Last
recording** of a receiver and in the block **Recording** of a recording that you
opened. It opens the window **Make RINEX files**:

- **Version** 3.04 or 2.11;
- the boxes **Signal strength** and **Doppler**, both on at first. The weight by signal
  strength needs the signal strength;
- the names of the files, and which of them are there already. The button that starts the
  work then says how many files it replaces.

The files stand in the folder of the recording, with its name and the endings `.obs`,
`.nav` and `.sbs`. Version 2.11 has also `.gnav`, `.hnav`, `.qnav`, `.lnav`, `.cnav` and
`.inav`. A file that would have the name of the recording gets `_` at its end. A file with
no data is not made, and an old file of that name then stays. The recording stays as it is.

While the files are made, the program stays usable, and the other buttons **Make
RINEX...** are grey. The work writes files that end in `.part-` and a number, and gives
them their names when all of them are complete. **Cancel**, an error and the end of the
program remove the part files and leave the old files as they are. One case is different:
when a complete file cannot get its name, files before it in the list can be new already,
and the window names them. A part file can stay after a crash; you can delete it. At the
end the window lists the files with their counts and the first and last time of the
observations.

The files are those of this command, run in the folder of the recording (with `-v 2.11`
for that version):

```sh
rtklib2 convbin -od -os -oi name.ubx
```

The command writes neither Doppler nor signal strength without `-od` and `-os`, which
are the two boxes. A time span, a choice of systems and the other options need
[the command](convbin.md). The recording must hold raw measurements (RXM-RAWX): see
**Turn on raw measurements in RAM** above. A recording with no measurements makes no file.

## Layers

The left panel lists the two positions of each receiver under it (a recording can have a
third, see below), in the block **Receivers**, and the open files under **Layers**. The
row of a solution file has a box that shows or hides the file on the map and in the view
**Plots**, its mark and colour, the kinds of its solutions and a menu to change its look,
to move it, to go to its track or to remove it. A double click on the row goes to its
track. A solution file is added with the first mark and colour that no other row has, and
after six rows grey.

- **Raw** is the position that the receiver reports (it needs both NAV-PVT and
  NAV-HPPOSLLH). These are not the raw measurements.
- **Processed** is the position that rtklib2 computes from the measurements of the
  receiver.

Each of these rows has the mark and the colour of its track, its name and, at the
right, a distance or words that stand in its place (see below). The distance says that 95%
of the points are at most this far from the mean place of the track, in the horizontal
plane. It says how much the points spread. It is not an error against a known place. Point
at one of these rows to read the number of points, the times and the solution types. For a
file with a place on the map, the distance shows when you point at its row. While
**Compare** is on, the number is another one, see [Compare tracks](#compare-tracks).

A recording can have the third row **No weight**, see [Recordings](#recordings).

The box of a row shows or hides the track on the map. The box **Processed** also starts the
calculation of rtklib2: it does what the switch **rtklib2 position** of the view **rtklib2**
does, and so turns on raw measurements in the RAM of the receiver. Unticking it only hides
the track: the calculation goes on. While the calculation is off, the row says **off** and
the map does not show the track. A click before **Connect** starts the calculation at the
next connection.

The rows are there from **Connect**, before the first position. A double click on a row
goes to its track. The menu of such a row goes to the track while it is shown, copies the
latitude and longitude of its newest point to the clipboard, changes its colour and mark,
and moves it up or down within its receiver. The first track lies on top. After a copy the
status bar says for 5 seconds whose position was copied, then the status of the selected
receiver again.

The line over the two rows has the name of the receiver and, at the right, where the
position that the receiver reports stands. A position is in one of these states; when
several fit, the first one counts:

| State | Means |
| --- | --- |
| **off** | the calculation of rtklib2 is off |
| **stopped** | the calculation has stopped; the view **rtklib2** says why |
| **not connected** | no port is open |
| **no fix** | the receiver says that it has no fix |
| **waiting** | no position since **Connect**, or since the calculation started again |
| **no solution** | the newest epoch of rtklib2, not older than 3 seconds, has no solution. Before the first solution only RTK says so: too few satellites with orbits are common to the receiver and the base |
| **no data for 12 s** | the newest position is older than 3 seconds; from two minutes on in whole minutes |
| **base point** | the receiver is in base mode, see below |
| **live** | new positions come |

For a base point the line over the rows says **live**: the row **Raw** and the name on the
map say **base point**.

The row **Processed** says its own state in place of its distance when it is not **live**
and differs from the line over the rows.

When the row **Raw** says **base point**, the receiver is in base mode. It holds a fixed
point, which was entered or found by its own survey, and computes only the time. The mark
stands still because this position is not measured. The row then shows no distance. With
**Compare** on it has the number of the comparison, and its second line says **base point,
stored in the receiver, not measured**. The view **rtklib2** compares its solution with
this point.

**Processed** has no position at first. rtklib2 takes the orbits of the satellites from
their signals after each start, not from the memory of the receiver. This can take about a
minute. With RTK orbits can also come from the base, and **Processed** can also wait for
base data or for the position of the base. While the row says **waiting**, it usually
names what is missing. The map shows only **Raw** until the first solution.

**Connect** starts new tracks of the receiver; open files stay. The tracks stay after a
disconnect until the next **Connect**. Each new run of **rtklib2 position** starts a new
track of rtklib2, and so does a change between **Single point** and **RTK** or of the box
**Weight by signal strength**. A track keeps
the newest 1,000,000 points, almost 28 hours at 10 points a second. All tracks of the
receivers together keep at most 4,000,000 points: with more than four tracks each keeps
an equal part, for example 250,000 with 16 tracks. When a track comes, the others lose
their oldest points at once, also those of a receiver that is not connected any more.

A KML file has a box for the whole file and a menu to go to it, to move it or to remove it.
Below stand rows with a box each: one for each folder, or for places, routes and areas when
the file has one group, and one for each track. A row starts off when the file hides it.
A double click on a row goes to its shapes or its track while they are shown. A file shows
at most 30 rows of folders and 20 rows of tracks; one more row stands for the rest, with
one box. The shapes have the colours of the file, and the colour of the program where it
names none. The row of a track with times also has a mark, a colour and a menu to go to it
and to change them; its mark and colour are the first ones that no other row has, and after
six rows grey.

## Views

The views are **Map**, **Plots**, **Fix and sky**, **Signals**, **Dashboard**, **Device**,
**Corrections**, **Configuration**, **Messages** and **rtklib2**. After the cards of the
start, **Connect** shows **Fix and sky**, and opening a solution file shows **Plots**
unless **Map** is shown. Opening a file whose name ends in `.kml` or `.kmz` shows **Map**.

- **Fix and sky**, **Signals**, **Dashboard**, **Device** and **Messages** show what the
  receiver sends.
- **Configuration** shows the settings of the receiver with plain names and changes them.
- **rtklib2** shows a live position that the library computes from the raw messages,
  single point or RTK, next to the NAV-PVT solution of the receiver. It compares the two.

Most live values and plots turn grey when their newest data is more than 3 seconds old.
With a recording, the views show the moment of the time bar.

### Fix and sky

**Fix** is a table of the newest position of the receiver: fix type, carrier solution, its
flags for a good fix (**gnssFixOK**) and for corrections used (**diffSoln**), satellites
used, latitude and longitude in degrees, the heights above the ellipsoid and above mean
sea level and the accuracy estimates **hAcc** and **vAcc** in metres, the DOP values, UTC
time and whether it is fully resolved, ground speed in m/s and km/h, and heading in
degrees. **Sky view** shows the satellites with north up: the centre is straight overhead,
the outer ring is the horizon and the inner rings are 30 and 60 degrees of elevation. A
filled dot is a satellite that the receiver uses, an open ring one that it does not use;
the colour is the system. Point at a dot for elevation, azimuth, C/N0 in dB-Hz and
quality. A click chooses the satellite, also in **Signals** and on the map; a second click
ends that.

### Signals

The chart has one bar for each signal: C/N0 in dB-Hz in the colour of the system, pale
when the pseudorange of the signal is not used. A click on a bar or a table row chooses
the satellite. Table columns:

| Column | Meaning |
| --- | --- |
| Sat, Signal, freqId | Satellite, observation code, frequency channel field of the receiver (used by GLONASS) |
| C/N0 (dB-Hz), Quality | Signal strength and tracking state |
| Health, prRes (m) | Health of the signal, pseudorange residual in metres |
| Used (pr/cr/do) | Pseudorange, carrier phase and Doppler used in the solution |
| Corrections | Corrections used for pseudorange, carrier phase and Doppler |
| Corr. source, Iono model, Smoothed | Where corrections come from, ionosphere model, pseudorange smoothed |

### Dashboard

Four plots over the last 10 minutes: satellites used, mean C/N0 of the used signals
(dB-Hz), horizontal and vertical accuracy (m) and PDOP. **Horizontal position** draws each
position as a point, east and north in metres from a reference: **first fix** is the first
position of the connection or recording, **window mean** is the mean of the points shown.
Below it are the number of points **n** and, for east, north and up, the mean and the
standard deviation in metres.

### Device

**Version** lists the software, hardware and extension texts of the receiver. **RF** has a
column for each RF block, with band, jamming state, antenna status and power, noise per
ms, AGC count (0 to 8191), CW suppression (0 none, 255 strong), the offsets and magnitudes
of I and Q, and the POST status word in hex. The receiver gives the jamming state only
when its interference monitor is on.

### Messages

The first line counts bytes, frames, skipped bytes, bad checksums, frames that claim to be
too long, and events that the program dropped because it could not keep up. The table has
one row for each message type: class and id in hex, name, count, rate per second over the
last 5 seconds and the time since the last one in seconds.

### Corrections

This view takes corrections (RTCM 3) from an NTRIP caster for the selected receiver. It
shows what comes in, and it can send it to the receiver. A recording has no receiver to
correct.

The view **rtklib2** can use the same data for its own [RTK](#rtk) position. The box **Send
the corrections to the receiver** need not be on for this.

Fill **Caster** (the name or address of the server), **Port** (2101 at the start),
**User** and **Password** (the password is shown masked). **Get the list** reads the
mountpoints of the caster. The list shows the mountpoint, format, systems and country of
each, its **Distance** from the receiver, and whether it **Wants position**. With a
position of the receiver the nearest stand first and those without a place last; without
one the order is that of the caster. Point at a row for its further texts. A click on a
row takes its **Mountpoint** and sets the box for the position as the row says; you can
change both. You can also type the mountpoint. **Connect** asks for it, **Disconnect**
ends the connection or the reading of the list. The fields cannot change in the meantime.

A mark and words tell the state:

| Words | Meaning |
| --- | --- |
| **Not connected** | No connection |
| **Connecting...** | The request is under way |
| **Connected** | Data came in the last 3 seconds |
| **Connected, waiting for data** | The caster took the request and no data came yet |
| **Connected, no new data** | No data for 3 seconds. A dead network can stay like this: **Disconnect** and connect again |
| **Ended:** and a reason | The connection ended. The values stay as they were |

The boxes:

- **Send my position to the caster (GGA)** sends the position of the receiver every 10
  seconds. Nothing is sent while the receiver has no fix.
- **Send the corrections to the receiver** starts off. Only RTCM 3 messages with a good
  checksum go to the receiver. The line below counts messages that are sent, that are
  waiting and that were left out. When the serial port is too slow, the oldest waiting
  messages are left out. A warning comes below when the age limit of the receiver for
  corrections, `CFG-NAVSPG-CONSTR_DGNSSTO`, is 0 seconds: the receiver then takes the
  messages and does not use them. The program never changes this setting. Disconnect and
  set it with another program, such as u-center, for example to 60 seconds. There is no
  warning when the receiver refuses to tell the limit or does not answer. The program
  asks again when you switch the box off and on, and after a new connection.

Below them stand the file of the corrections (see
[Connect and record](#connect-and-record)), the bytes, bad checksums and skipped bytes,
and the pictures and tables:

- **Data rate (5 s)**: bytes per second over the last 5 seconds. A break of less than
  5 seconds is only a dip here.
- **Messages over time**: one row for each message number and a tick where a message
  came (messages less than 0.1 s apart can share one), so a single lost message shows as
  a hole in the short range. Numbers beyond the rows of the picture are counted in the
  table only.
- A table of the message numbers with count, rate and time since the last one.
- **Base station**: station id, place, height above the ellipsoid, distance to the
  receiver, antenna and receiver, as far as the station sends them.
- **Satellites from the base**: the satellites in the newest observations of the base,
  by system. A filled mark is a satellite that the receiver has a signal of too, an
  outline one that only the base has. The program needs the time of your computer to
  read them: with a wrong clock this part can be empty or wrong.

**Show the last** chooses 2 or 10 minutes for the two pictures.

Limits: NTRIP 1.0 only, without encryption and without a proxy. The program does not
connect again by itself; a caster can block an address after repeated failed attempts.
Each receiver has one connection at a time. The fields are not saved. They are kept in
memory until the program ends.

## Map

The view **Map** shows the Earth as a globe. Drag to turn it. North is always up, so a drag
stops at the poles. Use the wheel or a pinch to zoom at the pointer. The view goes from
the whole Earth to a width of half a metre.

| Button | Key | Does |
| --- | --- | --- |
| **Go to receiver** | F | shows the position of the selected receiver, at most 500 m wide: its newest one, or with a moment (see **Time bar**) that of its large mark; **Raw** when its box is on, else **Processed** |
| **Follow** | | stays with that position while it moves |
| **Show all** | A | shows all tracks and all files |
| **Satellites** | | shows the Earth and all satellites of the receiver |
| **Whole Earth** | | zooms out until the whole globe is visible |
| **Back** | Backspace | returns to the view before a jump, up to 10 jumps back |
| **+**, **-** | + (or =), - | zooms in or out by 2 |
| | arrow keys | turns the globe by one eighth of the view |
| **Compare** | | shows how far the tracks are from each other, see **Compare tracks** |

The keys work in the view **Map** while no field or menu takes the keyboard and no Ctrl, Cmd
or Alt is held. A double click near the large mark of a track goes to that position;
elsewhere on the globe it zooms in by 2.

**Follow** moves the map only when the receiver leaves the middle of the view. A zoom keeps
it on and then goes around the receiver. A drag, an arrow key, **Show all**,
**Whole Earth**, **Back**, **Go to** of a row and a double click on the other mark end it.

**Ground map** at the bottom of the left panel chooses what lies under the tracks:

- **Satellite pictures**, with the boxes **Names and borders** and **Roads** for what
  lies on them. This is the choice at the start, with names and borders.
- **Streets**.
- **Topographic**.
- **World, built in**.

The first three come from the map services of Esri over the internet. The program asks
for their pictures only while the view **Map** is open. **The map service sees which
place you look at.** The program keeps the pictures it used last in memory only and
writes none of them to disk. The line at the bottom right names the sources of the
pictures; click the names to read the whole texts. **Powered by Esri** opens the page of
Esri. rtklib2 does not check where a picture lies: it is drawn where the service says.

When the environment names a proxy, all requests go through it: `ALL_PROXY` comes first,
then `HTTPS_PROXY`, then `HTTP_PROXY`, and `NO_PROXY` names the hosts that need none. The
proxy can be of the kind `http`, `https`, `socks4`, `socks4a`, `socks5` or `socks5h`.
With `socks4` and `socks5` this computer looks up the name of the map service, with the
others the proxy does. If the text of the proxy cannot be read, the program asks for no
picture. It does not read the proxy settings of the operating system.

**World, built in** is part of the program, sends no request and needs no internet. It
shows land, lakes, rivers and large cities, and no country borders, and is made from
Natural Earth, which is in the public domain. It is also shown while the service gives no
answer; a line at the top then says why.

Close to the ground there may be no closer picture. A grid in metres then takes its
place, as it does for the built-in map below a width of about 100 km. The scale bar is
true in the middle of the view.

Each receiver and each file is a thing on the map with a name: the name of the receiver,
or of the file; a KML file of one place differs, see below. The newest position of a
receiver carries the name, and its state in words when it is not **live**: **Receiver 1,
no fix**. When the newest points of **Raw** and **Processed** are far apart on the screen,
each has its own name, **Receiver 1, raw** and **Receiver 1, processed**. The track **No
weight** of a recording has its own name, such as **log.ubx, no weight**, when no other
name of the recording stands for its place. From far, where
the tracks of a thing are too small to see, a ring with the name stands at its place.
Things that are near each other share one ring, which lists up to four names, or three and
**+ n more** for the rest. The selected receiver comes first. Names do not cover each
other, the scale bar or the line of the sources. A name that has no room beside its point
moves up or down, with a thin line to the point. When there is no room at all, the name is
left out; the left panel still lists it.

The shapes of a KML file lie under the tracks: areas, then lines, then places. Its tracks
with times lie with the tracks of solution files. The first file of the list lies on top,
and of places on one spot the upper one is shown. The name of a place stands right or left
of its dot, and is left out when there is no room. A file that shows as a ring has no
names of places. A file that is one place never shows as a ring: its dot carries the name
of the place, or the name of the file when the place has none. The same holds when the
list leaves one place of a file ticked. When a view holds more than the program draws, a
line at the top says **Zoom in to see all lines and areas.**

The base station of the [corrections](#corrections) of a receiver is a triangle named
**Base of** and the name of the receiver. A dashed line goes from the receiver to it, and
the name gives the distance. The box **Base station** under the receiver in the left panel
takes the mark and the line off the map; it starts on. Both are left out while the
satellites are drawn.

The tracks of the left panel lie on the map. When the view opens for the first time with a
track or a KML file, it goes there. **Show all** goes there again. Points that fall
together on the screen share one mark, and a single far point always keeps its own. A line
joins the points of a way. A track that stays in one place, or has very many points in
view, gets no line. Very many marks are drawn as small squares. On a track of the receiver
the newest point is larger. It keeps its colour while the position is **live** or a **base
point**, and it is grey in every other state. The newest point of a recording keeps its
colour too. All points are drawn on the ellipsoid, without their height. Distances in the
left panel use the full position. Move the pointer over the globe to read its latitude and
longitude.

The list **Colour** above the map chooses what the colours of the tracks tell. **by
track**, the choice at the start, gives each track its own colour. **by solution type**
gives each point the colour of its type: fix, float, corrected, single or other. The line
between the points turns thin and grey, the shape of a mark still tells the track, and a
legend at the lower left names the colours of the types that the shown tracks have. Very
many marks are drawn as small squares, which do not tell the track. Where several points
of one track share a mark, it shows the type that comes first in the order other, single,
corrected, float, fix, and marks of those types lie on top. So a short bad stretch does
not disappear in a long good track. The marks of the left panel keep the colours of the
tracks, and the shapes of KML files keep their own colours. A track with times of a KML
file has the type **other**. While the satellites are drawn, the tracks have no marks and
there is no legend.

## Compare tracks

**Compare** above the map shows a card at its top right with the distance of each shown
track from one of them, the reference. **Distances between tracks, not errors: the
reference can be wrong too. Own estimate: what each solution says of itself.** With the
[known point](#known-point) as reference, the note says that the distances are to the point
that you gave and that the program does not check that point.

**Relative to** chooses the reference among the shown tracks, or the [known
point](#known-point). At the start it is the first
shown solution file, else the first shown track. Your choice holds while that track is
shown, and comes back with it. **East**, **North**, **Up** and **Horizontal** are the
track minus the reference, in metres, in the local frame at the reference. **Up** says
**none** when the heights of the two are not of one kind, or one kind is not known, as for
a track of a KML file. **Type** is the solution type of the position.

**Own estimate** comes from the standard deviations that the solution gives. The ellipse
holds 95% of the positions when these deviations are right and the errors follow a normal
distribution. **Reported** is a number of the receiver, which names no share. Nothing is
tested against a known place.

A row compares two epochs of one moment. The moment is that of the time bar (see **Time
bar**), and without one the newest moment that the tracks have in common, or with a
selected recording its end. When a track is slower, the row is of the last moment that
both have. While the time stands, it says how old that is, such as **slow.pos, 0.3 s
before**. So the numbers can differ from the place of its large mark. A row says **no
position at this moment** when its track has none, and **no common moment** when both have
a position but none of the same moment. When the reference has none, the card says so and
gives no distances.

**Ellipses** draws the own estimate around each large mark, dashed for a reported radius.
An estimate that is too small to see under the mark is not drawn; the number stands in the
card. **Lines: this moment** draws a line from the reference to each other track between
the two positions that are compared; **Lines: every N s** draws these and, thinner, lines
for every whole multiple of N seconds of GPS time, over the whole time of the reference,
between the two positions that a row would compare then. N is shown in the list: it is at
least the usual time between two positions of the reference, and it grows when the view is
farther away, so that the lines do not run together. It also grows with the length of the
reference and with the number of tracks, as there are at most 500 moments of one track and
5,000 lines in all. A line longer than half of the smaller side of the map is not drawn,
and the line of the moment stays. **Lines: off** draws none. On a narrow map the card has
the columns **Horizontal**, **Up** and **Type**; move the pointer over a row for East,
North and the own estimate, and over **Metres** for the notes. While the satellites are
drawn there is no card.

While the comparison is on, each shown track also has a number in its row in the left
panel, and a note under the list says what it is: 95% of the horizontal distances of the
track to the reference, over the whole of both at the moments that both have. So it stays
while the time stands at a moment. The row of the reference says **reference**, and a
track with no epoch at a time of the reference says **no pair**. Move the pointer
over a row for the number of moments, the mean East, North and Up, the root mean square
and the longest time between the two epochs of a moment. A track that still grows gets a
new number after some seconds; the old one stays until then. A track that is not shown has
no number.

### Known point

A known point is a place that you know, such as a survey mark. With it the card measures
the distances of the tracks from it. **Known point...** in the card opens its window, and so
does the same button of the view **Plots**.

There are three ways to give the point:

- Type **Latitude (deg)**, **Longitude (deg)** and **Height (m)**, the height above the
  ellipsoid, and press **Use**. The height can stay empty, and then there is no **Up**.
  **Use** is off while a field is wrong, and a line says which.
- **Pick on the map**, then click the map. A click within 12 points of the dot of a place of a
  KML file takes the place and its name. Elsewhere the point is where you clicked, and it
  can be metres off. A picked point has no height. **Esc** stops the pick, and so does
  another view. While the satellites are drawn there is no pick.
- **Base station of a file...** takes the base station that the header of a solution file
  names. That is the place of the base station, not of the rover.

**Use**, a pick and a base station make the point the reference of the card.

**The program does not check the point and does not change reference frames. The point and
the tracks must have the same frame and the same antenna point, or every distance is off by
that much.** The point stands on the map as a ring with a cross and its name. The program
keeps it in memory only: it is gone when the program ends, and it is written into no file.

With the point as **Relative to**, the card has a row for every track, also for one track
alone, and each row is of the large mark of its track. **Up** says **none** when the point
has no height, or the heights of the track are not above the ellipsoid. **Lines: this
moment** draws a line from the point to each mark; there are no lines at every N seconds.
The number in the row of the left panel is 95% of the horizontal distances of all
positions of the track that have a time, from the point. **Remove** takes the point away,
and the reference of the card is again the one of the start.

## Satellites

**Satellites** above the map shows the Earth from far away, with every satellite from
which the selected receiver has a signal. With orbit data the satellites stand at their
real distance; the scale is the same for the Earth and for them. They move with the time
of the receiver, some kilometres in each second, so on the map the motion is slow.

The line from the receiver to a satellite is its signal. It is thin for a weak signal and
thick for a strong one, and dashed when the receiver does not use the satellite. A satellite
behind the Earth is not drawn; the status bar counts it.

When **rtklib2** calculates, the program takes the place of a satellite from the orbit
data in its signal. Without orbit data, and while it waits for them, it uses the direction
that the receiver reports and a mean distance. The direction is then right to about one
degree, and the distance can be wrong by some hundred kilometres, for some satellites by
some thousand.

**paths, 1 hour** shows where each satellite was during the past hour as a line, and where
it will be during the next hour as dots. A path is there only for the time for which the
program has valid orbit data, so some are short or missing. While the view is too near to
the Earth to show satellites, the buttons **signal lines** and **paths, 1 hour** are off.

Point at a satellite to read its signal and direction. Click it for more, and to mark it
in the views **Fix and sky** and **Signals** too. Click it again, or beside the
satellites, to end that.

The box **Satellites** in the left panel shows or hides them. The numbers beside it, such
as **24 of 26**, are the satellites that the receiver uses and all from which it has a
signal.

While the time bar stands at a moment, the satellites, their lines, their paths and the
card are those of that moment, and the lines start where the receiver was then. When it
had no position at that moment, its last one before counts. For a live receiver the
program keeps the satellites of the last 24 hours, one list each 10 seconds: the signal is
that of the last list, and a satellite without orbit data stands still until the next one.
In a time without data the satellites are grey and stand still. Before the first data
there are none. A new connection starts with an empty list.

## Time bar

The bar under the views **Map** and **Plots** picks one moment for all that they show: the
receivers, the recordings, the solution files and the tracks of KML files that have times.
It is there when the shown layers have two or more moments. **<** and **>** go to the
epoch before and after; the slider goes to the epoch that is nearest to the place of the
pointer, and the left and right arrow keys step while the slider has the keyboard. A long
empty time between two layers is drawn short, so that layers of different days stay usable.
The line under the slider shows the worst solution type of each moment of the top shown
solution file, or of the selected receiver when no file is shown; point at it to read its
name. The time at the right is in GPS time, with the date when the layers lie on more than
one day.

**Play** goes through the epochs, and **Pause** stops it. The list beside it gives the
speed: 1x, 10x, 60x or 600x of the time of the clock, 10x at the start. **Play** starts at
the moment. It starts at the beginning when there is no moment, when the moment is the
end, or when it lies outside what the bar goes over. At the end it stops: with a live
track or the satellites of a live receiver the map shows the newest data again, else the
last epoch stays. A long empty time that the slider draws short is jumped over. The slider
and the steps work while it plays, and it goes on from there. The pointer over a plot does
not move the moment while it plays; a click does. It pauses when you leave the views that
hold the bar: **Map** and **Plots**, and the views of a selected recording (see below).

In the views **Map** and **Plots** the key Space plays and pauses, and `,` and `.` step to
the epoch before and after. The keys work while no field, button or menu has the keyboard,
the window that makes RINEX files and the window **Known point** are closed and no Ctrl, Cmd
or Alt is held.

On the map, point at a mark of a track to read its name, time and solution type, and click
it to pick its moment. A double click zooms or goes to a mark as without the bar, and
keeps the moment. While the satellites are drawn, a click is for them.

With a moment, the map draws a large mark with a name for each shown track: at its epoch
of that moment, by the rule of the tab **Difference**, else at its last epoch before it,
as long as that is less than one usual step of the track old. So the mark of a track with
one epoch a second stays beside a track with ten. When the time stands, such a mark is
hollow and its name says how old it is, for example `0.3 s before`; while **Play** runs it
looks like the others. In a gap, before its start and one step after its end a track has
no large mark. Receivers go on receiving, and when a live track or the satellites of a
live receiver are shown, a line at the top says that the map does not show the newest
data. **Live** goes back to the newest data. While a recording is selected there is no
**Live**: select the live receiver to have it again. The views of a receiver
(**Fix and sky**, **Signals** and the others) show the newest data of a live receiver. The
satellites on the map are those of the moment, see **Satellites**.

While a recording is selected, the bar goes over the epochs of that recording alone, also
when its rows are off, and it stands under every view of it: **Fix and sky**, **Signals**,
**Dashboard**, **Device**, **Configuration**, **Messages** and **rtklib2** too. There the
keys of the bar work as well. These views and the satellites of the map show the recording
at the moment: the values, counts and states as they were then, and the plots over time up
to there. A new moment can take a short while, and the views keep the one before until it
is there. A recording is not live, so **Play** stops at its last epoch. The times are GPS
time. A recording of one epoch has no bar of its own.

| What is shown | What the time bar does |
| --- | --- |
| A live receiver, no moment picked | No moment: the newest data, the slider stands at its end |
| You move the slider, step, play or click in a plot or on a mark | That epoch for all, live tracks show the past too |
| Solution files only, no moment picked | No moment: the slider stands at its end, no large marks |
| A live receiver and solution files | The slider goes over all of them |
| A recording is selected | The slider goes from its first epoch to its last one |

## Plots

The view **Plots**, tab **Position**, shows the east, north and up of each solution file,
and of each position of a recording, against time. Times are in GPS time. Drag a plot or
use the wheel to move along and to zoom the time axis; the three plots move together. A
double click shows the whole time again and keeps the moment of before.

Above the plots each shown file has a strip: for each moment on screen the worst kind of
solution (other, single, corrected, float, fix, in this order). So one bad epoch among many
good ones stays visible. A gap in time stays empty. With more than 12 files, the first 12
have a strip.

The list **Relative to** says from where the positions are measured. A value is a distance
from that reference.

- **mean of each file**, the choice at the start: each file about its own mean.
- **mean**, **first point** or **last point of reference file**: the same place for all
  files. With two files or more, the list **Reference file** picks the file; the first
  shown one is the choice at the start.
- **straight line of reference file**: a least squares line over time through its points,
  all with the same weight. The reference moves with time.
- **base station of reference file**: the base station that its header names.
- **known point**: the [known point](#known-point) of the program. The button **Known
  point...** opens its window. Without a height of the point there is no Up.

The program does not change reference frames. It takes the positions as the files give
them.

Where only one of the file and the reference has heights above the geoid, there is no Up;
east and north can then move by up to 2 cm for each km from the reference. A file of east,
north and up values that names no base station has no known place: it shows only about
itself. A line under the plots says which file lacks what.

The list **Colour** colours the points **by file** or **by solution type**, with a grey line
below them.

The ground plot at the right shows east and north of the times on screen, with a cross at
the reference. Its grid step stands in its upper left corner. At the start it shows 99.5 %
of the distances of the whole files; a double click shows all, and the number of points
outside stands below it. With colours by solution type, the marks of a file lie on each
other in the order other, single, corrected, float, fix, the fixed ones on top; a file
higher in the list lies over those below it.

The table counts each whole file, not only the times on screen:

| Row | Value |
| --- | --- |
| Epochs | the solution lines of the file that have a place |
| Share of fix | the epochs with a fixed solution, in percent of all |
| Mean E, N, U | the mean offset from the reference |
| Std E, N, U | the spread about the mean, with the divisor n - 1 |
| RMS E, N, U | the root of the mean square about the reference, with the divisor n |
| Horizontal 95% | 95 of 100 epochs are no farther from the reference on the ground |

In a narrow window the ground plot and the table stand below the plots, and the view
scrolls. The wheel over a plot zooms time, so scroll with the bar at the right.

### Difference

The tab **Difference** shows the first file minus the second one. Pick the two files in
the lists **First** and **Second**; **Swap** changes their order. Three plots show east,
north and up, the ground plot and a table stand beside them. The table counts the pairs of
epochs; its other rows, from **Mean E** on, are those of the tab **Position**, for the
difference.

The files are compared at the same moment only: two epochs belong together when they are
at most 0.5 s apart, and at most half of the usual time step of either file. No value is
made between two epochs. A line below the plots says how many moments both files have and
the largest time distance among them.

East, north and up are taken at the place of the second file. Two files of positions from a
base station are subtracted as they stand: both must then have the same base station, and
the files do not name it. One file of each kind has no common place.

The list **Relative to** says what is subtracted:

- **none**, the choice at the start: first minus second, as above.
- **mean of each file**: the first file about the mean of all its points, minus the second
  one about its own mean. This is the difference of the two lines of the tab **Position**
  with the same choice. A constant offset between the files does not show. It needs no
  common place, so every form of file works, with Up.

The choice is one of this tab only; the tab **Position** has its own list.

### Satellites and ratio

The tab **Satellites, ratio** shows the number of satellites, the age of the differential
data and the ratio of the fix of each shown file. A value that a file does not have gives
no line.

### Cursor

Point at a time plot to set the cursor. It stands at the epoch that is nearest to the
pointer, so in a gap of all files it stands at the edge of the gap. A pointer that rests
leaves the cursor where a step or **Play** put it. All plots of a tab show the line. A
file that has an epoch of that moment, by the rule of **Difference**, has its value at the
top right of each plot and a mark on its line and in the ground plot, where the tab has
one. A file without such an epoch has neither: beside a file of 10
epochs a second, a file of one epoch a second has a value at one of ten places. In the tab
**Difference** the value is the difference, at the moments that both files have, and the
pointer goes to the epochs of its two files only. The time, and the type of solution of
each shown file that has an epoch of that moment, stand below the plots. The cursor stays
when the pointer leaves, also when you change the tab. A click keeps the moment for the
view **Map** too; without a click it holds in the plots only, see **Time bar**.

## Configuration

In the view **Configuration** you choose what the program writes to the receiver. **?**
opens the long text of a setting, its value in each memory of the receiver and its u-blox
name. When you open the view after a connect, it reads the settings by itself; **Read
again** reads them once more. A setting that the receiver does not have shows **not in
this receiver**; the program finds these by reading again in smaller parts. In the details
of a setting that is not part of the first card, **Use the factory value** sets the value
that the receiver has from the factory, as a change that **Write** then sends.

**Search a setting** looks in the names, the help lines and the u-blox names; Escape
clears it. The line at the bottom says how many changes wait, or how many settings are
lost at power off. **Show** lists only the changed settings, or else only the lost ones,
and **Show all** brings back the others.

A change does nothing until you press **Write**. The list **Keep** says how long the
receiver keeps the values:

- **Until power off** writes RAM only.
- **With backup battery** writes RAM and BBR.
- **For good** writes RAM, BBR and Flash. If the receiver does not show its BBR values,
  it writes RAM and Flash, and the dialog says so.

The list is back on **Until power off** when a write went to the receiver, and when you
change to another receiver. **Cancel** keeps your choice. The program asks for a
confirmation before it writes for good, and before it changes a setting of the first card
or a correction message, also until power off.

**Keep for good...** beside the line of the lost settings writes their values of now as
**For good** does, after a dialog that lists them. The same button in the details of a
setting does this for one setting. The messages to this computer are not part of it: the
program switches them on at each Connect. On a base, a list that holds the receiver type
or another setting of its card also takes the point or the survey that the receiver uses
now, so that the receiver does not start as a base without its point.

The menu **Restart and reset** restarts the receiver or deletes the kept settings; each
entry opens a confirmation dialog. **Back to factory settings...** lists what would be
deleted. You choose the settings kept for good, those of the backup battery, or both.
Only settings that the receiver holds in that memory are deleted. When a memory cannot be
read, its box is off, and switching it on deletes all settings of the view there. A
setting that a memory with its box off also holds keeps that value, and its line says so.
The stored base point stays in the receiver, unless you switch on **Delete the stored base
point too**; that box is off each time the dialog opens. Deleted settings cannot be brought
back. The change acts after a restart. If the receiver gives no data after **Restart**,
also after a new connection, take its USB cable out and put it back.

In the ready programs of 0.1.0 and 0.1.1, this view shows the layer values of four rows
below wrong headers: `CFG-RATE-MEAS`, `CFG-RATE-NAV`, `CFG-NAVSPG-INFIL_MINELEV` and
`CFG-NAVSPG-INFIL_MINCNO`. Since version 0.2.0 they stand below the right headers.

### Rover and base

The first card of the view says what the receiver is. A **Rover** moves and finds its
position. A **Base** stands still at one point and helps rovers with corrections. A click
on the other button is a change like any other: nothing is written before **Write**, and
**Undo** takes it back. A dialog lists old and new values before a change of the card is
written, also until power off. A receiver that cannot work as a base has no buttons.

For a base you choose where its point comes from:

- **Measure the point**: the receiver finds the point by itself (survey-in). The survey
  ends when the shortest time has passed and the accuracy is reached. After each start
  the receiver measures again and gets a slightly different point.
- **Known point**: you enter the coordinates of the antenna and their accuracy, as
  latitude, longitude and height or as X, Y, Z. Use this for a base that stays. When the
  receiver holds no point, these fields are empty and each of them needs its number.

**Send corrections on USB** turns on the six messages that a rover needs. A change to
Base turns them on when all six are off, and the dialog says so. The corrections go out
on the USB port only. Another program must bring them to the rover.
**Corrections for rovers** lists the six messages one by one. A choice between **Measure
the point** and **Known point** changes only the type of the base: what you set by hand
stays.

**Write** on a base with **With backup battery** or **For good** also writes the point, or
the settings of the survey, into each chosen memory that is a base after this write, or
whose receiver type cannot be read, when it is not known to hold them. A memory that
stays a rover gets neither, unless you changed a number of them: then it gets all of them,
so that no memory holds a part of a point. The dialog says when the point or the survey is
written. When it says that the receiver is a rover after a restart, the point is kept but
the type of the base is kept until power off only.

A change to Rover sets the time mode off. It also sets **Kind of movement** to general
use if it was "Not moving". The stored base point stays in the receiver, and a change back
to Base uses it again. The card of a rover shows no coordinates. The card of a base shows
them: think of this before you share a picture of the window.

**Take the position of now** stands in the card of a base. It fills the fields of a known
point with the position that the receiver reports, and the accuracy with its estimate. It
writes nothing: **Write** and **Undo** work as for typed numbers. From **Measure the
point** it also chooses **Known point**, so a finished survey becomes a point that stays.
The button is off, with the reason beside it, when the receiver has no 3D fix, when no
position came in the last 3 seconds, and when the receiver works with a known point
already. A single position is some metres off: the best source is an RTK result. When a
typed point is more than 50 m from the position of now, a warning says so. A receiver that
works with a known point reports that point, so there is no warning then.

While the receiver measures its point, the card shows the time that has passed and the
accuracy that is reached. The survey goes on until both limits are met, and the card says
which one is open. When the survey is done, the card says so. A limit of 0 that the
receiver holds already gets a warning, and other settings can still be written. To show
the progress, the program turns the message UBX-NAV-SVIN on, in RAM only, while the card
of **Measure the point** is shown, and off again after that. A receiver that had it on
before keeps it on. It stays on in RAM when the connection ends while the card is shown,
until power off.

When the USB port is set to send no corrections, the card says so and can switch them on.

## The live position of rtklib2

The view **rtklib2** keeps a bounded navigation history for each satellite. If required
history is missing, if the storage is full and nothing can be removed safely, or if the
live input is invalid, the calculation stops and the view shows the reason. The receiver
connection and the recording go on.

To start a new calculation run, turn the switch **rtklib2 position** off and then on. Turning
it on requests the raw USB outputs in RAM again. An ordinary positioning error is not a
stop.

The plot **rtklib2 minus receiver** shows the last 10 minutes of the difference between the
two solutions of the same epoch, in metres: **H** is the horizontal distance, **U** is the
height of rtklib2 minus the height of the receiver. The title gives the newest values.

### Single point

Single point uses only the measurements of this receiver.

The box **Weight by signal strength** gives weak signals less weight. It adds a term to the
part of the variance of a pseudorange that depends on the elevation, before the ratio of
code to phase errors is applied. The term is 0.01 m at a signal strength (C/N0) of 52 dB-Hz
and above, and ten times larger for each 20 dB-Hz less. It leaves no satellite out. The
standard deviations that the view shows get larger. The box is on when the program starts.
The option behind it, `stats-errsnr`, is off by default in RTKLIB-EX and in the library:
switch the box off for that default.
A change of the box during a run starts a new run: the track and the counts start again,
and the navigation data stays. The difference plot goes on. A vertical line marks the
change: solid with the label **weight on**, dashed with the label **weight off**. The
points after it come from the new run. Turning **rtklib2 position** off and on starts the
plot again. The line below the boxes names the active weight.

### RTK

Choose **RTK** to compute the position relative to a base station. You need raw measurements
of the receiver and a connection in the view [Corrections](#corrections). The receiver
itself can be in any mode, and the corrections need not go to it.

The base has to send its observations and its position (message 1005 or 1006). The view says
what is missing.

A solution is **fix** or **float**. With too few carrier phases it is **corrected**: code
measurements only. The row **ratio** shows how clear the choice of the whole numbers of
cycles is; a fix needs 3.0. With a base far away the solution can stay float. A fix
can be wrong too.

The row **base** shows the age of the base data, the number of satellites and the distance.
Base data older than 30 seconds are not used: then there is no solution.

The position is in the reference frame of the position that the base sends. The receiver can
use another one without corrections. The two can differ, and the program does not convert
them.

The program uses the default options of the library: kinematic, GPS, GLONASS, Galileo and
BeiDou, two frequencies, elevation mask 15 degrees. They cannot be changed in the window.

A change between **Single point** and **RTK** starts a new run. The orbits of the satellites
are collected again, which can take about a minute. The difference plot goes on, and a
vertical line marks the change, with the label **RTK** or **single point**. A new connection
to a caster starts the filter again.

## Hardware scope

The hardware tests, the receiver and the systems are named in the section Programs of
the [README](../README.md#programs). The program makes no claim for other receivers or
other systems.
