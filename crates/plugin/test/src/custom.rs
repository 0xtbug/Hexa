//! The harness's fakes for typed lines, programs on this PC, the plugin's
//! own terminals, the clipboard, and Hexa's look and pages.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hexa_plugin_runtime::{
    Effect, Event, Line, OutputStream, ProgramCommand, clipboard_read_event, intercept_done_event,
    line_changed_event, line_entered_event, program_done_event, program_exited_event,
    program_output_event, terminal_input_event, terminal_opened_event,
};

use super::{
    Harness, LineAnswer, Look, PageChanges, RemoteOutput, SessionInfo, SessionKind, TerminalSource,
    next_session_id,
};

const DENIED: &str = "denied by the user";

struct OwnTerminal {
    source: TerminalSource,
    written: Vec<u8>,
    finished: bool,
}

#[derive(Default)]
pub(crate) struct Custom {
    intercepted: BTreeSet<u64>,
    /// The number the next typed line gets.
    line: u32,
    line_answer: Option<LineAnswer>,
    suggestions: BTreeMap<u64, String>,
    /// Fake programs: how the command line starts, and what `run` gives.
    fakes: Vec<(String, Result<RemoteOutput, String>)>,
    ran: Vec<ProgramCommand>,
    /// Started and not ended yet, with what was written to each.
    running: BTreeMap<u32, (ProgramCommand, Vec<u8>)>,
    terminals: BTreeMap<u64, OwnTerminal>,
    clipboard: Option<String>,
    look: Option<Look>,
    icons: BTreeMap<String, PathBuf>,
    pages: PageChanges,
    reloads: usize,
}

fn command_line(command: &ProgramCommand) -> String {
    let words = std::iter::once(&command.program).chain(&command.args);
    words.map(String::as_str).collect::<Vec<_>>().join(" ")
}

impl Harness {
    // Lines

    /// The user presses Enter on `input`, typed after a "$ " prompt. Gives
    /// what the plugin wants done with it; `None` if it doesn't look at this
    /// session's lines. After a `Hold`, see [`Harness::line_answer`].
    pub fn enter_line(&mut self, session: u64, input: &str) -> Option<LineAnswer> {
        if !self.custom.intercepted.contains(&session) {
            return None;
        }
        self.custom.line += 1;
        self.custom.line_answer = None;
        let id = self.custom.line;
        let line = typed(session, input);
        self.call(|i| i.call_event(line_entered_event(id, line)));
        // Hexa sends the line when a plugin says nothing.
        let answer = self.custom.line_answer.get_or_insert(LineAnswer::Send);
        Some(answer.clone())
    }

    /// The newest answer to the line entered last.
    pub fn line_answer(&self) -> Option<LineAnswer> {
        self.custom.line_answer.clone()
    }

    /// The user types, and the line now holds `input`.
    pub fn type_line(&mut self, session: u64, input: &str) {
        self.custom.suggestions.remove(&session);
        if self.custom.intercepted.contains(&session) {
            let line = typed(session, input);
            self.call(|i| i.call_event(line_changed_event(line)));
        }
    }

    /// The completion shown after the session's cursor.
    pub fn suggestion(&self, session: u64) -> Option<String> {
        self.custom.suggestions.get(&session).cloned()
    }

    // Programs

    /// Command lines starting with `prefix`, such as `"git status"`, print
    /// `stdout` and exit 0 under `programs.run`. The newest rule wins.
    pub fn on_program(&mut self, prefix: &str, stdout: &str) {
        self.on_program_output(
            prefix,
            RemoteOutput {
                exit_code: Some(0),
                stdout: stdout.as_bytes().to_vec(),
                stderr: Vec::new(),
            },
        );
    }

    pub fn on_program_output(&mut self, prefix: &str, output: RemoteOutput) {
        self.custom.fakes.push((prefix.to_string(), Ok(output)));
    }

    /// Such programs fail to run, with `message`.
    pub fn on_program_error(&mut self, prefix: &str, message: &str) {
        let failure = Err(message.to_string());
        self.custom.fakes.push((prefix.to_string(), failure));
    }

    /// Every program the plugin asked for, in order.
    pub fn programs(&self) -> Vec<ProgramCommand> {
        self.custom.ran.clone()
    }

    /// The programs it started that still run: id and command line.
    pub fn running_programs(&self) -> Vec<(u32, String)> {
        let running = self.custom.running.iter();
        running
            .map(|(id, (command, _))| (*id, command_line(command)))
            .collect()
    }

    /// What the plugin wrote to a running program.
    pub fn program_input(&self, id: u32) -> Vec<u8> {
        let running = self.custom.running.get(&id);
        running.map(|(_, input)| input.clone()).unwrap_or_default()
    }

    /// A running program prints something.
    pub fn program_prints(&mut self, id: u32, text: &str) {
        if self.custom.running.contains_key(&id) {
            let event = program_output_event(id, OutputStream::Stdout, text.into());
            self.call(|i| i.call_event(event));
        }
    }

    /// A running program ends by itself.
    pub fn program_exits(&mut self, id: u32, code: i32) {
        if self.custom.running.remove(&id).is_some() {
            self.call(|i| i.call_event(program_exited_event(id, Ok(Some(code)))));
        }
    }

    // Terminals

    /// The plugin's open terminals: session id and what is behind each.
    pub fn terminals(&self) -> Vec<(u64, TerminalSource)> {
        let all = self.custom.terminals.iter();
        all.map(|(id, t)| (*id, t.source.clone())).collect()
    }

    /// What the plugin wrote into one of its terminals.
    pub fn terminal_text(&self, session: u64) -> String {
        let terminal = self.custom.terminals.get(&session);
        terminal.map_or_else(String::new, |t| {
            String::from_utf8_lossy(&t.written).into_owned()
        })
    }

    pub fn terminal_finished(&self, session: u64) -> bool {
        let terminal = self.custom.terminals.get(&session);
        terminal.is_some_and(|t| t.finished)
    }

    /// The user types into a terminal the plugin draws.
    pub fn type_into_terminal(&mut self, session: u64, keys: &str) {
        if self.draws(session) {
            self.call(|i| i.call_event(terminal_input_event(session, keys.into())));
        }
    }

    pub fn resize_terminal(&mut self, session: u64, columns: u16, rows: u16) {
        if self.draws(session) {
            let event = Event::TerminalResized((session, columns, rows));
            self.call(|i| i.call_event(event));
        }
    }

    /// The user closes the tab of one of the plugin's terminals.
    pub fn close_terminal(&mut self, session: u64) {
        if self.custom.terminals.remove(&session).is_some() {
            self.sessions.retain(|s| s.id != session);
            self.push_sessions();
            self.call(|i| i.call_event(Event::TerminalClosed(session)));
        }
    }

    fn draws(&self, session: u64) -> bool {
        let terminal = self.custom.terminals.get(&session);
        terminal.is_some_and(|t| t.source == TerminalSource::Plugin && !t.finished)
    }

    // Clipboard

    pub fn clipboard(&self) -> Option<String> {
        self.custom.clipboard.clone()
    }

    /// The user copies `text` in a terminal.
    pub fn copy(&mut self, text: &str) {
        self.custom.clipboard = Some(text.to_string());
        self.call(|i| i.call_event(Event::Copied(text.to_string())));
    }

    // Look and pages

    pub fn look(&self) -> Option<Look> {
        self.custom.look.clone()
    }

    /// The icons the plugin replaces: Lucide names and SVG files.
    pub fn icons(&self) -> BTreeMap<String, PathBuf> {
        self.custom.icons.clone()
    }

    /// What the plugin changes about the pages at the left.
    pub fn pages(&self) -> PageChanges {
        self.custom.pages.clone()
    }

    /// How often the plugin had the SFTP tab's folders read again.
    pub fn file_reloads(&self) -> usize {
        self.custom.reloads
    }

    fn open_terminal(&mut self, title: String, source: TerminalSource) -> Result<u64, String> {
        let asks = !matches!(source, TerminalSource::Plugin);
        if asks && !self.approve {
            return Err(DENIED.into());
        }
        match &source {
            TerminalSource::Remote { session, .. }
                if !self.sessions.iter().any(|s| s.id == *session) =>
            {
                return Err("the session is closed".into());
            }
            TerminalSource::Program(command) => self.custom.ran.push(command.clone()),
            _ => {}
        }
        let id = next_session_id();
        self.custom.terminals.insert(
            id,
            OwnTerminal {
                source,
                written: Vec::new(),
                finished: false,
            },
        );
        self.sessions.push(SessionInfo {
            id,
            kind: SessionKind::Plugin,
            host_id: None,
            label: title,
            connected: true,
        });
        self.push_sessions();
        Ok(id)
    }

    pub(crate) fn close_own_terminal(&mut self, session: u64) -> bool {
        let own = self.custom.terminals.remove(&session).is_some();
        if own {
            self.answers.push(Event::TerminalClosed(session));
        }
        own
    }

    pub(crate) fn apply_custom(&mut self, effect: Effect) {
        match effect {
            Effect::Intercept { request, session } => {
                let result = if !self.sessions.iter().any(|s| s.id == session) {
                    Err("the session is closed".to_string())
                } else if !self.approve {
                    Err(DENIED.to_string())
                } else {
                    self.custom.intercepted.insert(session);
                    Ok(())
                };
                self.answers.push(intercept_done_event(request, result));
            }
            Effect::StopIntercept { session } => {
                self.custom.intercepted.remove(&session);
            }
            Effect::AnswerLine { id, answer } => {
                if id == self.custom.line {
                    self.custom.line_answer = Some(answer);
                }
            }
            Effect::Suggest { session, text } => {
                match text {
                    Some(text) => self.custom.suggestions.insert(session, text),
                    None => self.custom.suggestions.remove(&session),
                };
            }
            Effect::RunProgram { id, command, .. } => {
                let line = command_line(&command);
                self.custom.ran.push(command);
                let fakes = self.custom.fakes.iter().rev();
                let result = if self.approve {
                    fakes
                        .filter(|(prefix, _)| line.starts_with(prefix.as_str()))
                        .map(|(_, result)| result.clone())
                        .next()
                        .unwrap_or_else(|| Err(format!("no fake output for `{line}` (on_program)")))
                } else {
                    Err(DENIED.into())
                };
                self.answers.push(program_done_event(id, result));
            }
            Effect::StartProgram { id, command } => {
                self.custom.ran.push(command.clone());
                if self.approve {
                    self.custom.running.insert(id, (command, Vec::new()));
                } else {
                    let denied = program_exited_event(id, Err(DENIED.into()));
                    self.answers.push(denied);
                }
            }
            Effect::ProgramWrite { id, data } => {
                if let Some((_, input)) = self.custom.running.get_mut(&id) {
                    input.extend(data);
                }
            }
            Effect::ProgramCloseInput { .. } => {}
            Effect::ProgramStop { id } => {
                if self.custom.running.remove(&id).is_some() {
                    self.answers.push(program_exited_event(id, Ok(None)));
                }
            }
            Effect::OpenTerminal {
                request,
                title,
                source,
            } => {
                let result = self.open_terminal(title, source);
                self.answers.push(terminal_opened_event(request, result));
            }
            Effect::TerminalWrite { session, data } => {
                if let Some(terminal) = self.custom.terminals.get_mut(&session) {
                    terminal.written.extend(data);
                }
            }
            Effect::TerminalFinish { session, .. } => {
                if let Some(terminal) = self.custom.terminals.get_mut(&session) {
                    terminal.finished = true;
                }
            }
            Effect::ClipboardWrite(text) => self.custom.clipboard = Some(text),
            Effect::ClipboardRead { request } => {
                let text = self.custom.clipboard.clone();
                let result = text.ok_or_else(|| "it holds no text".to_string());
                self.answers.push(clipboard_read_event(request, result));
            }
            Effect::Look(look) => self.custom.look = look.map(|look| *look),
            Effect::Icons(icons) => self.custom.icons = icons.into_iter().collect(),
            Effect::Pages(pages) => self.custom.pages = pages,
            Effect::ReloadFiles => self.custom.reloads += 1,
            _ => {}
        }
    }
}

fn typed(session: u64, input: &str) -> Line {
    Line {
        session,
        text: format!("$ {input}"),
        input: Some(input.to_string()),
    }
}
