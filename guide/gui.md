# Desktop program rtklib2-gui

This guide describes the source on this branch. The guide of each release stays on the
branch `release/<version>` of the repository.

Pages: [library](library.md), [convbin](convbin.md), [str2str](str2str.md),
[limits and differences](differences.md), [fixed C defects](fixed-c-defects.md).

`rtklib2-gui` is a desktop program for u-blox receivers. It is a program, not part of
the library, and it is not published on crates.io. It runs on Linux, macOS and Windows.
It needs desktop graphics and access to a serial port.

## Start the program

Use the program from the archive of your system, or build it from a source checkout. The
build needs Rust 1.95 or newer and a C compiler. On Windows on ARM64 the program `clang`
must also be on your PATH.

```sh
rtklib2-gui
cargo run --locked -p rtklib2-gui --release
```

The first line starts a program that is on your PATH. The second line builds and starts
it from a source checkout.

## Before you connect: what the program changes in the receiver

The program can change the message outputs of the receiver without a further question.
Read this section before you choose **Connect**.

- The box **Turn on the GUI messages in RAM** in the left panel starts checked. When the
  connection opens, the program requests six message outputs on USB, in the receiver
  RAM: NAV-PVT, NAV-HPPOSLLH, NAV-DOP, NAV-SAT, NAV-SIG and MON-RF. Clear this box
  before you choose **Connect** if you do not want this change. The box cannot be
  changed while the program is connected.
- The box **Turn on raw measurements in RAM** in the left panel starts checked. When a
  recording starts successfully, the program requests two message outputs on USB, in
  RAM: RXM-RAWX and RXM-SFRBX. Clear this box before you choose **Record** if you do not
  want this change.
- The switch **rtklib2 SPP** in the view **rtklib2** starts off. If you turn it on, the
  program requests the same two raw outputs in RAM, independently of the two boxes
  above. If you leave it on, the next connection requests them again. Keep it off if you
  do not want this change, also when both boxes in the left panel are clear. The box
  **Weight by signal strength** of that view sends nothing to the receiver.

These requests can fail. The status bar shows the outcome of the latest request:
acknowledged by the receiver, rejected by the receiver, no answer within the time limit,
or not sent with a reason. A newer status text replaces it. The poll for MON-VER has no
status text of its own. The program does not undo message settings by itself. The
receiver keeps them until it restarts or loses power. These automatic message requests
write only to the RAM layer. They do not write to the BBR layer or to Flash.

Even when both boxes are clear and the switch is off, a connection sends a poll for the
version message MON-VER to the receiver. The program does not promise a passive
connection.

The view **Configuration** is different: you choose what it writes. **Write changes**
always writes RAM. The box **also write BBR** adds the BBR layer. The box **also write
Flash (asks first)** adds Flash, and the program asks for a confirmation before it
writes. The view has also actions for back to defaults and for resets, and each of them
opens a confirmation dialog. If the receiver gives no data after **Restart**, also after
a new connection, take its USB cable out and put it back.

In the ready programs of 0.1.0 and 0.1.1, this view shows the layer values of four rows
below wrong headers: `CFG-RATE-MEAS`, `CFG-RATE-NAV`, `CFG-NAVSPG-INFIL_MINELEV` and
`CFG-NAVSPG-INFIL_MINCNO`. A program built from the source of this page shows them below
the right headers.

## Connect and record

1. Under **Connection**, choose the receiver port and the baud rate (the baud rate
   matters for UART adapters only), then choose **Connect**.
2. After the connection is open, the field **File** and the button **Record** under
   **Recording** can be used. Choose a new file name. The program refuses an existing
   file and leaves it unchanged.
3. Choose **Record** to save the bytes that the program receives. Choose **Stop
   recording** to close the file.

## Layers

The left panel lists the two positions of the receiver under **Layers**:

- **Raw** is the position that the receiver reports (it needs both NAV-PVT and
  NAV-HPPOSLLH). These are not the raw measurements.
- **Processed** is the position that rtklib2 computes from the measurements of the
  receiver.

Each row has the mark and the colour of its track, its name and a distance: 95% of the
points are at most this far from the mean place of the track, in the horizontal plane. It
says how much the points spread. It is not an error against a known place. Point at a row to
read the number of points, the times and the solution types.

The box of a row shows or hides the track on the map. The box **Processed** also starts the
calculation of rtklib2: it does what the switch **rtklib2 SPP** of the view **rtklib2**
does, and so turns on raw measurements in the RAM of the receiver. Unticking it only hides
the track: the calculation goes on. While the calculation is off, the row says **off** and
the map does not show the track. A click before **Connect** starts the calculation at the
next connection.

The rows are there from **Connect**, before the first position. A double click on a row
goes to its track. The menu of a row goes to the track while it is shown, copies the
latitude and longitude of its newest point to the clipboard, changes its colour and mark,
and moves it up or down. The first track lies on top.

When the row **Raw** says **base point**, the receiver is in base mode. It holds a fixed
point, which was entered or found by its own survey, and computes only the time. The mark
stands still because this position is not measured. The row then shows no distance. The view
**rtklib2** compares its solution with this point.

**Processed** has no position at first. rtklib2 takes the orbits of the satellites from
their signals after each start, not from the memory of the receiver. This can take about a
minute. The row says what it waits for, and until then the map shows only **Raw**.

**Connect** starts new tracks. The tracks stay after a disconnect until the next
**Connect**. Each new run of **rtklib2 SPP** starts a new track of rtklib2, and so does a
change of the box **Weight by signal strength**. A track keeps the newest 1,000,000 points,
almost 28 hours at 10 points a second.

## Views

The views are **Map**, **Fix and sky**, **Signals**, **Dashboard**, **Device**,
**Configuration**, **Messages** and **rtklib2**. The program starts with **Fix and sky**.

- **Fix and sky**, **Signals**, **Dashboard**, **Device** and **Messages** show what the
  receiver sends.
- **Configuration** reads and changes the configuration of the receiver.
- **rtklib2** shows a live single point solution that the library computes from the raw
  messages, next to the NAV-PVT solution of the receiver. It compares the two. It does
  no RTK.

## Map

The view **Map** shows the Earth as a globe. Drag to turn it. North is always up, so a drag
stops at the poles. Use the wheel or a pinch to zoom at the pointer. The view goes from
the whole Earth to a width of half a metre.

| Button | Key | Does |
| --- | --- | --- |
| **Go to receiver** | F | shows the newest position of the receiver, at most 500 m wide: **Raw** when its box is on, else **Processed** |
| **Follow** | | stays with that position while it moves |
| **Show all** | A | shows all tracks |
| **Whole Earth** | | zooms out until the whole globe is visible |
| **Back** | Backspace | returns to the view before a jump, up to 10 jumps back |
| **+**, **-** | + (or =), - | zooms in or out by 2 |
| | arrow keys | turns the globe by one eighth of the view |

The keys work in the view **Map** while no field or menu takes the keyboard and no Ctrl, Cmd
or Alt is held. A double click near the newest mark of a track goes to that position;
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
pictures; click it to read the whole texts. rtklib2 does not check where a picture lies:
it is drawn where the service says.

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

The tracks of the left panel lie on the map. When the view opens for the first time with a
track, it goes there. **Show all** goes there again. Points that fall together on the
screen share one mark, and a single far point always keeps its own. A line joins the points
of a way. A track that stays in one place, or has very many points in view, gets no line.
Very many marks are drawn as small squares. The newest point of a live track is larger, and
it turns grey when no new point comes. All points are drawn on the ellipsoid, without their
height. Distances in the left panel use the full position. Move the pointer over the globe
to read its latitude and longitude.

## The live single point solution

The view **rtklib2** keeps a bounded navigation history for each satellite. If required
history is missing, if the storage is full and nothing can be removed safely, or if the
live input is invalid, the calculation stops and the view shows the reason. The receiver
connection and the recording go on.

To start a new calculation run, turn the switch **rtklib2 SPP** off and then on. Turning
it on requests the raw USB outputs in RAM again. An ordinary positioning error is not a
stop.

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
points after it come from the new run. Turning **rtklib2 SPP** off and on starts the plot
again. The line below the boxes names the active weight.

## Hardware scope

The hardware tests, the receiver and the systems are named in the section Programs of
the [README](../README.md#programs). The program makes no claim for other receivers or
other systems.
