//! What plugins change about Hexa itself: its look, icons and pages, and
//! the clipboard. The app applies the first three; this keeps who asked
//! for what, so a plugin's changes go when it stops.

use std::collections::BTreeMap;
use std::path::PathBuf;

use gpui_kit::{ClipboardItem, Context};
use hexa_plugin_runtime::{
    CLIPBOARD_MAX, Event, Look, Page, PageChange, PageChanges, Permission, clipboard_read_event,
};

use super::{PluginHost, PluginHostEvent};

/// The store's key for "keep plugins from changing Hexa's look and pages".
const OFF_KEY: &str = "plugin_custom_off";

/// A page of the list at the left that a plugin shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginPage {
    pub plugin_id: String,
    pub plugin_name: String,
    pub tab: String,
    pub title: String,
    pub icon: String,
}

#[derive(Default)]
pub(super) struct Custom {
    /// By plugin, the latest last.
    looks: Vec<(String, Look)>,
    icons: Vec<(String, Vec<(String, PathBuf)>)>,
    pages: Vec<(String, PageChanges)>,
    /// The user turned all of it off.
    pub(super) off: bool,
    changed: bool,
}

/// Puts `value` last, or with `None` takes the plugin's away.
fn replace<T>(list: &mut Vec<(String, T)>, plugin_id: &str, value: Option<T>) -> bool {
    let before = list.len();
    list.retain(|(p, _)| p != plugin_id);
    let had = list.len() != before;
    let has = value.is_some();
    list.extend(value.map(|v| (plugin_id.to_string(), v)));
    had || has
}

impl Custom {
    pub(super) fn forget_plugin(&mut self, plugin_id: &str) {
        let gone = [
            replace(&mut self.looks, plugin_id, None),
            replace(&mut self.icons, plugin_id, None),
            replace(&mut self.pages, plugin_id, None),
        ];
        self.changed |= gone.contains(&true);
    }

    pub(super) fn set_look(&mut self, plugin_id: &str, look: Option<Look>) {
        self.changed |= replace(&mut self.looks, plugin_id, look);
    }

    pub(super) fn set_icons(&mut self, plugin_id: &str, icons: Vec<(String, PathBuf)>) {
        let icons = Some(icons).filter(|i| !i.is_empty());
        self.changed |= replace(&mut self.icons, plugin_id, icons);
    }

    pub(super) fn set_pages(&mut self, plugin_id: &str, pages: PageChanges) {
        let pages = Some(pages).filter(|p| *p != PageChanges::default());
        self.changed |= replace(&mut self.pages, plugin_id, pages);
    }
}

impl PluginHost {
    pub(super) fn load_custom(&mut self) {
        let off = self.store.setting(OFF_KEY).ok().flatten();
        self.custom.off = off.as_deref() == Some("1");
    }

    /// The look the plugins want, from the one that asked last.
    pub fn look(&self) -> Option<&Look> {
        if self.custom.off {
            return None;
        }
        self.custom.looks.last().map(|(_, look)| look)
    }

    /// The icons plugins replace: Lucide names and SVG files.
    pub fn icons(&self) -> BTreeMap<String, PathBuf> {
        if self.custom.off {
            return BTreeMap::new();
        }
        let all = self.custom.icons.iter().flat_map(|(_, icons)| icons);
        all.cloned().collect()
    }

    /// What plugins changed about one of Hexa's pages, and by which one.
    pub fn page_change(&self, page: Page) -> Option<(&str, &PageChange)> {
        if self.custom.off {
            return None;
        }
        self.custom.pages.iter().rev().find_map(|(plugin, pages)| {
            let change = pages.changes.iter().find(|c| c.page == page)?;
            Some((plugin.as_str(), change))
        })
    }

    /// The plugins' own pages whose tab is there to show.
    pub fn plugin_pages(&self) -> Vec<PluginPage> {
        if self.custom.off {
            return Vec::new();
        }
        self.custom
            .pages
            .iter()
            .flat_map(|(plugin, pages)| pages.new_pages.iter().map(move |page| (plugin, page)))
            .filter(|(plugin, page)| self.ui.tab(plugin, &page.tab).is_some())
            .map(|(plugin, page)| PluginPage {
                plugin_id: plugin.clone(),
                plugin_name: self.name_of(plugin),
                tab: page.tab.clone(),
                title: page.title.clone(),
                icon: page.icon.clone(),
            })
            .collect()
    }

    /// Whether plugins may change the look and pages, and whether any does.
    pub fn customizing(&self) -> (bool, bool) {
        let c = &self.custom;
        let any = !(c.looks.is_empty() && c.icons.is_empty() && c.pages.is_empty());
        (!c.off, any)
    }

    /// Lets plugins change the look and pages, or puts Hexa's own back.
    pub fn set_customizing(&mut self, on: bool, cx: &mut Context<Self>) {
        self.custom.off = !on;
        let saved = self.store.set_setting(OFF_KEY, (!on).then_some("1"));
        if let Err(err) = saved {
            eprintln!("hexa: saving the plugin look setting: {err:#}");
        }
        cx.emit(PluginHostEvent::CustomChanged);
        cx.notify();
    }

    pub(super) fn settle_custom(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.custom.changed) {
            cx.emit(PluginHostEvent::CustomChanged);
            cx.notify();
        }
    }

    pub(super) fn read_clipboard(&self, plugin_id: &str, request: u32, cx: &mut Context<Self>) {
        // Not while the user is in another program.
        let result = if cx.active_window().is_none() {
            Err("no Hexa window is in front".to_string())
        } else {
            let text = cx.read_from_clipboard().and_then(|item| item.text());
            match text {
                Some(text) if text.len() > CLIPBOARD_MAX => Err("it holds over 1 MB".into()),
                Some(text) => Ok(text),
                None => Err("it holds no text".into()),
            }
        };
        self.send_event(plugin_id, clipboard_read_event(request, result));
    }

    pub(super) fn write_clipboard(text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// The user copied text from a terminal.
    pub fn copied(&self, text: &str) {
        if text.len() <= CLIPBOARD_MAX {
            let event = Event::Copied(text.to_string());
            self.broadcast(Permission::ClipboardRead, &event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `gpui_kit` brings its own `test`; use the built-in one.
    use core::prelude::v1::test;

    #[test]
    fn the_last_look_wins_and_goes_with_its_plugin() {
        let look = |size| Look {
            font_size: Some(size),
            ..Default::default()
        };
        let mut custom = Custom::default();
        custom.set_look("a", Some(look(12.)));
        custom.set_look("b", Some(look(13.)));
        assert_eq!(custom.looks.last().unwrap().1, look(13.));
        custom.set_look("a", Some(look(14.)));
        assert_eq!(custom.looks.last().unwrap().1, look(14.));
        assert!(std::mem::take(&mut custom.changed));
        custom.forget_plugin("a");
        assert_eq!(custom.looks.last().unwrap().1, look(13.));
        assert!(std::mem::take(&mut custom.changed));
        custom.forget_plugin("a");
        assert!(!custom.changed);
    }
}
