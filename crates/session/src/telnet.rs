//! Telnet (RFC 854) for old devices and lab gear: a plain TCP stream with
//! just enough option negotiation for a usable terminal (echo, suppress
//! go-ahead, terminal type, window size).

use std::collections::HashSet;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures::channel::mpsc;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc as tmpsc;

use crate::net::{Proxy, dial};
use crate::{Command, SessionEvent, SessionHandle, runtime};

const IAC: u8 = 255;
const DONT: u8 = 254;
const DO: u8 = 253;
const WONT: u8 = 252;
const WILL: u8 = 251;
const SB: u8 = 250;
const SE: u8 = 240;

const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;

const TTYPE_IS: u8 = 0;
const TTYPE_SEND: u8 = 1;

pub struct TelnetParams {
    pub host: String,
    pub port: u16,
    pub cols: u32,
    pub rows: u32,
    pub proxy: Option<Proxy>,
}

/// Starts a Telnet session in the background. Events are the same as for
/// SSH, with `Opened` in place of `Connected`.
pub fn connect_telnet(
    params: TelnetParams,
) -> (SessionHandle, mpsc::UnboundedReceiver<SessionEvent>) {
    let (event_tx, event_rx) = mpsc::unbounded();
    let (cmd_tx, cmd_rx) = tmpsc::unbounded_channel();
    runtime().spawn(async move {
        let error = run(params, event_tx.clone(), cmd_rx)
            .await
            .err()
            .map(|e| format!("{e:#}"));
        let _ = event_tx.unbounded_send(SessionEvent::Closed { error });
    });
    (SessionHandle { tx: cmd_tx }, event_rx)
}

/// Option state and the bytes still to answer, separate from the socket so
/// it can be tested.
#[derive(Default)]
pub(crate) struct Negotiator {
    /// Options we agreed to perform (`WILL`).
    ours: HashSet<u8>,
    /// Options we asked the server to perform (`DO`).
    theirs: HashSet<u8>,
    state: State,
    sub: Vec<u8>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Data,
    Iac,
    Verb(u8),
    Sub,
    SubIac,
}

impl Negotiator {
    /// Splits incoming bytes into terminal data and replies to send.
    pub(crate) fn feed(&mut self, input: &[u8], data: &mut Vec<u8>, reply: &mut Vec<u8>) {
        for &byte in input {
            self.state = match self.state {
                State::Data if byte == IAC => State::Iac,
                State::Data => {
                    data.push(byte);
                    State::Data
                }
                State::Iac => match byte {
                    IAC => {
                        data.push(IAC);
                        State::Data
                    }
                    DO | DONT | WILL | WONT => State::Verb(byte),
                    SB => {
                        self.sub.clear();
                        State::Sub
                    }
                    _ => State::Data,
                },
                State::Verb(verb) => {
                    self.answer(verb, byte, reply);
                    State::Data
                }
                State::Sub if byte == IAC => State::SubIac,
                State::Sub => {
                    self.sub.push(byte);
                    State::Sub
                }
                State::SubIac if byte == SE => {
                    self.subnegotiation(reply);
                    State::Data
                }
                State::SubIac => {
                    self.sub.push(byte);
                    State::Sub
                }
            };
        }
    }

    fn answer(&mut self, verb: u8, option: u8, reply: &mut Vec<u8>) {
        match verb {
            DO if matches!(option, TTYPE | NAWS | SGA) => {
                if self.ours.insert(option) {
                    reply.extend([IAC, WILL, option]);
                }
                if option == NAWS {
                    self.window_size(reply);
                }
            }
            DO => reply.extend([IAC, WONT, option]),
            DONT if self.ours.remove(&option) => reply.extend([IAC, WONT, option]),
            WILL if matches!(option, ECHO | SGA) => {
                if self.theirs.insert(option) {
                    reply.extend([IAC, DO, option]);
                }
            }
            WILL => reply.extend([IAC, DONT, option]),
            WONT if self.theirs.remove(&option) => reply.extend([IAC, DONT, option]),
            _ => {}
        }
    }

    fn subnegotiation(&mut self, reply: &mut Vec<u8>) {
        if self.sub.first() == Some(&TTYPE) && self.sub.get(1) == Some(&TTYPE_SEND) {
            reply.extend([IAC, SB, TTYPE, TTYPE_IS]);
            reply.extend_from_slice(b"XTERM-256COLOR");
            reply.extend([IAC, SE]);
        }
    }

    /// NAWS, once the server asked for it.
    pub(crate) fn window_size(&self, reply: &mut Vec<u8>) {
        if !self.ours.contains(&NAWS) {
            return;
        }
        reply.extend([IAC, SB, NAWS]);
        for byte in self
            .cols
            .to_be_bytes()
            .into_iter()
            .chain(self.rows.to_be_bytes())
        {
            reply.push(byte);
            if byte == IAC {
                reply.push(IAC);
            }
        }
        reply.extend([IAC, SE]);
    }
}

/// Typed bytes as they go on the wire: IAC doubled, a bare CR sent as CR NUL.
pub(crate) fn encode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() + 2);
    for (ix, &byte) in input.iter().enumerate() {
        out.push(byte);
        if byte == IAC {
            out.push(IAC);
        } else if byte == b'\r' && input.get(ix + 1) != Some(&b'\n') {
            out.push(0);
        }
    }
    out
}

async fn run(
    params: TelnetParams,
    events: mpsc::UnboundedSender<SessionEvent>,
    mut commands: tmpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    let target = format!("{}:{}", params.host, params.port);
    let _ = events.unbounded_send(SessionEvent::Status(hexa_i18n::tf!(
        "Connecting to {target} (Telnet)…",
        "Menyambung ke {target} (Telnet)…"
    )));
    let stream = tokio::time::timeout(
        Duration::from_secs(15),
        dial(&params.host, params.port, params.proxy.as_ref()),
    )
    .await
    .map_err(|_| {
        anyhow!(hexa_i18n::tf!(
            "Timed out connecting to {target}",
            "Waktu habis saat menyambung ke {target}"
        ))
    })?
    .map_err(|e| {
        anyhow!(hexa_i18n::tf!(
            "Could not connect to {target}: {e:#}",
            "Tidak bisa tersambung ke {target}: {e:#}"
        ))
    })?;
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = stream.into_split();
    let _ = events.unbounded_send(SessionEvent::Opened);

    let mut negotiator = Negotiator {
        cols: params.cols as u16,
        rows: params.rows as u16,
        ..Default::default()
    };
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Data(bytes)) => writer.write_all(&encode(&bytes)).await?,
                Some(Command::Resize { cols, rows }) => {
                    negotiator.cols = cols as u16;
                    negotiator.rows = rows as u16;
                    let mut reply = Vec::new();
                    negotiator.window_size(&mut reply);
                    if !reply.is_empty() {
                        writer.write_all(&reply).await?;
                    }
                }
                Some(Command::Close) | None => break,
            },
            read = reader.read(&mut buf) => {
                let n = read?;
                if n == 0 {
                    break;
                }
                let (mut data, mut reply) = (Vec::new(), Vec::new());
                negotiator.feed(&buf[..n], &mut data, &mut reply);
                if !reply.is_empty() {
                    writer.write_all(&reply).await?;
                }
                if !data.is_empty() && events.unbounded_send(SessionEvent::Data(data)).is_err() {
                    break;
                }
            }
        }
    }
    let _ = writer.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiates_the_options_a_terminal_needs() {
        let mut n = Negotiator {
            cols: 80,
            rows: 24,
            ..Default::default()
        };
        let (mut data, mut reply) = (Vec::new(), Vec::new());
        n.feed(
            &[
                b'h', IAC, WILL, ECHO, IAC, DO, NAWS, IAC, DO, 99, b'i', IAC, IAC,
            ],
            &mut data,
            &mut reply,
        );
        assert_eq!(data, vec![b'h', b'i', IAC]);
        assert_eq!(
            reply,
            vec![
                IAC, DO, ECHO, IAC, WILL, NAWS, IAC, SB, NAWS, 0, 80, 0, 24, IAC, SE, IAC, WONT, 99
            ]
        );

        // Asked again: no reply loop.
        reply.clear();
        n.feed(&[IAC, WILL, ECHO], &mut data, &mut reply);
        assert!(reply.is_empty());

        reply.clear();
        n.feed(
            &[IAC, SB, TTYPE, TTYPE_SEND, IAC, SE],
            &mut data,
            &mut reply,
        );
        assert!(reply.starts_with(&[IAC, SB, TTYPE, TTYPE_IS]));
        assert!(reply.ends_with(&[IAC, SE]));
    }

    #[test]
    fn typed_bytes_are_escaped() {
        assert_eq!(encode(b"ls\r"), b"ls\r\0".to_vec());
        assert_eq!(encode(b"a\r\nb"), b"a\r\nb".to_vec());
        assert_eq!(encode(&[1, IAC]), vec![1, IAC, IAC]);
    }
}
