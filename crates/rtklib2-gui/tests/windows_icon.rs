//! Windows itself reads the icon from the program file.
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
