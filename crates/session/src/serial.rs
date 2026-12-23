//! Serial consoles (COM ports) for routers, switches and boards on a
//! console cable. The default is 8N1 without flow control.

use anyhow::Result;
use futures::channel::mpsc;
use tokio::sync::mpsc as tmpsc;

use crate::{Command, SessionEvent, SessionHandle};

/// The speeds offered in the UI; 9600 and 115200 cover most devices.
pub const BAUD_RATES: [u32; 10] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 921600,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Parity {
    #[default]
    None,
    Odd,
    Even,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlowControl {
    #[default]
    None,
    RtsCts,
    DsrDtr,
    XonXoff,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialParams {
    /// `COM3` on Windows.
    pub port: String,
    pub baud: u32,
    /// 5 to 8.
    pub data_bits: u8,
    /// 1 or 2.
    pub stop_bits: u8,
    pub parity: Parity,
    pub flow: FlowControl,
}

impl SerialParams {
    /// 8N1 without flow control, at `baud`.
    pub fn new(port: impl Into<String>, baud: u32) -> Self {
        Self {
            port: port.into(),
            baud,
            data_bits: 8,
            stop_bits: 1,
            parity: Parity::None,
            flow: FlowControl::None,
        }
    }
}

/// Starts a serial session on its own thread. Events are the same as for
/// Telnet: `Opened`, then `Data`, then `Closed`.
pub fn connect_serial(
    params: SerialParams,
) -> (SessionHandle, mpsc::UnboundedReceiver<SessionEvent>) {
    let (event_tx, event_rx) = mpsc::unbounded();
    let (cmd_tx, cmd_rx) = tmpsc::unbounded_channel();
    std::thread::spawn(move || {
        let error = run(params, &event_tx, cmd_rx)
            .err()
            .map(|e| format!("{e:#}"));
        let _ = event_tx.unbounded_send(SessionEvent::Closed { error });
    });
    (SessionHandle { tx: cmd_tx }, event_rx)
}

/// `COM2` before `COM10`.
fn port_number(name: &str) -> (usize, String) {
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    (digits.parse().unwrap_or(usize::MAX), name.to_string())
}

/// The serial ports this computer has right now.
pub fn serial_ports() -> Vec<String> {
    let mut ports = platform::ports();
    ports.sort_by_key(|p| port_number(p));
    ports.dedup();
    ports
}

fn run(
    params: SerialParams,
    events: &mpsc::UnboundedSender<SessionEvent>,
    mut commands: tmpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    let _ = events.unbounded_send(SessionEvent::Status(hexa_i18n::tf!(
        "Opening {} at {} baud…",
        "Membuka {} pada {} baud…",
        params.port,
        params.baud
    )));
    let mut port = platform::Port::open(&params)?;
    let _ = events.unbounded_send(SessionEvent::Opened);
    let mut buf = vec![0u8; 4096];
    loop {
        loop {
            match commands.try_recv() {
                Ok(Command::Data(bytes)) => port.write_all(&bytes)?,
                Ok(Command::Resize { .. }) => {}
                Ok(Command::Close) | Err(tmpsc::error::TryRecvError::Disconnected) => return Ok(()),
                Err(tmpsc::error::TryRecvError::Empty) => break,
            }
        }
        // Waits at most a few tens of milliseconds, so typing stays snappy.
        let n = port.read(&mut buf)?;
        if n > 0
            && events
                .unbounded_send(SessionEvent::Data(buf[..n].to_vec()))
                .is_err()
        {
            return Ok(());
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ptr::null_mut;

    use super::{FlowControl, Parity, SerialParams};

    use anyhow::{Context as _, Result, anyhow};
    use windows_sys::Win32::Devices::Communication::{
        COMMTIMEOUTS, DCB, EVENPARITY, EscapeCommFunction, GetCommState, NOPARITY, ODDPARITY,
        ONESTOPBIT, SETDTR, SETRTS, SetCommState, SetCommTimeouts, TWOSTOPBITS,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, OPEN_EXISTING, ReadFile, WriteFile,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The ports Windows lists under `HARDWARE\DEVICEMAP\SERIALCOMM`.
    pub fn ports() -> Vec<String> {
        let mut ports = Vec::new();
        let mut key: HKEY = null_mut();
        let path = wide(r"HARDWARE\DEVICEMAP\SERIALCOMM");
        // SAFETY: valid NUL-terminated path and out pointer.
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) } != 0 {
            return ports;
        }
        for index in 0.. {
            let mut name = [0u16; 256];
            let mut name_len = name.len() as u32;
            let mut data = [0u16; 128];
            let mut data_len = (data.len() * 2) as u32;
            // SAFETY: buffers and their lengths match.
            let status = unsafe {
                RegEnumValueW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    null_mut(),
                    null_mut(),
                    data.as_mut_ptr().cast(),
                    &mut data_len,
                )
            };
            if status != 0 {
                break;
            }
            let units = (data_len as usize / 2).min(data.len());
            let value = String::from_utf16_lossy(&data[..units]);
            let value = value.trim_end_matches('\0').trim();
            if !value.is_empty() {
                ports.push(value.to_string());
            }
        }
        // SAFETY: the key was opened above.
        unsafe { RegCloseKey(key) };
        ports
    }

    /// The DCB flag word: fBinary, fParity, the flow-control bits, and
    /// fDtrControl (bits 4-5) and fRtsControl (bits 12-13).
    pub(super) fn bitfield(parity: Parity, flow: FlowControl) -> u32 {
        const BINARY: u32 = 1;
        const PARITY: u32 = 1 << 1;
        const OUTX_CTS: u32 = 1 << 2;
        const OUTX_DSR: u32 = 1 << 3;
        const DTR_ENABLE: u32 = 1 << 4;
        const DTR_HANDSHAKE: u32 = 2 << 4;
        const OUT_X: u32 = 1 << 8;
        const IN_X: u32 = 1 << 9;
        const RTS_ENABLE: u32 = 1 << 12;
        const RTS_HANDSHAKE: u32 = 2 << 12;
        let parity = if parity == Parity::None { 0 } else { PARITY };
        let flow = match flow {
            FlowControl::None => DTR_ENABLE | RTS_ENABLE,
            FlowControl::RtsCts => OUTX_CTS | RTS_HANDSHAKE | DTR_ENABLE,
            FlowControl::DsrDtr => OUTX_DSR | DTR_HANDSHAKE | RTS_ENABLE,
            FlowControl::XonXoff => OUT_X | IN_X | DTR_ENABLE | RTS_ENABLE,
        };
        BINARY | parity | flow
    }

    pub struct Port(HANDLE);

    impl Port {
        pub fn open(params: &SerialParams) -> Result<Self> {
            let (name, baud) = (params.port.as_str(), params.baud);
            let path = wide(&format!(r"\\.\{name}"));
            // SAFETY: valid NUL-terminated path; no security attributes or template.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(anyhow!(std::io::Error::last_os_error()))
                    .with_context(|| hexa_i18n::tf!("opening {name}", "membuka {name}"));
            }
            let port = Self(handle);
            // SAFETY: zeroed DCB is a valid start; GetCommState fills it.
            let mut dcb: DCB = unsafe { std::mem::zeroed() };
            dcb.DCBlength = size_of::<DCB>() as u32;
            if unsafe { GetCommState(handle, &mut dcb) } == 0 {
                return Err(anyhow!(std::io::Error::last_os_error()))
                    .context("reading the port settings");
            }
            dcb.BaudRate = baud;
            dcb.ByteSize = params.data_bits.clamp(5, 8);
            dcb.Parity = match params.parity {
                Parity::None => NOPARITY,
                Parity::Odd => ODDPARITY,
                Parity::Even => EVENPARITY,
            };
            dcb.StopBits = if params.stop_bits == 2 {
                TWOSTOPBITS
            } else {
                ONESTOPBIT
            };
            dcb._bitfield = bitfield(params.parity, params.flow);
            if params.flow == FlowControl::XonXoff {
                dcb.XonChar = 0x11;
                dcb.XoffChar = 0x13;
            }
            if unsafe { SetCommState(handle, &dcb) } == 0 {
                return Err(anyhow!(std::io::Error::last_os_error()))
                    .with_context(|| format!("setting {baud} baud"));
            }
            // Return at once with what has arrived, or after 30 ms of quiet.
            let timeouts = COMMTIMEOUTS {
                ReadIntervalTimeout: u32::MAX,
                ReadTotalTimeoutMultiplier: u32::MAX,
                ReadTotalTimeoutConstant: 30,
                WriteTotalTimeoutMultiplier: 0,
                WriteTotalTimeoutConstant: 2000,
            };
            unsafe {
                SetCommTimeouts(handle, &timeouts);
                // Handshake lines are driven by the driver; raise the others.
                if params.flow != FlowControl::DsrDtr {
                    EscapeCommFunction(handle, SETDTR);
                }
                if params.flow != FlowControl::RtsCts {
                    EscapeCommFunction(handle, SETRTS);
                }
            }
            Ok(port)
        }

        pub fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            let mut read = 0u32;
            // SAFETY: the buffer outlives the call; no overlapped I/O.
            let ok = unsafe {
                ReadFile(
                    self.0,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut read,
                    null_mut(),
                )
            };
            if ok == 0 {
                return Err(anyhow!(std::io::Error::last_os_error()))
                    .context("reading from the port");
            }
            Ok(read as usize)
        }

        pub fn write_all(&mut self, mut bytes: &[u8]) -> Result<()> {
            while !bytes.is_empty() {
                let mut written = 0u32;
                // SAFETY: as for `read`.
                let ok = unsafe {
                    WriteFile(
                        self.0,
                        bytes.as_ptr(),
                        bytes.len() as u32,
                        &mut written,
                        null_mut(),
                    )
                };
                if ok == 0 || written == 0 {
                    return Err(anyhow!(std::io::Error::last_os_error()))
                        .context("writing to the port");
                }
                bytes = &bytes[written as usize..];
            }
            Ok(())
        }
    }

    impl Drop for Port {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateFileW and is closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::io::{Read as _, Write as _};

    use anyhow::{Context as _, Result};

    use super::SerialParams;

    /// USB serial adapters and built-in ports under `/dev`.
    pub fn ports() -> Vec<String> {
        std::fs::read_dir("/dev")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                ["ttyUSB", "ttyACM", "cu.usb", "tty.usb"]
                    .iter()
                    .any(|p| n.starts_with(p))
            })
            .map(|n| format!("/dev/{n}"))
            .collect()
    }

    /// Uses the port at whatever speed the system set (no termios here).
    pub struct Port(std::fs::File);

    impl Port {
        pub fn open(params: &SerialParams) -> Result<Self> {
            let name = params.port.as_str();
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(name)
                .with_context(|| format!("opening {name}"))?;
            Ok(Self(file))
        }

        pub fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
            Ok(self.0.read(buf)?)
        }

        pub fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
            Ok(self.0.write_all(bytes)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_sort_by_number() {
        let mut ports = vec!["COM10".to_string(), "COM2".into(), "COM1".into()];
        ports.sort_by_key(|p| port_number(p));
        assert_eq!(ports, ["COM1", "COM2", "COM10"]);
    }

    #[test]
    fn a_missing_port_fails_cleanly() {
        let (_handle, mut events) = connect_serial(SerialParams::new("COM250", 9600));
        let mut closed_with_error = false;
        while let Some(event) = futures::executor::block_on(futures::StreamExt::next(&mut events)) {
            if let SessionEvent::Closed { error } = event {
                closed_with_error = error.is_some();
                break;
            }
        }
        assert!(closed_with_error);
    }

    #[cfg(windows)]
    #[test]
    fn dcb_flags_match_the_settings() {
        use platform::bitfield;
        assert_eq!(
            bitfield(Parity::None, FlowControl::None),
            1 | (1 << 4) | (1 << 12)
        );
        assert_eq!(
            bitfield(Parity::Even, FlowControl::RtsCts),
            1 | 2 | 4 | (1 << 4) | (2 << 12)
        );
        assert_eq!(
            bitfield(Parity::None, FlowControl::XonXoff) & (3 << 8),
            3 << 8
        );
    }
}
