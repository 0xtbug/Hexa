//! Programs on this PC (`programs`): asking the user about each one, and
//! passing on what they say. `programs.rs` runs them.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::Context;
use hexa_plugin_runtime::{
    ProgramCommand, append_line, find_program, program_done_event, program_exited_event,
    program_output_event,
};
use hexa_terminal::LocalProgram;

use super::terminals::TerminalStart;
use super::{PluginHost, PluginHostEvent};
use crate::exec::Approval;
use crate::programs::{ProgramNews, Programs};
use crate::worker::Request;

/// Marks a program among the saved servers, which share their table.
pub(super) const GRANT_PREFIX: &str = "program:";
const DENIED: &str = "denied by the user";

/// A call that runs a program.
pub(super) enum Call {
    Run {
        id: u32,
        command: ProgramCommand,
        input: Vec<u8>,
        timeout: Duration,
    },
    Start {
        id: u32,
        command: ProgramCommand,
    },
    Terminal {
        request: u32,
        title: String,
        command: ProgramCommand,
    },
}

impl Call {
    fn command(&self) -> &ProgramCommand {
        match self {
            Self::Run { command, .. }
            | Self::Start { command, .. }
            | Self::Terminal { command, .. } => command,
        }
    }
}

/// A program the user allowed for good.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramGrant {
    pub id: i64,
    pub program: String,
    pub path: String,
}

/// A plugin and a program's name.
type Key = (String, String);

#[derive(Default)]
pub(super) struct ProgramState {
    pub(super) engine: Programs,
    /// Behind a dialog, with the file the user is asked about.
    waiting: HashMap<Key, (PathBuf, Vec<Call>)>,
    /// Allowed until the plugin restarts.
    once: HashSet<(Key, PathBuf)>,
    denied: HashSet<Key>,
}

impl ProgramState {
    pub(super) fn forget_plugin(&mut self, plugin_id: &str) {
        self.engine.forget_plugin(plugin_id);
        self.waiting.retain(|(p, _), _| p != plugin_id);
        self.once.retain(|((p, _), _)| p != plugin_id);
        self.denied.retain(|(p, _)| p != plugin_id);
    }
}

/// Where programs are looked for. An app started from the macOS dock gets
/// a PATH without the folders package managers install to.
fn search_path() -> OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    if cfg!(windows) {
        return path;
    }
    let more = ["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from);
    let folders = std::env::split_paths(&path).chain(more);
    std::env::join_paths(folders).unwrap_or(path)
}

impl PluginHost {
    pub(super) fn request_program(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        call: Call,
        cx: &mut Context<Self>,
    ) {
        let program = call.command().program.clone();
        let key = (plugin_id.to_string(), program.clone());
        if self.programs.denied.contains(&key) {
            return self.program_failed(plugin_id, &call, DENIED);
        }
        // The grants are sealed: with the vault locked, none is known.
        if !self.store.can_read_sealed() {
            return self.program_failed(plugin_id, &call, "the vault is locked");
        }
        if let Some((_, waiting)) = self.programs.waiting.get_mut(&key) {
            return waiting.push(call);
        }
        let Some(path) = find_program(&program, &search_path()) else {
            let why = format!("{program} isn't installed, or isn't on PATH");
            return self.program_failed(plugin_id, &call, &why);
        };
        let saved = self
            .program_grants(plugin_id)
            .into_iter()
            .any(|g| g.program == program && g.path == path.to_string_lossy());
        if saved || self.programs.once.contains(&(key.clone(), path.clone())) {
            return self.run_program(plugin_id, path, call, cx);
        }
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("programs: asking about {}", path.display()),
        );
        cx.emit(PluginHostEvent::ApproveProgram {
            plugin_id: plugin_id.to_string(),
            plugin_name: plugin_name.to_string(),
            program,
            path: path.display().to_string(),
        });
        self.programs.waiting.insert(key, (path, vec![call]));
    }

    fn program_failed(&self, plugin_id: &str, call: &Call, why: &str) {
        let why = why.to_string();
        match call {
            Call::Run { id, .. } => self.send_event(plugin_id, program_done_event(*id, Err(why))),
            Call::Start { id, .. } => {
                self.send_event(plugin_id, program_exited_event(*id, Err(why)));
            }
            Call::Terminal { request, .. } => self.terminal_failed(plugin_id, *request, &why),
        }
    }

    fn run_program(&mut self, plugin_id: &str, path: PathBuf, call: Call, cx: &mut Context<Self>) {
        let engine = &mut self.programs.engine;
        match call {
            Call::Run {
                id,
                command,
                input,
                timeout,
            } => engine.run(plugin_id, id, path, command, input, timeout),
            Call::Start { id, command } => engine.start(plugin_id, id, path, command),
            Call::Terminal {
                request,
                title,
                command,
            } => {
                let script = path.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat")
                });
                let folder = command.cwd.map(PathBuf::from);
                let why = if script {
                    // Its arguments would go through cmd.exe unquoted.
                    Some(format!("{} is a batch file", path.display()))
                } else {
                    folder
                        .as_ref()
                        .filter(|f| !f.is_dir())
                        .map(|f| format!("there is no folder {}", f.display()))
                };
                if let Some(why) = why {
                    return self.terminal_failed(plugin_id, request, &why);
                }
                let start = TerminalStart::Program(LocalProgram {
                    path,
                    args: command.args,
                    folder,
                    env: command.env,
                });
                self.open_terminal(plugin_id, request, title, start, cx);
            }
        }
    }

    /// The user's answer to a [`PluginHostEvent::ApproveProgram`]. "Once"
    /// lasts until the plugin restarts.
    pub fn answer_program(
        &mut self,
        plugin_id: &str,
        program: &str,
        approval: Approval,
        cx: &mut Context<Self>,
    ) {
        let key = (plugin_id.to_string(), program.to_string());
        let Some((path, waiting)) = self.programs.waiting.remove(&key) else {
            return;
        };
        let shown = path.display().to_string();
        let verb = if approval == Approval::Deny {
            "denied"
        } else {
            "allowed"
        };
        append_line(
            &self.registry.log_path(plugin_id),
            &format!("programs: the user {verb} {shown}"),
        );
        match approval {
            Approval::Deny => {
                self.programs.denied.insert(key);
                for call in &waiting {
                    self.program_failed(plugin_id, call, DENIED);
                }
                return;
            }
            Approval::Always => {
                let origin = format!("{GRANT_PREFIX}{program}");
                let saved = self
                    .store
                    .grant_net(plugin_id, &origin, &path.to_string_lossy());
                if let Err(err) = saved {
                    let why = format!("couldn't save the approval: {err:#}");
                    for call in &waiting {
                        self.program_failed(plugin_id, call, &why);
                    }
                    return;
                }
            }
            Approval::Once => {
                self.programs.once.insert((key, path.clone()));
            }
        }
        for call in waiting {
            self.run_program(plugin_id, path.clone(), call, cx);
        }
        cx.notify();
    }

    /// Programs the user allowed the plugin to run, for the Plugins page.
    pub fn program_grants(&self, plugin_id: &str) -> Vec<ProgramGrant> {
        self.store
            .net_grants(plugin_id)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|g| {
                Some(ProgramGrant {
                    id: g.id,
                    program: g.origin.strip_prefix(GRANT_PREFIX)?.to_string(),
                    path: g.pin,
                })
            })
            .collect()
    }

    /// Takes back a program; the ones the plugin has running end.
    pub fn revoke_program(&mut self, plugin_id: &str, grant: &ProgramGrant) -> anyhow::Result<()> {
        self.store.revoke_net(plugin_id, grant.id)?;
        let key = (plugin_id.to_string(), grant.program.clone());
        self.programs.once.retain(|(k, _)| *k != key);
        for (id, run) in self
            .programs
            .engine
            .running(plugin_id, Some(&grant.program))
        {
            self.programs.engine.stop(plugin_id, id);
            let why = format!("the user no longer allows {}", grant.program);
            self.send_event(
                plugin_id,
                if run {
                    program_done_event(id, Err(why))
                } else {
                    program_exited_event(id, Err(why))
                },
            );
        }
        Ok(())
    }

    pub(super) fn write_program(&mut self, plugin_id: &str, id: u32, data: Vec<u8>) {
        if let Some(why) = self.programs.engine.write(plugin_id, id, data) {
            self.send_event(plugin_id, program_exited_event(id, Err(why)));
        }
    }

    pub(super) fn stop_program(&mut self, plugin_id: &str, id: u32) {
        let run = self
            .programs
            .engine
            .running(plugin_id, None)
            .contains(&(id, true));
        if self.programs.engine.stop(plugin_id, id) {
            self.send_event(
                plugin_id,
                if run {
                    program_done_event(id, Err("stopped".into()))
                } else {
                    program_exited_event(id, Ok(None))
                },
            );
            return;
        }
        // It may still wait for the user.
        let mut dropped = Vec::new();
        for ((plugin, _), (_, calls)) in &mut self.programs.waiting {
            if plugin == plugin_id {
                dropped.extend(calls.extract_if(.., |call| {
                    matches!(call, Call::Run { id: i, .. } | Call::Start { id: i, .. } if *i == id)
                }));
            }
        }
        for call in dropped {
            self.program_failed(plugin_id, &call, "stopped");
        }
    }

    /// Hands out what the programs did since the last poll.
    pub(super) fn finish_programs(&mut self) {
        for (plugin_id, id, news) in self.programs.engine.take_news() {
            match news {
                ProgramNews::Done(result) => {
                    self.send_event(&plugin_id, program_done_event(id, result));
                }
                ProgramNews::Exited(result) => {
                    self.send_event(&plugin_id, program_exited_event(id, result));
                }
                ProgramNews::Output(stream, data, room) => {
                    if let Some(worker) = self.workers.get(&plugin_id) {
                        let event = program_output_event(id, stream, data);
                        worker.send(Request::Sized(event, room));
                    }
                }
            }
        }
    }
}
