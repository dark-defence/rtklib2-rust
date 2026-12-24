// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! A serial port with typed settings.
//!
//! Settings are the baud rate, the frame (data bits, parity, stop bits), the flow
//! control and the read timeout. The default frame is the UART frame of u-blox
//! receivers: 8 data bits, no parity, 1 stop bit, no flow control. The port text of
//! RTKLIB-EX (`port:brate:bsize:parity:stopb:fctr`) is parsed by
//! [`crate::path::parse_stream`].

use std::path::PathBuf;
use std::time::Duration;

use serial2::{CharSize, StopBits};

use crate::Error;
use crate::read_result::map_read_result;

/// The `serial2` size of a number of data bits.
///
/// # Errors
///
/// [`Error::InvalidSerialSetting`] for a value outside 5 to 8 (known difference
/// KD-P5 of `crate::path`: RTKLIB-EX on Windows takes them from `BuildCommDCB`).
pub(crate) fn char_size(data_bits: u8) -> Result<CharSize, Error> {
    match data_bits {
        5 => Ok(CharSize::Bits5),
        6 => Ok(CharSize::Bits6),
        7 => Ok(CharSize::Bits7),
        8 => Ok(CharSize::Bits8),
        other => Err(Error::InvalidSerialSetting {
            setting: "data bits",
            value: other.to_string(),
        }),
    }
}

/// The `serial2` value of a number of stop bits.
///
/// # Errors
///
/// [`Error::InvalidSerialSetting`] for a value other than 1 or 2.
pub(crate) fn stop_bits(stop_bits: u8) -> Result<StopBits, Error> {
    match stop_bits {
        1 => Ok(StopBits::One),
        2 => Ok(StopBits::Two),
        other => Err(Error::InvalidSerialSetting {
            setting: "stop bits",
            value: other.to_string(),
        }),
    }
}

/// Default baud rate: the factory value of UART1 of a u-blox F9 receiver
/// (UBX-22008968 R01, section 6.9.31, CFG-UART1-BAUDRATE and Table 107).
const DEFAULT_BAUD_RATE: u32 = 38_400;

/// Text of the end-of-file error of [`SerialPort::read`].
const EOF_TEXT: &str = "end of file on the serial port";

/// Default data bits per character (RTKLIB-EX value).
const DEFAULT_DATA_BITS: u8 = 8;

/// Default number of stop bits (RTKLIB-EX value).
const DEFAULT_STOP_BITS: u8 = 1;

/// Default read timeout. This is a start value that is not tested on a receiver.
const DEFAULT_READ_TIMEOUT: Duration = Duration::from_millis(50);

/// Parity of a serial frame.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parity {
    /// No parity bit.
    #[default]
    None,
    /// Odd parity.
    Odd,
    /// Even parity.
    Even,
}

/// Flow control of a serial port.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlowControl {
    /// No flow control.
    #[default]
    None,
    /// Hardware flow control with RTS and CTS (`rts` in the port text).
    RtsCts,
}

/// Settings of a serial port.
///
/// The default is 38400 baud (the factory value of UART1 of a u-blox F9 receiver,
/// UBX-22008968 R01, section 6.9.31 and Table 107), the frame 8 data bits, no parity,
/// 1 stop bit, no flow control, and a read timeout of 50 ms (a start value that is
/// not tested on a receiver). Set the fields after `default()`.
///
/// [`SerialPort::open`] returns an error for `data_bits` outside 5 to 8 and for
/// `stop_bits` other than 1 or 2.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SerialSettings {
    /// Baud rate in bits per second.
    pub baud_rate: u32,
    /// Data bits per character, 5 to 8.
    pub data_bits: u8,
    /// Parity.
    pub parity: Parity,
    /// Stop bits, 1 or 2.
    pub stop_bits: u8,
    /// Flow control.
    pub flow_control: FlowControl,
    /// How long [`SerialPort::read`] waits for data before it returns `Ok(0)`.
    pub read_timeout: Duration,
}

impl Default for SerialSettings {
    /// 38400 baud (UBX-22008968 R01, section 6.9.31 and Table 107), 8 data bits, no
    /// parity, 1 stop bit, no flow control and a read timeout of 50 ms (a start value
    /// that is not tested on a receiver).
    fn default() -> Self {
        SerialSettings {
            baud_rate: DEFAULT_BAUD_RATE,
            data_bits: DEFAULT_DATA_BITS,
            parity: Parity::None,
            stop_bits: DEFAULT_STOP_BITS,
            flow_control: FlowControl::None,
            read_timeout: DEFAULT_READ_TIMEOUT,
        }
    }
}

/// Lists the serial ports of the computer, sorted by name.
///
/// The text of an entry is the path (or the name) that [`SerialPort::open`] takes.
/// The list may be empty. A system with no folder of serial devices has no ports: the
/// list is empty, not an error (for example a Linux container without
/// `/sys/class/tty`). Linux and Android list that folder, macOS and iOS list `/dev`;
/// on Windows the list is empty when the registry key of the ports is missing.
///
/// # Errors
///
/// Returns [`Error::Io`] when the platform does not support the listing, or the
/// folder (on Windows the registry key) cannot be read (for example no permission).
pub fn available_ports() -> Result<Vec<String>, Error> {
    port_list(serial2::SerialPort::available_ports())
}

/// The texts of a `serial2` listing, sorted. Kind `NotFound` is a missing device
/// folder (serial2 0.2.39 reads it with `read_dir` on Linux and Apple systems; on
/// Windows it gives an empty list itself): an empty list. Every other error stays.
fn port_list(listing: std::io::Result<Vec<PathBuf>>) -> Result<Vec<String>, Error> {
    let paths = match listing {
        Ok(paths) => paths,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let mut ports: Vec<String> = paths
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    ports.sort();
    Ok(ports)
}

/// An open serial port.
///
/// Reading and writing take `&self`, so one thread can read while another one writes.
///
/// On macOS and iOS the crate `serial2` sets the speed with the IOSSIOSPEED ioctl,
/// which a pseudo terminal does not accept. So a pseudo terminal cannot be opened
/// there; real ports (for example USB CDC) are the use case.
#[derive(Debug)]
pub struct SerialPort {
    inner: serial2::SerialPort,
    path: String,
}

impl SerialPort {
    /// Opens the port at `path` with `settings`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSerialSetting`] when `data_bits` is not 5 to 8 or
    /// `stop_bits` is not 1 or 2 (checked before the port opens), and [`Error::Io`]
    /// when the port does not exist, cannot be opened or refuses the settings.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use rtklib2_stream::serial::{available_ports, SerialPort, SerialSettings};
    ///
    /// # fn main() -> Result<(), rtklib2_stream::Error> {
    /// let ports = available_ports()?;
    /// if let Some(path) = ports.first() {
    ///     let port = SerialPort::open(path, &SerialSettings::default())?;
    ///     let mut buffer = [0u8; 256];
    ///     let count = port.read(&mut buffer)?;
    ///     println!("{count} bytes: {:02x?}", &buffer[..count]);
    ///     port.write_all(&[0xB5, 0x62])?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(path: &str, settings: &SerialSettings) -> Result<SerialPort, Error> {
        let baud_rate = settings.baud_rate;
        let char_size = char_size(settings.data_bits)?;
        let stop_bits = stop_bits(settings.stop_bits)?;
        let parity = match settings.parity {
            Parity::Odd => serial2::Parity::Odd,
            Parity::Even => serial2::Parity::Even,
            Parity::None => serial2::Parity::None,
        };
        let flow_control = match settings.flow_control {
            FlowControl::RtsCts => serial2::FlowControl::RtsCts,
            FlowControl::None => serial2::FlowControl::None,
        };
        let mut inner = serial2::SerialPort::open(path, move |mut port: serial2::Settings| {
            port.set_raw();
            port.set_baud_rate(baud_rate)?;
            port.set_char_size(char_size);
            port.set_parity(parity);
            port.set_stop_bits(stop_bits);
            port.set_flow_control(flow_control);
            Ok(port)
        })?;
        inner.set_read_timeout(settings.read_timeout)?;
        Ok(SerialPort {
            inner,
            path: path.to_owned(),
        })
    }

    /// Change only host baud rate, keeping frame, flow and timeouts. No buffers
    /// discarded (KD-CM3 of [`crate::command`]).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the port refuses the new configuration.
    pub fn set_baud_rate(&mut self, baud_rate: u32) -> Result<(), Error> {
        let mut settings = self.inner.get_configuration()?;
        settings.set_baud_rate(baud_rate)?;
        self.inner.set_configuration(&settings)?;
        Ok(())
    }

    /// Reads bytes into `buffer` and returns how many were read.
    ///
    /// - `Ok(n)` with `n > 0`: data.
    /// - `Ok(0)`: the read timeout ended with no data, or `buffer` is empty, or the
    ///   wait was interrupted (`ErrorKind::Interrupted`) or would block
    ///   (`ErrorKind::WouldBlock`). The caller reads again.
    /// - End of file (device removed, other end closed; on Windows a broken pipe)
    ///   is an error of kind `ErrorKind::UnexpectedEof`, never `Ok(0)`.
    ///
    /// After any `Err` the port is gone: drop it and open it again.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Io`] for end of file and for every other failure of the read
    /// except the timeout, the interruption and the would-block case.
    pub fn read(&self, buffer: &mut [u8]) -> Result<usize, Error> {
        map_read_result(buffer.len(), self.inner.read(buffer), EOF_TEXT)
    }

    /// Writes all of `bytes`. Writing 0 bytes is `Ok`.
    ///
    /// The write has a timeout of 3 s (serial2 0.2.39).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Io`] when the write fails. A part of the bytes may have been
    /// sent already (serial2 0.2.39). After an error the port is gone, as for
    /// [`SerialPort::read`].
    pub fn write_all(&self, bytes: &[u8]) -> Result<(), Error> {
        Ok(self.inner.write_all(bytes)?)
    }

    /// Discards the bytes that the port has received and not read yet, and the bytes
    /// not sent yet (serial2 `discard_buffers`: `tcflush` with `TCIOFLUSH` on Unix,
    /// `PurgeComm` on Windows).
    pub(crate) fn discard_buffers(&self) -> Result<(), Error> {
        Ok(self.inner.discard_buffers()?)
    }

    /// The path that the port was opened with.
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Test helper, Linux only: a connected pair of pseudo terminals. Gives the raw end
/// `a` (read timeout 50 ms), the second end `b` (keep it open: the pair stays
/// connected) and the device path of `b` (for example `/dev/pts/3`).
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn pty_pair() -> (serial2::SerialPort, serial2::SerialPort, String) {
    use std::os::unix::io::AsRawFd;

    let (mut a, b) = serial2::SerialPort::pair().expect("pair of pseudo terminals");
    a.set_read_timeout(DEFAULT_READ_TIMEOUT).expect("timeout");
    let path = std::fs::read_link(format!("/proc/self/fd/{}", b.as_raw_fd()))
        .expect("path of the second end");
    (a, b, path.to_str().expect("path text").to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Source: UBX-22008968 R01, section 6.9.31 and Table 107 (UART1 default 38400
    // baud); 50 ms is a start value and is untested on a receiver.
    #[test]
    fn default_settings() {
        let settings = SerialSettings::default();
        assert_eq!(settings.baud_rate, 38_400);
        assert_eq!(settings.read_timeout, Duration::from_millis(50));
        assert_eq!(settings.data_bits, 8);
        assert_eq!(settings.parity, Parity::None);
        assert_eq!(settings.stop_bits, 1);
        assert_eq!(settings.flow_control, FlowControl::None);
    }

    // Own check of the guard in `open`: it runs before the port is opened, so the
    // path does not matter. Values: 5 to 8 data bits, 1 or 2 stop bits, the values that
    // RTKLIB-EX takes on Windows (source read); on Unix it takes 7 or else 8 data bits
    // and 2 or else 1 stop bits (KD-P5 of `crate::path`).
    #[test]
    fn open_rejects_bad_frame_values() {
        for (data_bits, stop_bits) in [(4, 1), (9, 1), (8, 0), (8, 3)] {
            let settings = SerialSettings {
                data_bits,
                stop_bits,
                ..SerialSettings::default()
            };
            let (name, value) = if data_bits == 8 {
                ("stop bits", stop_bits)
            } else {
                ("data bits", data_bits)
            };
            match SerialPort::open("/nonexistent/rtklib2-stream-test-port", &settings) {
                Err(Error::InvalidSerialSetting {
                    setting,
                    value: found,
                }) => {
                    assert_eq!((setting, found), (name, value.to_string()));
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    // The rustdoc of `SerialPort` claims `Send + Sync` (serial2 0.2.39 `SerialPort`).
    #[test]
    fn serial_port_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<SerialPort>();
    }

    #[test]
    fn open_of_missing_path_is_an_error() {
        let result = SerialPort::open(
            "/nonexistent/rtklib2-stream-test-port",
            &SerialSettings::default(),
        );
        assert!(matches!(result, Err(Error::Io(_))));
    }

    // The listing must work on every CI system; the list may be empty (no ports, or no
    // device folder).
    #[test]
    fn listing_ports_works() {
        let ports = available_ports().unwrap();
        let mut sorted = ports.clone();
        sorted.sort();
        assert_eq!(ports, sorted);
    }

    // No device folder means no ports, not an error. serial2 0.2.39 reads the folder
    // with `read_dir` on Linux, and a missing folder is `ENOENT`, kind `NotFound`
    // (Rust std). Other kinds stay errors.
    #[test]
    fn missing_device_folder_is_an_empty_list() {
        let missing = Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert_eq!(port_list(missing).unwrap(), Vec::<String>::new());
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::NotADirectory,
            std::io::ErrorKind::Other,
        ] {
            match port_list(Err(kind.into())) {
                Err(Error::Io(error)) => assert_eq!(error.kind(), kind),
                other => panic!("{kind:?}: {other:?}"),
            }
        }
    }

    // The rustdoc of `available_ports`: sorted by name.
    #[test]
    fn port_list_is_sorted_text() {
        let listing = Ok(vec![
            PathBuf::from("/dev/ttyUSB1"),
            PathBuf::from("/dev/ttyACM0"),
        ]);
        assert_eq!(
            port_list(listing).unwrap(),
            ["/dev/ttyACM0", "/dev/ttyUSB1"]
        );
    }

    // Pseudo terminal tests, Linux only: on macOS and iOS serial2 0.2.39 sets the speed
    // with the IOSSIOSPEED ioctl, which a pseudo terminal does not accept (ENOTTY).
    // Source of the expected behavior: docs and source of serial2 0.2.39: `pair()` is a
    // connected pair of pseudo terminals, `read` returns `ErrorKind::TimedOut` when the
    // read timeout ends.
    #[cfg(target_os = "linux")]
    mod pty {
        use std::time::Instant;

        use super::*;

        /// How long a pty test waits for data or for the error. Wide: a loaded runner
        /// can stop a test for seconds, and a wait ends as soon as the thing comes.
        const DEADLINE: Duration = Duration::from_secs(10);

        /// The raw end `a` of a pair, the second end `b` (kept open so that the pair
        /// stays connected), and our port opened on the path of `b`.
        fn open_pair() -> (serial2::SerialPort, serial2::SerialPort, SerialPort) {
            let (a, b, path) = pty_pair();
            let ours =
                SerialPort::open(&path, &SerialSettings::default()).expect("open of the pty path");
            (a, b, ours)
        }

        #[test]
        fn pty_baud_change_keeps_frame_flow_and_timeouts() {
            let (_a, _b, mut ours) = open_pair();
            let before = ours.inner.get_configuration().unwrap();
            let read_timeout = ours.inner.get_read_timeout().unwrap();
            let write_timeout = ours.inner.get_write_timeout().unwrap();
            ours.set_baud_rate(9600).unwrap();
            let after = ours.inner.get_configuration().unwrap();
            assert_eq!(after.get_baud_rate().unwrap(), 9600);
            assert_eq!(
                after.get_char_size().unwrap(),
                before.get_char_size().unwrap()
            );
            assert_eq!(after.get_parity().unwrap(), before.get_parity().unwrap());
            assert_eq!(
                after.get_stop_bits().unwrap(),
                before.get_stop_bits().unwrap()
            );
            assert_eq!(
                after.get_flow_control().unwrap(),
                before.get_flow_control().unwrap()
            );
            assert_eq!(ours.inner.get_read_timeout().unwrap(), read_timeout);
            assert_eq!(ours.inner.get_write_timeout().unwrap(), write_timeout);
        }

        #[test]
        fn pty_bytes_arrive_in_order() {
            let (a, _b, ours) = open_pair();
            // Bytes written on the other end are read by our port.
            let sent: Vec<u8> = (0..=255).collect();
            a.write_all(&sent).unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 64];
            let start = Instant::now();
            while received.len() < sent.len() {
                assert!(start.elapsed() < DEADLINE, "data is missing");
                let count = ours.read(&mut buffer).unwrap();
                received.extend_from_slice(&buffer[..count]);
            }
            assert_eq!(received, sent);
            // Bytes written by our port are read on the other end.
            ours.write_all(&sent).unwrap();
            let mut received = Vec::new();
            let start = Instant::now();
            while received.len() < sent.len() {
                assert!(start.elapsed() < DEADLINE, "data is missing");
                match a.read(&mut buffer) {
                    Ok(count) => received.extend_from_slice(&buffer[..count]),
                    Err(error) if error.kind() == std::io::ErrorKind::TimedOut => (),
                    Err(error) => panic!("read failed: {error}"),
                }
            }
            assert_eq!(received, sent);
        }

        #[test]
        fn pty_read_without_data_returns_zero() {
            let (_a, _b, ours) = open_pair();
            let mut buffer = [0u8; 16];
            assert_eq!(ours.read(&mut buffer).unwrap(), 0);
        }

        // Source: serial2 0.2.39 `src/sys/unix/mod.rs` 246-263: a hang-up gives
        // `Ok(0)` from `read(2)` or an OS error such as EIO. Either must reach the
        // caller as `Err`, never as `Ok(0)` for ever.
        #[test]
        fn pty_hang_up_gives_an_error() {
            let (a, b, ours) = open_pair();
            drop(a);
            drop(b);
            let mut buffer = [0u8; 16];
            let start = Instant::now();
            loop {
                match ours.read(&mut buffer) {
                    Err(Error::Io(error)) => {
                        println!("hang-up result: kind {:?}, {error}", error.kind());
                        break;
                    }
                    Ok(count) => {
                        assert!(start.elapsed() < DEADLINE, "no error after the hang-up");
                        assert_eq!(count, 0, "no data was sent");
                    }
                    Err(other) => panic!("unexpected {other:?}"),
                }
            }
        }

        #[test]
        fn pty_write_of_no_bytes_is_ok() {
            let (_a, _b, ours) = open_pair();
            ours.write_all(&[]).unwrap();
        }
    }
}
