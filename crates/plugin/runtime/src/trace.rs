//! A record of a plugin's recent calls, both ways, for the inspector.

use std::collections::VecDeque;
use std::time::SystemTime;

/// How many entries a trace keeps.
pub const TRACE_LEN: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceKind {
    /// Hexa called into the plugin (`init`, `tick`, `on-event:click`, ...).
    Event,
    /// The plugin called Hexa (`remote.exec`, `ui.set-panel`, ...).
    Call,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TraceEntry {
    pub at: SystemTime,
    pub kind: TraceKind,
    pub name: String,
    /// The arguments, cut short.
    pub detail: String,
    pub result: Result<(), String>,
    /// How long it took; 0 for calls into Hexa, which return at once.
    pub micros: u64,
}

/// The last [`TRACE_LEN`] entries, oldest first.
#[derive(Debug, Default)]
pub struct Trace {
    entries: VecDeque<TraceEntry>,
}

impl Trace {
    pub fn push(&mut self, entry: TraceEntry) {
        if self.entries.len() == TRACE_LEN {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }

    pub fn entries(&self) -> Vec<TraceEntry> {
        self.entries.iter().cloned().collect()
    }
}

/// `text` cut to 120 characters, for a trace's detail.
pub fn short(text: &str) -> String {
    const MAX: usize = 120;
    match text.char_indices().nth(MAX) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: usize) -> TraceEntry {
        TraceEntry {
            at: SystemTime::UNIX_EPOCH,
            kind: TraceKind::Call,
            name: format!("call {n}"),
            detail: String::new(),
            result: Ok(()),
            micros: 0,
        }
    }

    #[test]
    fn trace_keeps_last_500() {
        let mut trace = Trace::default();
        for n in 0..520 {
            trace.push(entry(n));
        }
        let entries = trace.entries();
        assert_eq!(entries.len(), TRACE_LEN);
        assert_eq!(entries[0].name, "call 20");
        assert_eq!(entries[TRACE_LEN - 1].name, "call 519");
    }
}
