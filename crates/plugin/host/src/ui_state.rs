//! What plugins show in the window: status bar items and panels, kept per
//! plugin, with panel updates limited to what the UI applies per second.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use hexa_plugin_runtime::{Effect, MenuItem, MenuPlace, PANEL_UPDATES_PER_SEC, Panel, StatusItem};

/// The shortest gap between two applied panel updates of one plugin.
const PANEL_GAP: Duration = Duration::from_millis(1000 / PANEL_UPDATES_PER_SEC as u64);

/// Where a page of widgets shows.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Panel,
    Tab,
}

#[derive(Default)]
struct PluginUi {
    name: String,
    status: BTreeMap<u8, StatusItem>,
    /// The panels shown, by id.
    panels: BTreeMap<String, Panel>,
    /// The tabs set, by id, whether or not a window shows them.
    tabs: BTreeMap<String, Panel>,
    menu: Vec<MenuItem>,
    /// The newest update per panel and tab not applied yet (`None` removes
    /// it).
    pending: BTreeMap<(Place, String), Option<Panel>>,
    last_applied: Option<Instant>,
}

#[derive(Default)]
pub struct UiState {
    plugins: HashMap<String, PluginUi>,
}

impl UiState {
    /// Records a status or panel effect; other effects are ignored. Panel
    /// updates wait for [`take_ready_panels`](Self::take_ready_panels).
    pub fn apply(&mut self, plugin_id: &str, plugin_name: &str, effect: &Effect) {
        let ui = self.plugins.entry(plugin_id.to_string()).or_default();
        ui.name = plugin_name.to_string();
        match effect {
            Effect::Status(slot, Some(item)) => {
                ui.status.insert(*slot, item.clone());
            }
            Effect::Status(slot, None) => {
                ui.status.remove(slot);
            }
            Effect::Panel(id, panel) => {
                ui.pending.insert((Place::Panel, id.clone()), panel.clone());
            }
            // A new tab is there at once, so it can be opened right away.
            Effect::Tab(id, Some(tab)) if !ui.tabs.contains_key(id) => {
                ui.tabs.insert(id.clone(), tab.clone());
            }
            Effect::Tab(id, tab) => {
                ui.pending.insert((Place::Tab, id.clone()), tab.clone());
            }
            Effect::Menu(items) => ui.menu = items.clone(),
            _ => {}
        }
    }

    /// Applies pending panel updates whose plugin hasn't had any applied in
    /// the last tenth of a second (the limit is per plugin, over all its
    /// panels). Returns how many plugins changed.
    pub fn take_ready_panels(&mut self, now: Instant) -> usize {
        let mut applied = 0;
        for ui in self.plugins.values_mut() {
            let ready = ui
                .last_applied
                .is_none_or(|last| now.saturating_duration_since(last) >= PANEL_GAP);
            if ready && !ui.pending.is_empty() {
                for ((place, id), page) in std::mem::take(&mut ui.pending) {
                    let pages = match place {
                        Place::Panel => &mut ui.panels,
                        Place::Tab => &mut ui.tabs,
                    };
                    match page {
                        Some(page) => pages.insert(id, page),
                        None => pages.remove(&id),
                    };
                }
                ui.last_applied = Some(now);
                applied += 1;
            }
        }
        applied
    }

    /// Every status item as (plugin id, slot, item), by plugin name, then
    /// slot.
    pub fn status_items(&self) -> Vec<(String, u8, StatusItem)> {
        let mut items: Vec<(&str, String, u8, StatusItem)> = self
            .plugins
            .iter()
            .flat_map(|(id, ui)| {
                ui.status
                    .iter()
                    .map(move |(slot, item)| (ui.name.as_str(), id.clone(), *slot, item.clone()))
            })
            .collect();
        items.sort_by(|a, b| (a.0, a.2).cmp(&(b.0, b.2)));
        items
            .into_iter()
            .map(|(_, id, slot, item)| (id, slot, item))
            .collect()
    }

    /// Every applied panel as (plugin id, panel), by plugin name, then
    /// panel id.
    pub fn panels(&self) -> Vec<(String, Panel)> {
        let mut panels: Vec<(&str, String, Panel)> = self
            .plugins
            .iter()
            .flat_map(|(id, ui)| {
                ui.panels
                    .values()
                    .map(move |panel| (ui.name.as_str(), id.clone(), panel.clone()))
            })
            .collect();
        panels.sort_by(|a, b| (a.0, &a.2.id).cmp(&(b.0, &b.2.id)));
        panels
            .into_iter()
            .map(|(_, id, panel)| (id, panel))
            .collect()
    }

    /// Every panel and tab, with the plugin's id.
    pub fn pages(&self) -> impl Iterator<Item = (&str, &Panel)> {
        self.plugins.iter().flat_map(|(id, ui)| {
            let pages = ui.panels.values().chain(ui.tabs.values());
            pages.map(move |page| (id.as_str(), page))
        })
    }

    pub fn tab(&self, plugin_id: &str, tab: &str) -> Option<&Panel> {
        self.plugins.get(plugin_id)?.tabs.get(tab)
    }

    /// Every menu item for `place` as (plugin id, plugin name, item), by
    /// plugin name.
    pub fn menu_items(&self, place: MenuPlace) -> Vec<(String, String, MenuItem)> {
        let mut items: Vec<(String, String, MenuItem)> = self
            .plugins
            .iter()
            .flat_map(|(id, ui)| {
                ui.menu
                    .iter()
                    .filter(move |item| item.place == place)
                    .map(move |item| (id.clone(), ui.name.clone(), item.clone()))
            })
            .collect();
        // Stable, so a plugin's own order is kept.
        items.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
        items
    }

    /// The plugin's name, for the panel picker.
    pub fn plugin_name(&self, plugin_id: &str) -> Option<&str> {
        self.plugins.get(plugin_id).map(|ui| ui.name.as_str())
    }

    pub fn remove_plugin(&mut self, plugin_id: &str) {
        self.plugins.remove(plugin_id);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn status(text: &str) -> Effect {
        Effect::Status(
            0,
            Some(StatusItem {
                text: text.into(),
                tooltip: None,
                opens_panel: None,
            }),
        )
    }

    #[test]
    fn a_tab_is_there_at_once_and_goes_when_cleared() {
        let start = Instant::now();
        let page = |title: &str| match panel(title) {
            Effect::Panel(_, page) => page,
            _ => None,
        };
        let mut ui = UiState::default();
        ui.apply("a", "A", &Effect::Tab("t".into(), page("one")));
        assert_eq!(ui.tab("a", "t").unwrap().title, "one");
        ui.apply("a", "A", &Effect::Tab("t".into(), page("two")));
        assert_eq!(ui.take_ready_panels(start), 1);
        assert_eq!(ui.tab("a", "t").unwrap().title, "two");
        assert!(ui.panels().is_empty());
        ui.apply("a", "A", &Effect::Tab("t".into(), None));
        ui.take_ready_panels(start + Duration::from_secs(1));
        assert!(ui.tab("a", "t").is_none());
    }

    #[test]
    fn menu_items_go_by_place_and_leave_with_the_plugin() {
        let item = |id: &str, place| MenuItem {
            id: id.into(),
            label: id.into(),
            place,
        };
        let mut ui = UiState::default();
        let items = vec![item("x", MenuPlace::Host), item("y", MenuPlace::Toolbar)];
        ui.apply("b", "B", &Effect::Menu(items.clone()));
        ui.apply("a", "A", &Effect::Menu(items));
        let host: Vec<String> = ui
            .menu_items(MenuPlace::Host)
            .into_iter()
            .map(|(plugin, _, item)| format!("{plugin}/{}", item.id))
            .collect();
        assert_eq!(host, ["a/x", "b/x"]);
        ui.apply("b", "B", &Effect::Menu(Vec::new()));
        ui.remove_plugin("a");
        assert!(ui.menu_items(MenuPlace::Toolbar).is_empty());
    }

    fn panel(title: &str) -> Effect {
        panel_in("main", title)
    }

    fn panel_in(id: &str, title: &str) -> Effect {
        Effect::Panel(
            id.into(),
            Some(Panel {
                id: id.into(),
                title: title.into(),
                widgets: Vec::new(),
            }),
        )
    }

    #[core::prelude::v1::test]
    fn status_items_sorted_by_plugin_then_slot() {
        let mut ui = UiState::default();
        ui.apply("z", "Zeta", &status("z0"));
        ui.apply(
            "a",
            "Alpha",
            &Effect::Status(
                2,
                Some(StatusItem {
                    text: "a2".into(),
                    tooltip: None,
                    opens_panel: None,
                }),
            ),
        );
        ui.apply("a", "Alpha", &status("a0"));
        let texts: Vec<String> = ui
            .status_items()
            .into_iter()
            .map(|(_, _, item)| item.text)
            .collect();
        assert_eq!(texts, ["a0", "a2", "z0"]);
        ui.apply("a", "Alpha", &Effect::Status(0, None));
        assert_eq!(ui.status_items().len(), 2);
    }

    #[core::prelude::v1::test]
    fn panel_flood_applies_at_most_10_per_second_keeping_last() {
        let t0 = Instant::now();
        let mut ui = UiState::default();
        let mut applied = 0;
        for i in 0..500u64 {
            let now = t0 + Duration::from_millis(2 * i);
            ui.apply("p", "P", &panel(&format!("p{i}")));
            if i % 5 == 0 {
                applied += ui.take_ready_panels(now);
            }
        }
        assert!(applied <= 10, "{applied} panels applied in one second");
        ui.take_ready_panels(t0 + Duration::from_millis(1100));
        assert_eq!(ui.panels()[0].1.title, "p499");
    }

    #[core::prelude::v1::test]
    fn removing_plugin_clears_its_ui() {
        let now = Instant::now();
        let mut ui = UiState::default();
        ui.apply("p", "P", &status("x"));
        ui.apply("p", "P", &panel("t"));
        ui.take_ready_panels(now);
        ui.remove_plugin("p");
        assert!(ui.status_items().is_empty());
        assert!(ui.panels().is_empty());
    }

    #[core::prelude::v1::test]
    fn several_panels_by_plugin_name_then_id() {
        let now = Instant::now();
        let mut ui = UiState::default();
        ui.apply("z", "Zeta", &panel_in("main", "z"));
        ui.apply("a", "Alpha", &panel_in("logs", "a-logs"));
        ui.apply("a", "Alpha", &panel_in("disks", "a-disks"));
        ui.take_ready_panels(now);
        let titles: Vec<String> = ui.panels().into_iter().map(|(_, p)| p.title).collect();
        assert_eq!(titles, ["a-disks", "a-logs", "z"]);
        ui.apply("a", "Alpha", &Effect::Panel("logs".into(), None));
        ui.take_ready_panels(now + Duration::from_secs(1));
        let titles: Vec<String> = ui.panels().into_iter().map(|(_, p)| p.title).collect();
        assert_eq!(titles, ["a-disks", "z"]);
    }
}
