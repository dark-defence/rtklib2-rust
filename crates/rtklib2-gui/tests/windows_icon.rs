//! What Windows reads from the program file: the icon and the kind of the program.
#![cfg(all(windows, target_env = "msvc"))]

use std::process::Command;

/// Takes the icon that Windows shows for the file, then prints its width and the
/// red, green and blue of each place. A place is in units of `logo.svg`, a
/// drawing of 256 by 256.
const SCRIPT: &str = "
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$icon = [System.Drawing.Icon]::ExtractAssociatedIcon($env:RTKLIB2_PROGRAM)
$picture = $icon.ToBitmap()
$picture.Width
foreach ($place in $env:RTKLIB2_PLACES.Split(';')) {
    $x, $y = $place.Split(' ') | ForEach-Object {
        [int][Math]::Floor([double]$_ * $picture.Width / 256)
    }
    $colour = $picture.GetPixel($x, $y)
    '' + $colour.R + ' ' + $colour.G + ' ' + $colour.B
}
";

/// White parts: the receiver, the body of the satellite and its two panels.
const WHITE: [&str; 4] = ["64 192", "174 82", "137.2 45.2", "210.8 118.8"];

/// Black parts of the plate.
const BLACK: [&str; 2] = ["40 40", "128 240"];

/// Where a PE file holds the offset of its PE header (Microsoft PE format, MS-DOS
/// stub).
const PE_OFFSET_AT: usize = 0x3c;

/// From the PE header to the field `Subsystem`: the signature (4 bytes), the COFF
/// header (20 bytes) and 68 bytes of the optional header (Microsoft PE format,
/// optional header, Windows-specific fields).
const SUBSYSTEM_AT: usize = 4 + 20 + 68;

/// `IMAGE_SUBSYSTEM_WINDOWS_GUI`: Windows opens no text window for the program
/// (Microsoft PE format, Windows subsystem).
const SUBSYSTEM_GUI: u16 = 2;

#[test]
fn windows_opens_no_text_window_for_the_program() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_rtklib2-gui")).expect("the program file");
    let offset: [u8; 4] = program[PE_OFFSET_AT..PE_OFFSET_AT + 4]
        .try_into()
        .expect("four bytes");
    let header = u32::from_le_bytes(offset) as usize;
    assert_eq!(&program[header..header + 4], b"PE\0\0");
    let field = header + SUBSYSTEM_AT;
    let subsystem = u16::from_le_bytes([program[field], program[field + 1]]);
    assert_eq!(subsystem, SUBSYSTEM_GUI);
}

#[test]
fn windows_reads_the_mark_from_the_program_file() {
    let places = [&WHITE[..], &BLACK[..]].concat().join(";");
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("RTKLIB2_PROGRAM", env!("CARGO_BIN_EXE_rtklib2-gui"))
        .env("RTKLIB2_PLACES", places)
        .output()
        .expect("PowerShell starts");
    let text = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");

    let mut lines = text.lines();
    let width: u32 = lines
        .next()
        .and_then(|line| line.trim().parse().ok())
        .expect("a width");
    let colours: Vec<Vec<u8>> = lines
        .map(|line| {
            line.split_whitespace()
                .map(|part| part.parse().expect("a colour"))
                .collect()
        })
        .collect();
    assert_eq!(colours.len(), WHITE.len() + BLACK.len(), "{text}{errors}");

    let (white, black) = colours.split_at(WHITE.len());
    for (place, colour) in WHITE.iter().zip(white) {
        assert!(
            colour.iter().all(|&part| part > 200),
            "{width}, {place}: {colour:?}"
        );
    }
    for (place, colour) in BLACK.iter().zip(black) {
        assert!(
            colour.iter().all(|&part| part < 60),
            "{width}, {place}: {colour:?}"
        );
    }
}
