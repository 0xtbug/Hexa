//! Terminal output for plugins that watch a session: escapes stripped,
//! batched per session every 100 ms, at most 64 KB per batch.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Receives a session's output as the terminal gets it; the terminal
/// crate's `OutputTap` has the same type.
pub type OutputTap = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// How long output gathers before it is sent.
pub const BATCH: Duration = Duration::from_millis(100);

/// The most text one event carries; older text beyond it is dropped.
pub const MAX_BATCH: usize = 64 * 1024;

/// The text without escape sequences: CSI (`ESC [ … final`), OSC
/// (`ESC ] … BEL` or `ESC \`) and two-byte `ESC x` go, as do C0 controls
/// other than newline and tab, and `\r\n` becomes `\n`.
pub fn strip_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    // Parameters and intermediates, then one final byte.
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' | '\t' => out.push(c),
            c if c.is_control() && (c as u32) < 0x20 => {}
            '\x7f' => {}
            c => out.push(c),
        }
    }
    out
}

/// A session's output since its last batch was sent.
struct Batch {
    since: Instant,
    bytes: Vec<u8>,
    /// Older bytes dropped to keep the batch within [`MAX_BATCH`].
    skipped: usize,
}

/// Output per session, waiting for its batch time.
#[derive(Default)]
pub struct OutputBuffer {
    batches: HashMap<u64, Batch>,
}

impl OutputBuffer {
    pub fn push(&mut self, session: u64, bytes: &[u8]) {
        self.push_at(session, bytes, Instant::now());
    }

    pub fn push_at(&mut self, session: u64, bytes: &[u8], now: Instant) {
        if bytes.is_empty() {
            return;
        }
        let batch = self.batches.entry(session).or_insert_with(|| Batch {
            since: now,
            bytes: Vec::new(),
            skipped: 0,
        });
        batch.bytes.extend_from_slice(bytes);
        if batch.bytes.len() > MAX_BATCH {
            let over = batch.bytes.len() - MAX_BATCH;
            batch.bytes.drain(..over);
            batch.skipped += over;
        }
    }

    /// The batches whose time has come, as text.
    pub fn take_ready(&mut self, now: Instant) -> Vec<(u64, String)> {
        let due: Vec<u64> = self
            .batches
            .iter()
            .filter(|(_, b)| now.duration_since(b.since) >= BATCH)
            .map(|(session, _)| *session)
            .collect();
        let mut ready = Vec::new();
        for session in due {
            let Some(batch) = self.batches.remove(&session) else {
                continue;
            };
            let mut text = String::new();
            if batch.skipped > 0 {
                text.push_str(&format!("[… {} bytes skipped]\n", batch.skipped));
            }
            text.push_str(&strip_escapes(&String::from_utf8_lossy(&batch.bytes)));
            ready.push((session, text));
        }
        ready.sort_by_key(|(session, _)| *session);
        ready
    }

    pub fn drop_session(&mut self, session: u64) {
        self.batches.remove(&session);
    }
}

/// Which plugins watch which session, and their output waiting to be sent.
#[derive(Default)]
pub struct Watchers {
    by_session: HashMap<u64, BTreeSet<String>>,
    /// Shared with the taps on the terminals.
    buffer: Arc<Mutex<OutputBuffer>>,
    /// Sessions someone watches, for the taps to check without the map.
    live: Arc<Mutex<HashSet<u64>>>,
}

impl Watchers {
    pub fn watch(&mut self, plugin_id: &str, session: u64) {
        self.by_session
            .entry(session)
            .or_default()
            .insert(plugin_id.to_string());
        self.sync_live();
    }

    pub fn unwatch(&mut self, plugin_id: &str, session: u64) {
        if let Some(plugins) = self.by_session.get_mut(&session) {
            plugins.remove(plugin_id);
        }
        self.sync_live();
    }

    pub fn is_watching(&self, plugin_id: &str, session: u64) -> bool {
        self.by_session
            .get(&session)
            .is_some_and(|plugins| plugins.contains(plugin_id))
    }

    /// Ends every watch of a stopped or removed plugin.
    pub fn forget_plugin(&mut self, plugin_id: &str) {
        for plugins in self.by_session.values_mut() {
            plugins.remove(plugin_id);
        }
        self.sync_live();
    }

    /// A session closed.
    pub fn forget_session(&mut self, session: u64) {
        self.by_session.remove(&session);
        self.sync_live();
    }

    /// Sessions some plugin watches; the app taps exactly these.
    pub fn sessions(&self) -> HashSet<u64> {
        self.by_session.keys().copied().collect()
    }

    /// Drops sessions nobody watches, with their unsent output.
    fn sync_live(&mut self) {
        self.by_session.retain(|_, plugins| !plugins.is_empty());
        let sessions = self.sessions();
        if let Ok(mut buffer) = self.buffer.lock() {
            let gone: Vec<u64> = buffer
                .batches
                .keys()
                .filter(|s| !sessions.contains(s))
                .copied()
                .collect();
            for session in gone {
                buffer.drop_session(session);
            }
        }
        if let Ok(mut live) = self.live.lock() {
            *live = sessions;
        }
    }

    /// What the app puts on the session's terminal. Output arriving while
    /// nobody watches the session is dropped.
    pub fn tap(&self, session: u64) -> OutputTap {
        let buffer = self.buffer.clone();
        let live = self.live.clone();
        Arc::new(move |bytes: &[u8]| {
            let watched = live.lock().is_ok_and(|live| live.contains(&session));
            if watched && let Ok(mut buffer) = buffer.lock() {
                buffer.push(session, bytes);
            }
        })
    }

    /// Ready batches, one per watching plugin: plugin id, session, text.
    pub fn take_ready(&mut self, now: Instant) -> Vec<(String, u64, String)> {
        let ready = match self.buffer.lock() {
            Ok(mut buffer) => buffer.take_ready(now),
            Err(_) => return Vec::new(),
        };
        let mut out = Vec::new();
        for (session, text) in ready {
            for plugin in self.by_session.get(&session).into_iter().flatten() {
                out.push((plugin.clone(), session, text.clone()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn strips_colors_and_titles() {
        assert_eq!(
            strip_escapes("\x1b[31mred\x1b[0m\r\n\x1b]0;title\x07ok"),
            "red\nok"
        );
        assert_eq!(strip_escapes("a\x1b]2;t\x1b\\b\x1b=c\x07\td"), "abc\td");
    }

    #[test]
    fn batches_per_100ms() {
        let start = Instant::now();
        let mut buffer = OutputBuffer::default();
        buffer.push_at(7, b"one ", start);
        buffer.push_at(7, b"two", start + Duration::from_millis(50));
        assert!(
            buffer
                .take_ready(start + Duration::from_millis(99))
                .is_empty()
        );
        assert_eq!(
            buffer.take_ready(start + Duration::from_millis(100)),
            vec![(7, "one two".to_string())]
        );
        assert!(buffer.take_ready(start + Duration::from_secs(1)).is_empty());
    }

    #[test]
    fn caps_at_64k() {
        let start = Instant::now();
        let mut buffer = OutputBuffer::default();
        buffer.push_at(7, &vec![b'x'; 70_000], start);
        let ready = buffer.take_ready(start + BATCH);
        let (session, text) = &ready[0];
        assert_eq!(*session, 7);
        let (marker, rest) = text.split_once('\n').unwrap();
        assert_eq!(marker, "[… 4464 bytes skipped]");
        assert_eq!(rest.len(), MAX_BATCH);
    }

    #[test]
    fn closed_session_drops_buffer() {
        let start = Instant::now();
        let mut buffer = OutputBuffer::default();
        buffer.push_at(7, b"hi", start);
        buffer.drop_session(7);
        assert!(buffer.take_ready(start + BATCH).is_empty());
    }

    #[test]
    fn output_goes_to_each_watcher() {
        let mut watchers = Watchers::default();
        watchers.watch("a", 7);
        watchers.watch("b", 7);
        watchers.watch("a", 8);
        assert_eq!(watchers.sessions(), HashSet::from([7, 8]));
        (watchers.tap(7))(b"hi\r\n");
        let ready = watchers.take_ready(Instant::now() + BATCH);
        assert_eq!(
            ready,
            vec![
                ("a".to_string(), 7, "hi\n".to_string()),
                ("b".to_string(), 7, "hi\n".to_string()),
            ]
        );
    }

    #[test]
    fn unwatch_drops_unsent_output() {
        let mut watchers = Watchers::default();
        watchers.watch("a", 7);
        (watchers.tap(7))(b"secret");
        watchers.unwatch("a", 7);
        assert!(watchers.sessions().is_empty());
        assert!(watchers.take_ready(Instant::now() + BATCH).is_empty());
        // A tap left on the terminal after the last watcher left adds nothing.
        (watchers.tap(7))(b"more");
        assert!(watchers.take_ready(Instant::now() + BATCH).is_empty());
    }

    #[test]
    fn forgetting_a_plugin_or_session() {
        let mut watchers = Watchers::default();
        watchers.watch("a", 7);
        watchers.watch("b", 8);
        watchers.forget_plugin("a");
        assert_eq!(watchers.sessions(), HashSet::from([8]));
        watchers.forget_session(8);
        assert!(watchers.sessions().is_empty());
        assert!(!watchers.is_watching("b", 8));
    }
}
