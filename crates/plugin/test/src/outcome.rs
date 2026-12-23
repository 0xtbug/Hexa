//! What the user does, and what the plugin did.

use std::collections::BTreeMap;

use hexa_plugin_runtime::{CommandSpec, Event};
use serde_json::Value;

use super::{
    Backdrop, DecorChange, Fetch, ForwardInfo, Harness, HostEntry, Level, Panel, SnippetInfo,
    StatusItem, TraceEntry, WorldState, panel_value,
};

impl Harness {
    /// Sessions a password was typed into, in order.
    pub fn passwords_sent(&self) -> Vec<u64> {
        self.passwords_sent.clone()
    }

    /// Sessions the plugin watches now.
    pub fn watched(&self) -> Vec<u64> {
        self.watched.clone()
    }

    /// Every sync that succeeded: group, `via` session and entries.
    pub fn synced(&self) -> Vec<(String, Option<u64>, Vec<HostEntry>)> {
        self.synced.clone()
    }

    /// The last `appearance.set-backdrop`, with its opacity as Hexa would
    /// use it (raised to 0.5).
    pub fn backdrop(&self) -> Option<(Backdrop, f32)> {
        self.backdrop
    }

    /// Text the plugin typed into each session, in order.
    pub fn typed(&self) -> Vec<(u64, String)> {
        self.typed.clone()
    }

    /// Every request the plugin sent, in order.
    pub fn fetches(&self) -> Vec<Fetch> {
        self.fetches.clone()
    }

    /// Files saved through the save dialog: name and bytes.
    pub fn saved_files(&self) -> Vec<(String, Vec<u8>)> {
        self.saved_files.clone()
    }

    /// What the server's file holds now; `None` without one.
    pub fn remote_file_data(&self, session: u64, path: &str) -> Option<Vec<u8>> {
        self.servers.file(session, path)
    }

    /// The rules as the plugin left them.
    pub fn forwards(&self) -> Vec<ForwardInfo> {
        self.servers.forwards.clone()
    }

    /// The snippets as the plugin left them.
    pub fn snippets(&self) -> Vec<SnippetInfo> {
        self.servers.snippets.clone()
    }

    /// The plugin's private folder (`files`).
    pub fn files_dir(&self) -> std::path::PathBuf {
        self.dir.path().join("files")
    }

    /// One frame for a plugin that draws decorations.
    pub fn tick(&mut self, state: WorldState) {
        self.call(|i| i.call_tick(state));
    }

    pub fn run_command(&mut self, id: &str) {
        self.call(|i| i.call_run_command(id));
    }

    pub fn click(&mut self, id: &str) {
        self.call(|i| i.call_event(Event::Click(id.to_string())));
    }

    pub fn toggle(&mut self, id: &str, on: bool) {
        self.call(|i| i.call_event(Event::Toggled((id.to_string(), on))));
    }

    pub fn input(&mut self, id: &str, value: &str) {
        self.call(|i| i.call_event(Event::InputChanged((id.to_string(), value.to_string()))));
    }

    pub fn status_click(&mut self, slot: u8) {
        self.call(|i| i.call_event(Event::StatusClicked(slot)));
    }

    /// Answers the newest open confirm dialog; does nothing without one.
    pub fn answer_confirm(&mut self, yes: bool) {
        if let Some(id) = self.confirm.take() {
            self.call(|i| i.call_event(Event::Confirmed((id, yes))));
        }
    }

    /// Answers the newest open prompt; `None` cancels it.
    pub fn answer_prompt(&mut self, value: Option<&str>) {
        if let Some(id) = self.prompt.take() {
            let value = value.map(str::to_string);
            self.call(|i| i.call_event(Event::Prompted((id, value))));
        }
    }

    pub fn status_text(&self, slot: u8) -> Option<String> {
        self.status.get(&slot).map(|item| item.text.clone())
    }

    pub fn status(&self, slot: u8) -> Option<StatusItem> {
        self.status.get(&slot).cloned()
    }

    /// The panel `main` (what `PanelBuilder` shows), or else the first by
    /// id.
    pub fn panel(&self) -> Option<Panel> {
        self.panels
            .get("main")
            .or_else(|| self.panels.values().next())
            .cloned()
    }

    /// The panel with this id.
    pub fn panel_by_id(&self, id: &str) -> Option<Panel> {
        self.panels.get(id).cloned()
    }

    /// The ids of the panels shown now.
    pub fn panel_ids(&self) -> Vec<String> {
        self.panels.keys().cloned().collect()
    }

    /// [`Harness::panel`] as pretty JSON with sorted keys, for snapshot
    /// tests; `null` without a panel.
    pub fn panel_json(&self) -> String {
        let value = self.panel().as_ref().map_or(Value::Null, panel_value);
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }

    pub fn notifications(&self) -> Vec<(Level, String)> {
        self.notifications.clone()
    }

    /// The plugin's log: its `host.log` lines, stdout and stderr, and every
    /// command it ran.
    pub fn log_lines(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("plugin.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The commands the plugin ran: session label and command.
    pub fn execs(&self) -> Vec<(String, String)> {
        self.execs.clone()
    }

    /// The palette commands it registered.
    pub fn commands(&self) -> Vec<CommandSpec> {
        self.commands.clone()
    }

    /// Every decoration change, oldest first.
    pub fn decor(&self) -> Vec<DecorChange> {
        self.decor.clone()
    }

    /// The values it stored.
    pub fn stored(&self) -> BTreeMap<String, Vec<u8>> {
        self.kv.clone()
    }

    /// The plugin's recent calls, as the inspector shows them.
    pub fn trace(&self) -> Vec<TraceEntry> {
        self.instance
            .trace()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries()
    }

    /// Why the plugin was stopped (a trap, or a time or memory limit), if
    /// it was.
    pub fn stopped(&self) -> Option<String> {
        self.stopped.clone()
    }
}
