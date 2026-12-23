//! `appearance` and `pages`: how Hexa looks.

use crate::runtime::bindings::hexa::plugin::{appearance, pages};
use crate::runtime::{Effect, State};
use crate::{
    Look, NewPage, Page, PageChange, PageChanges, Permission, UiColors, check_icons, check_look,
    check_pages,
};

impl appearance::Host for State {
    fn set_backdrop(&mut self, backdrop: appearance::Backdrop, opacity: f32) -> Result<(), String> {
        let detail = format!("{backdrop:?} {opacity}");
        self.traced("appearance.set-backdrop", detail, |this| {
            this.allowed(Permission::Appearance)?;
            let opacity = crate::plugin_opacity(opacity)?;
            let backdrop = match backdrop {
                appearance::Backdrop::Opaque => crate::Backdrop::Opaque,
                appearance::Backdrop::Transparent => crate::Backdrop::Transparent,
                appearance::Backdrop::Blurred => crate::Backdrop::Blurred,
                appearance::Backdrop::Mica => crate::Backdrop::Mica,
                appearance::Backdrop::MicaAlt => crate::Backdrop::MicaAlt,
            };
            this.effects.push(Effect::SetBackdrop { backdrop, opacity });
            Ok(())
        })
    }

    fn set_look(&mut self, look: appearance::Look) -> Result<(), String> {
        self.traced("appearance.set-look", String::new(), |this| {
            this.allowed(Permission::Appearance)?;
            let look = Look {
                dark: look.dark.map(ui_colors),
                light: look.light.map(ui_colors),
                font: look.font,
                font_size: look.font_size,
                radius: look.radius,
                terminal_font: look.terminal_font,
                terminal_font_size: look.terminal_font_size,
                terminal_scheme: look.terminal_scheme,
            };
            check_look(&look)?;
            this.effects.push(Effect::Look(Some(Box::new(look))));
            Ok(())
        })
    }

    fn clear_look(&mut self) {
        self.note("appearance.clear-look", String::new());
        if self.allowed(Permission::Appearance).is_ok() {
            self.effects.push(Effect::Look(None));
        }
    }

    fn set_icons(&mut self, icons: Vec<(String, String)>) -> Result<(), String> {
        let detail = format!("{} icons", icons.len());
        self.traced("appearance.set-icons", detail, |this| {
            this.allowed(Permission::Appearance)?;
            let root = this
                .plugin_dir()
                .ok_or_else(|| "icons are unavailable here".to_string())?;
            let icons = check_icons(root, icons)?;
            this.effects.push(Effect::Icons(icons));
            Ok(())
        })
    }
}

pub(super) fn ui_colors(c: appearance::UiColors) -> UiColors {
    UiColors {
        background: c.background,
        text: c.text,
        muted_text: c.muted_text,
        sidebar: c.sidebar,
        title_bar: c.title_bar,
        surface: c.surface,
        menu: c.menu,
        border: c.border,
        accent: c.accent,
        accent_text: c.accent_text,
    }
}

impl pages::Host for State {
    fn customize(
        &mut self,
        changes: Vec<pages::PageChange>,
        new_pages: Vec<pages::NewPage>,
    ) -> Result<(), String> {
        let detail = format!("{} changes, {} new", changes.len(), new_pages.len());
        self.traced("pages.customize", detail, |this| {
            this.allowed(Permission::Pages)?;
            let pages = PageChanges {
                changes: changes
                    .into_iter()
                    .map(|c| PageChange {
                        page: match c.page {
                            pages::Page::Hosts => Page::Hosts,
                            pages::Page::Keychain => Page::Keychain,
                            pages::Page::PortForwarding => Page::PortForwarding,
                            pages::Page::Snippets => Page::Snippets,
                            pages::Page::KnownHosts => Page::KnownHosts,
                            pages::Page::Logs => Page::Logs,
                        },
                        hidden: c.hidden,
                        title: c.title,
                        icon: c.icon,
                        replaced_by: c.replaced_by,
                    })
                    .collect(),
                new_pages: new_pages
                    .into_iter()
                    .map(|p| NewPage {
                        tab: p.tab,
                        title: p.title,
                        icon: p.icon,
                    })
                    .collect(),
            };
            check_pages(&pages)?;
            let tabs = pages.changes.iter().filter_map(|c| c.replaced_by.as_ref());
            if let Some(missing) = tabs
                .chain(pages.new_pages.iter().map(|p| &p.tab))
                .find(|tab| !this.tabs.contains(*tab))
            {
                return Err(format!("there is no tab {missing:?}; set it first"));
            }
            this.effects.push(Effect::Pages(pages));
            Ok(())
        })
    }
}
