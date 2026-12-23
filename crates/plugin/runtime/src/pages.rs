//! What a plugin does to the list of pages at the left with
//! `pages.customize`.

use crate::look::valid_icon_name;
use crate::ui::valid_panel_id;

/// Pages of its own one plugin may add.
pub const NEW_PAGES_MAX: usize = 4;
const TITLE_MAX: usize = 40;

/// Hexa's pages a plugin may change. Plugins and Settings aren't here, so
/// the user can always get to them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Hosts,
    Keychain,
    PortForwarding,
    Snippets,
    KnownHosts,
    Logs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageChange {
    pub page: Page,
    pub hidden: bool,
    pub title: Option<String>,
    pub icon: Option<String>,
    /// The plugin's tab shown in the page's place.
    pub replaced_by: Option<String>,
}

/// A page of the plugin's own, showing one of its tabs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPage {
    pub tab: String,
    pub title: String,
    pub icon: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageChanges {
    pub changes: Vec<PageChange>,
    pub new_pages: Vec<NewPage>,
}

fn check_title(title: &str) -> Result<(), String> {
    let ok = !title.trim().is_empty()
        && title.chars().count() <= TITLE_MAX
        && !title.chars().any(char::is_control);
    ok.then_some(())
        .ok_or_else(|| format!("page titles are one line of 1 to {TITLE_MAX} characters"))
}

fn check_icon(icon: &str) -> Result<(), String> {
    valid_icon_name(icon)
        .then_some(())
        .ok_or_else(|| format!("{icon:?} is not a Lucide icon name"))
}

fn check_tab(tab: &str) -> Result<(), String> {
    valid_panel_id(tab)
        .then_some(())
        .ok_or_else(|| format!("{tab:?} is not a tab's id"))
}

pub fn check_pages(pages: &PageChanges) -> Result<(), String> {
    for (ix, change) in pages.changes.iter().enumerate() {
        if pages.changes[..ix].iter().any(|c| c.page == change.page) {
            return Err("a page is listed twice".into());
        }
        if change.hidden && change.page == Page::Hosts {
            return Err("the Hosts page can't be hidden".into());
        }
        change.title.as_deref().map(check_title).transpose()?;
        change.icon.as_deref().map(check_icon).transpose()?;
        change.replaced_by.as_deref().map(check_tab).transpose()?;
    }
    if pages.new_pages.len() > NEW_PAGES_MAX {
        return Err(format!("at most {NEW_PAGES_MAX} new pages"));
    }
    for page in &pages.new_pages {
        check_title(&page.title)?;
        check_icon(&page.icon)?;
        check_tab(&page.tab)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(page: Page) -> PageChange {
        PageChange {
            page,
            hidden: false,
            title: None,
            icon: None,
            replaced_by: None,
        }
    }

    fn changes(changes: Vec<PageChange>) -> PageChanges {
        PageChanges {
            changes,
            new_pages: Vec::new(),
        }
    }

    #[test]
    fn hosts_stays_on_the_list() {
        let hide = |page| {
            check_pages(&changes(vec![PageChange {
                hidden: true,
                ..change(page)
            }]))
        };
        assert!(hide(Page::Snippets).is_ok());
        assert!(hide(Page::Hosts).is_err());
    }

    #[test]
    fn changes_are_checked() {
        let bad = |c: PageChange| check_pages(&changes(vec![c])).is_err();
        assert!(bad(PageChange {
            title: Some(String::new()),
            ..change(Page::Logs)
        }));
        assert!(bad(PageChange {
            icon: Some("No Icon".into()),
            ..change(Page::Logs)
        }));
        assert!(bad(PageChange {
            replaced_by: Some("A b".into()),
            ..change(Page::Logs)
        }));
        assert!(check_pages(&changes(vec![change(Page::Logs), change(Page::Logs)])).is_err());
        let page = NewPage {
            tab: "notes".into(),
            title: "Notes".into(),
            icon: "book".into(),
        };
        let with = |n| PageChanges {
            changes: Vec::new(),
            new_pages: vec![page.clone(); n],
        };
        assert!(check_pages(&with(4)).is_ok());
        assert!(check_pages(&with(5)).is_err());
    }
}
