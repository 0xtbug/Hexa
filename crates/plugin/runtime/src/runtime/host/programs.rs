//! `programs`, `terminals` and `clipboard`.

use crate::runtime::bindings::hexa::plugin::{clipboard, programs, terminals};
use crate::runtime::{CLIPBOARD_MAX, Effect, State};
use crate::{
    PROGRAM_INPUT_MAX, PROGRAM_TIMEOUT_MAX_MS, PROGRAMS_MAX, Permission, ProgramCommand,
    SessionKind, TERMINAL_WRITE_MAX, TERMINALS_MAX, TerminalSource, append_line, check_program,
    check_terminal_title, short,
};

impl clipboard::Host for State {
    fn write(&mut self, text: String) -> Result<(), String> {
        let detail = format!("{} bytes", text.len());
        self.traced("clipboard.write", detail, |this| {
            this.allowed(Permission::ClipboardWrite)?;
            if text.len() > CLIPBOARD_MAX {
                return Err("at most 1 MB of text".into());
            }
            this.effects.push(Effect::ClipboardWrite(text));
            Ok(())
        })
    }

    fn read(&mut self) -> Result<u32, String> {
        self.traced("clipboard.read", String::new(), |this| {
            this.allowed(Permission::ClipboardRead)?;
            let request = this.next_request();
            this.effects.push(Effect::ClipboardRead { request });
            Ok(request)
        })
    }
}

/// The command as Rust keeps it, checked against the manifest's list.
pub(super) fn program(state: &State, c: programs::Command) -> Result<ProgramCommand, String> {
    let command = ProgramCommand {
        program: c.program,
        args: c.args,
        cwd: c.cwd,
        env: c.env,
    };
    check_program(&command, &state.ctx.programs)?;
    Ok(command)
}

impl State {
    /// Checks and logs a command, and takes one of the plugin's places for
    /// a running program.
    pub(super) fn new_program(
        &mut self,
        c: programs::Command,
    ) -> Result<(u32, ProgramCommand), String> {
        self.allowed(Permission::Programs)?;
        let command = program(self, c)?;
        if self.programs.len() >= PROGRAMS_MAX {
            return Err(format!("at most {PROGRAMS_MAX} programs at a time"));
        }
        // Every program is logged, so the user can see what a plugin ran.
        append_line(
            &self.ctx.log_path,
            &format!("program {}: {:?}", command.program, command.args),
        );
        let id = self.next_request();
        self.programs.insert(id);
        Ok((id, command))
    }
}

impl programs::Host for State {
    fn run(
        &mut self,
        command: programs::Command,
        input: Vec<u8>,
        timeout_ms: u32,
    ) -> Result<u32, String> {
        self.traced("programs.run", short(&command.program), |this| {
            if input.len() > PROGRAM_INPUT_MAX {
                return Err("input is at most 1 MB".into());
            }
            let (id, command) = this.new_program(command)?;
            this.effects.push(Effect::RunProgram {
                id,
                command,
                input,
                timeout_ms: timeout_ms.min(PROGRAM_TIMEOUT_MAX_MS),
            });
            Ok(id)
        })
    }

    fn start(&mut self, command: programs::Command) -> Result<u32, String> {
        self.traced("programs.start", short(&command.program), |this| {
            let (id, command) = this.new_program(command)?;
            this.effects.push(Effect::StartProgram { id, command });
            Ok(id)
        })
    }

    fn write(&mut self, id: u32, data: Vec<u8>) -> Result<(), String> {
        let detail = format!("{id}, {} bytes", data.len());
        self.traced("programs.write", detail, |this| {
            this.allowed(Permission::Programs)?;
            if !this.programs.contains(&id) {
                return Err(format!("program {id} isn't running"));
            }
            if data.len() > PROGRAM_INPUT_MAX {
                return Err("at most 1 MB at a time".into());
            }
            this.effects.push(Effect::ProgramWrite { id, data });
            Ok(())
        })
    }

    fn close_input(&mut self, id: u32) {
        self.note("programs.close-input", id.to_string());
        if self.programs.contains(&id) {
            self.effects.push(Effect::ProgramCloseInput { id });
        }
    }

    fn stop(&mut self, id: u32) {
        self.note("programs.stop", id.to_string());
        if self.programs.contains(&id) {
            self.effects.push(Effect::ProgramStop { id });
        }
    }
}

impl State {
    /// Fails unless `session` is a terminal the plugin draws itself.
    pub(super) fn own_terminal(&self, session: u64) -> Result<(), String> {
        self.allowed(Permission::Terminals)?;
        (self.terminals.get(&session) == Some(&true))
            .then_some(())
            .ok_or_else(|| format!("{session} is not an open terminal of this plugin's own"))
    }
}

impl terminals::Host for State {
    fn open(&mut self, title: String, source: terminals::Source) -> Result<u32, String> {
        self.traced("terminals.open", short(&title), |this| {
            this.allowed(Permission::Terminals)?;
            check_terminal_title(&title)?;
            if this.terminals.len() + this.opening.len() >= TERMINALS_MAX {
                return Err(format!(
                    "at most {TERMINALS_MAX} terminals; close one first"
                ));
            }
            let source = match source {
                terminals::Source::Plugin => TerminalSource::Plugin,
                terminals::Source::Program(command) => {
                    this.allowed(Permission::Programs)?;
                    let command = program(this, command)?;
                    append_line(
                        &this.ctx.log_path,
                        &format!("terminal {}: {:?}", command.program, command.args),
                    );
                    TerminalSource::Program(command)
                }
                terminals::Source::Remote((session, command)) => {
                    this.allowed(Permission::RemoteExec)?;
                    let target = this.open_session(session)?;
                    if target.kind != SessionKind::Ssh {
                        return Err("commands run only on SSH sessions".into());
                    }
                    append_line(
                        &this.ctx.log_path,
                        &format!("terminal {}: {command}", target.label),
                    );
                    TerminalSource::Remote { session, command }
                }
            };
            let request = this.next_request();
            this.opening
                .insert(request, source == TerminalSource::Plugin);
            this.effects.push(Effect::OpenTerminal {
                request,
                title,
                source,
            });
            Ok(request)
        })
    }

    fn write(&mut self, session: u64, data: Vec<u8>) -> Result<(), String> {
        let detail = format!("session {session}, {} bytes", data.len());
        self.traced("terminals.write", detail, |this| {
            this.own_terminal(session)?;
            if data.len() > TERMINAL_WRITE_MAX {
                return Err("at most 1 MB at a time".into());
            }
            this.effects.push(Effect::TerminalWrite { session, data });
            Ok(())
        })
    }

    fn finish(&mut self, session: u64, message: Option<String>) -> Result<(), String> {
        self.traced("terminals.finish", format!("session {session}"), |this| {
            this.own_terminal(session)?;
            let message = message.map(|m| short(&m));
            this.effects
                .push(Effect::TerminalFinish { session, message });
            Ok(())
        })
    }
}
