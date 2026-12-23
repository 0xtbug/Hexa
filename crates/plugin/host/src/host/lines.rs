//! Lines the user types that plugins look at first
//! (`terminal.intercept`). The terminal asks once per line; every plugin
//! intercepting the session answers, and this decides from their answers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui_kit::Context;
use hexa_plugin_runtime::{
    Line, LineAnswer, intercept_done_event, line_changed_event, line_entered_event,
};

use super::{PluginHost, PluginHostEvent};
use crate::exec::{Capability, HostOp};

/// How long a plugin may think without saying `hold`.
const ANSWER_WAIT: Duration = Duration::from_millis(250);
/// Longer than the terminal ever waits for a held line.
const FORGET_AFTER: Duration = Duration::from_secs(130);

/// A line waiting for the plugins' answers.
struct Asked {
    session: u64,
    /// The terminal's number for it.
    line: u32,
    since: Instant,
    /// `None` while the plugin hasn't answered.
    answers: BTreeMap<String, Option<LineAnswer>>,
    /// The terminal was told to wait longer.
    held: bool,
}

impl Asked {
    /// What the terminal should do, once that is certain.
    fn verdict(&self) -> Option<LineAnswer> {
        let given = || self.answers.values().flatten();
        if given().any(|a| *a == LineAnswer::Drop) {
            return Some(LineAnswer::Drop);
        }
        if self
            .answers
            .values()
            .any(|a| matches!(a, None | Some(LineAnswer::Hold)))
        {
            return None;
        }
        let replaced = given().find(|a| matches!(a, LineAnswer::Replace(_)));
        Some(replaced.cloned().unwrap_or(LineAnswer::Send))
    }
}

#[derive(Default)]
pub(super) struct Lines {
    /// Which plugins look at which sessions.
    watching: HashSet<(String, u64)>,
    asked: HashMap<u32, Asked>,
    /// Whose completion each session shows.
    suggested: HashMap<u64, String>,
    last_id: u32,
}

impl Lines {
    pub(super) fn sessions(&self) -> HashSet<u64> {
        self.watching.iter().map(|(_, session)| *session).collect()
    }

    fn on(&self, session: u64) -> Vec<String> {
        let mut plugins: Vec<String> = self
            .watching
            .iter()
            .filter(|(_, s)| *s == session)
            .map(|(p, _)| p.clone())
            .collect();
        plugins.sort();
        plugins
    }

    pub(super) fn is_watching(&self, plugin_id: &str, session: u64) -> bool {
        self.watching.contains(&(plugin_id.to_string(), session))
    }

    pub(super) fn unwatch(&mut self, plugin_id: &str, session: u64) {
        self.watching.remove(&(plugin_id.to_string(), session));
        for asked in self.asked.values_mut().filter(|a| a.session == session) {
            asked.leave(plugin_id);
        }
    }

    pub(super) fn forget_plugin(&mut self, plugin_id: &str) {
        self.watching.retain(|(p, _)| p != plugin_id);
        for asked in self.asked.values_mut() {
            asked.leave(plugin_id);
        }
    }

    pub(super) fn forget_session(&mut self, session: u64) {
        self.watching.retain(|(_, s)| *s != session);
        self.suggested.remove(&session);
        self.asked.retain(|_, a| a.session != session);
    }

    /// Whether the terminal should hear of it: a plugin without a
    /// completion doesn't take away another's.
    pub(super) fn suggest(&mut self, plugin_id: &str, session: u64, some: bool) -> bool {
        if some {
            self.suggested.insert(session, plugin_id.to_string());
            return true;
        }
        let own = self.suggested.get(&session).is_some_and(|p| p == plugin_id);
        if own {
            self.suggested.remove(&session);
        }
        own
    }

    fn ask(&mut self, session: u64, line: u32) -> (u32, Vec<String>) {
        // A terminal asks about one line at a time.
        self.asked.retain(|_, a| a.session != session);
        self.last_id = self.last_id.wrapping_add(1);
        let plugins = self.on(session);
        self.asked.insert(
            self.last_id,
            Asked {
                session,
                line,
                since: Instant::now(),
                answers: plugins.iter().map(|p| (p.clone(), None)).collect(),
                held: false,
            },
        );
        (self.last_id, plugins)
    }

    fn answer(&mut self, plugin_id: &str, id: u32, answer: LineAnswer) {
        if let Some(asked) = self.asked.get_mut(&id)
            && let Some(slot) = asked.answers.get_mut(plugin_id)
        {
            *slot = Some(answer);
        }
    }

    /// Answers for the terminals: session, its line, and what to do.
    fn settle(&mut self, now: Instant) -> Vec<(u64, u32, LineAnswer)> {
        let mut out = Vec::new();
        self.asked.retain(|_, asked| {
            let waited = now.saturating_duration_since(asked.since);
            if waited >= ANSWER_WAIT {
                // The terminal has stopped waiting for these as well.
                for slot in asked.answers.values_mut().filter(|a| a.is_none()) {
                    *slot = Some(LineAnswer::Send);
                }
            }
            if let Some(answer) = asked.verdict() {
                out.push((asked.session, asked.line, answer));
                return false;
            }
            let holding = asked
                .answers
                .values()
                .flatten()
                .next()
                .is_some_and(|_| asked.answers.values().any(|a| *a == Some(LineAnswer::Hold)));
            if holding && !asked.held {
                asked.held = true;
                out.push((asked.session, asked.line, LineAnswer::Hold));
            }
            waited < FORGET_AFTER
        });
        out
    }
}

impl Asked {
    /// The plugin is gone. A line it was holding is dropped: it asked for
    /// care, and nobody is left to say it is fine.
    fn leave(&mut self, plugin_id: &str) {
        if let Some(slot) = self.answers.get_mut(plugin_id) {
            *slot = Some(match slot.take() {
                Some(LineAnswer::Hold) => LineAnswer::Drop,
                Some(answer) => answer,
                None => LineAnswer::Send,
            });
        }
    }
}

impl PluginHost {
    pub(super) fn request_intercept(
        &mut self,
        plugin_id: &str,
        plugin_name: &str,
        request: u32,
        session: u64,
        cx: &mut Context<Self>,
    ) {
        match self.sessions.iter().find(|s| s.id == session).cloned() {
            Some(info) => {
                self.request_op(plugin_id, plugin_name, request, info, HostOp::Intercept, cx);
            }
            None => {
                let closed = Err("the session is closed".into());
                self.send_event(plugin_id, intercept_done_event(request, closed));
            }
        }
    }

    pub(super) fn start_intercept(&mut self, plugin_id: &str, request: u32, session: u64) {
        let open = self.sessions.iter().any(|s| s.id == session);
        if open {
            self.lines.watching.insert((plugin_id.to_string(), session));
        }
        let result = open
            .then_some(())
            .ok_or("the session is closed".to_string());
        self.send_event(plugin_id, intercept_done_event(request, result));
    }

    /// Sessions whose lines plugins look at. The app turns the line guard
    /// on in these sessions' terminals and off in the others.
    pub fn guarded_sessions(&self) -> HashSet<u64> {
        self.lines.sessions()
    }

    /// The line under the cursor of a guarded session changed.
    pub fn line_changed(&self, line: &Line) {
        for plugin in self.lines.on(line.session) {
            self.send_event(&plugin, line_changed_event(line.clone()));
        }
    }

    /// The user entered a line; [`PluginHostEvent::LineAnswer`] with the
    /// terminal's `number` for it follows.
    pub fn line_entered(&mut self, number: u32, line: &Line) {
        let (id, plugins) = self.lines.ask(line.session, number);
        for plugin in plugins {
            self.send_event(&plugin, line_entered_event(id, line.clone()));
        }
    }

    pub(super) fn answer_line(&mut self, plugin_id: &str, id: u32, answer: LineAnswer) {
        self.lines.answer(plugin_id, id, answer);
    }

    /// Passes on what the plugins decided.
    pub(super) fn settle_lines(&mut self, cx: &mut Context<Self>) {
        for (session, line, answer) in self.lines.settle(Instant::now()) {
            cx.emit(PluginHostEvent::LineAnswer {
                session,
                line,
                answer,
            });
        }
    }

    pub(super) fn stop_intercept(&mut self, plugin_id: &str, session: u64) {
        self.lines.unwatch(plugin_id, session);
        self.gate
            .forget_once(plugin_id, Capability::TerminalIntercept, session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `gpui_kit` brings its own `test`; use the built-in one.
    use core::prelude::v1::test;

    fn asked() -> (Lines, u32) {
        let mut lines = Lines::default();
        for plugin in ["a", "b"] {
            lines.watching.insert((plugin.into(), 7));
        }
        let (id, plugins) = lines.ask(7, 40);
        assert_eq!(plugins, ["a", "b"]);
        (lines, id)
    }

    #[test]
    fn every_plugin_has_a_say() {
        let (mut lines, id) = asked();
        let now = Instant::now();
        lines.answer("a", id, LineAnswer::Send);
        assert!(lines.settle(now).is_empty());
        lines.answer("b", id, LineAnswer::Replace("ls".into()));
        let answer = LineAnswer::Replace("ls".into());
        assert_eq!(lines.settle(now), [(7, 40, answer)]);
        assert!(lines.settle(now).is_empty());
    }

    #[test]
    fn a_plugin_only_takes_back_its_own_completion() {
        let mut lines = Lines::default();
        assert!(lines.suggest("a", 1, true));
        assert!(!lines.suggest("b", 1, false));
        assert!(lines.suggest("a", 1, false));
        assert!(!lines.suggest("a", 1, false));
    }

    #[test]
    fn one_drop_is_enough() {
        let (mut lines, id) = asked();
        lines.answer("b", id, LineAnswer::Drop);
        assert_eq!(lines.settle(Instant::now()), [(7, 40, LineAnswer::Drop)]);
    }

    #[test]
    fn a_hold_is_passed_on_once_and_the_silent_count_as_send() {
        let (mut lines, id) = asked();
        let now = Instant::now();
        lines.answer("a", id, LineAnswer::Hold);
        assert_eq!(lines.settle(now), [(7, 40, LineAnswer::Hold)]);
        assert!(lines.settle(now + ANSWER_WAIT).is_empty());
        lines.answer("a", id, LineAnswer::Send);
        assert_eq!(lines.settle(now), [(7, 40, LineAnswer::Send)]);
    }

    #[test]
    fn a_plugin_that_stops_lets_go_of_the_line() {
        let (mut lines, id) = asked();
        lines.answer("a", id, LineAnswer::Hold);
        lines.answer("b", id, LineAnswer::Send);
        lines.settle(Instant::now());
        lines.forget_plugin("a");
        assert_eq!(lines.settle(Instant::now()), [(7, 40, LineAnswer::Drop)]);
        assert!(!lines.is_watching("a", 7));

        let (mut lines, _) = asked();
        lines.forget_plugin("a");
        lines.forget_plugin("b");
        assert_eq!(lines.settle(Instant::now()), [(7, 40, LineAnswer::Send)]);
        assert!(lines.sessions().is_empty());
    }
}
