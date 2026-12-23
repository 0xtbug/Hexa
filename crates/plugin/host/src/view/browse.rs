//! The catalog on the Plugins page: searching it, its categories, and a card
//! for each plugin.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::{t, tf};
use hexa_theme::ui;

use super::PluginsView;
use crate::catalog::CatalogStatus;
use crate::{CatalogEntry, Category, SUPPORTED_APIS, newer, valid_icon_name};

/// The category of `entry`; one this Hexa doesn't know counts as other.
pub(super) fn category(entry: &CatalogEntry) -> Category {
    Category::parse(&entry.category).unwrap_or(Category::Other)
}

/// The plugins in `only` (or any category) that have every word of `query`
/// in their name, description, category, author or id. Those named by it
/// come first, then by name.
fn found(entries: &[CatalogEntry], query: &str, only: Option<Category>) -> Vec<CatalogEntry> {
    let query = query.trim().to_lowercase();
    let mut hits: Vec<&CatalogEntry> = entries
        .iter()
        .filter(|e| only.is_none_or(|c| category(e) == c))
        .filter(|e| {
            let text = format!(
                "{} {} {} {} {} {}",
                e.name,
                e.description,
                e.category,
                category(e).label(),
                e.author,
                e.id
            )
            .to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        })
        .collect();
    hits.sort_by_key(|e| {
        let name = e.name.to_lowercase();
        let rank = if name.starts_with(&query) {
            0
        } else if name.contains(&query) {
            1
        } else {
            2
        };
        (rank, name)
    });
    hits.into_iter().cloned().collect()
}

/// The Lucide icon a plugin names, or a puzzle piece.
pub(super) fn icon(entry: &CatalogEntry, cx: &App) -> Icon {
    let path = format!("icons/{}.svg", entry.icon);
    let there =
        valid_icon_name(&entry.icon) && matches!(cx.asset_source().load(&path), Ok(Some(_)));
    if there {
        Icon::empty().path(path)
    } else {
        Icon::new(IconName::Puzzle)
    }
}

/// The square with the plugin's icon.
pub(super) fn tile(entry: &CatalogEntry, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .size(rems(2.25))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.radius_lg)
        .bg(theme.info)
        .text_color(theme.info_foreground)
        .child(icon(entry, cx))
}

/// "version · author" under a plugin's name.
pub(super) fn byline(entry: &CatalogEntry) -> String {
    if entry.author.is_empty() {
        entry.version.clone()
    } else {
        format!("{} · {}", entry.version, entry.author)
    }
}

impl PluginsView {
    pub(super) fn open_detail(&mut self, id: String, cx: &mut Context<Self>) {
        self.host.update(cx, |host, cx| host.load_page(&id, cx));
        self.detail = Some(id);
        cx.notify();
    }

    /// Install, Update, or why there is neither.
    pub(super) fn render_action(&self, entry: &CatalogEntry, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let note = |text: String| {
            div()
                .flex_shrink_0()
                .text_xs()
                .text_color(muted)
                .child(text)
                .into_any_element()
        };
        let host = self.host.read(cx);
        if !SUPPORTED_APIS.contains(&entry.api.as_str()) {
            return note(
                t(
                    "Needs another version of Hexa",
                    "Butuh versi Hexa yang lain",
                )
                .into(),
            );
        }
        let installed = host
            .installed()
            .iter()
            .find(|p| p.manifest.id == entry.id)
            .map(|p| p.manifest.version.clone());
        if installed
            .as_deref()
            .is_some_and(|v| !newer(&entry.version, v))
        {
            return note(t("Installed", "Terpasang").into());
        }
        let downloading = host.catalog().is_downloading(&entry.id);
        let kept = host.update_kept(&entry.id);
        let label = match (downloading, installed.is_some()) {
            (true, _) => t("Downloading…", "Mengunduh…").to_string(),
            (false, true) => tf!("Update to {}", "Perbarui ke {}", entry.version),
            (false, false) => t("Install", "Pasang").to_string(),
        };
        let id = entry.id.clone();
        h_flex()
            .flex_shrink_0()
            .gap_2()
            .when(kept, |this| {
                this.child(note(
                    t(
                        "Updates when Hexa restarts",
                        "Diperbarui saat Hexa dibuka ulang",
                    )
                    .into(),
                ))
            })
            .child(
                Button::new(ElementId::Name(format!("catalog-get-{id}").into()))
                    .small()
                    .primary()
                    .label(label)
                    .disabled(downloading)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // The card behind the button opens the details.
                        cx.stop_propagation();
                        this.get_from_catalog(id.clone(), window, cx);
                    })),
            )
            .into_any_element()
    }

    /// The search field, the categories, and the plugins that match.
    pub(super) fn render_catalog(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let catalog = self.host.read(cx).catalog();
        let loading = *catalog.status() == CatalogStatus::Loading;
        let listed = catalog.index().is_some();
        let status = match catalog.status() {
            CatalogStatus::Loading => t("Checking the catalog…", "Memeriksa katalog…").to_string(),
            CatalogStatus::Failed(why) => tf!(
                "Couldn't check the catalog: {}",
                "Gagal memeriksa katalog: {}",
                why
            ),
            CatalogStatus::Idle if !listed => t(
                "The catalog hasn't been checked yet.",
                "Katalog belum diperiksa.",
            )
            .to_string(),
            CatalogStatus::Idle => t(
                "Every plugin here is built from source by the catalog and signed.",
                "Setiap plugin di sini dibuat dari source oleh katalog dan ditandatangani.",
            )
            .to_string(),
        };
        let entries: Vec<CatalogEntry> = catalog
            .index()
            .map(|i| i.plugins.clone())
            .unwrap_or_default();
        let used: Vec<Category> = Category::ALL
            .into_iter()
            .filter(|c| entries.iter().any(|e| category(e) == *c))
            .collect();
        // The category may have gone with an index refresh.
        let only = self.category.filter(|c| used.contains(c));
        let query = self.search.read(cx).value().to_string();
        let hits = found(&entries, &query, only);
        let none = listed && hits.is_empty();
        let cards: Vec<AnyElement> = hits.iter().map(|e| self.render_card(e, cx)).collect();
        let mut chips = vec![self.render_chip(None, only, cx)];
        chips.extend(
            used.into_iter()
                .map(|c| self.render_chip(Some(c), only, cx)),
        );
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.search).prefix(Icon::new(IconName::Search))),
                    )
                    .child(
                        Button::new("catalog-refresh")
                            .small()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .label(t("Check for updates", "Cek pembaruan"))
                            .disabled(loading)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.host.update(cx, |host, cx| host.refresh_catalog(cx));
                            })),
                    ),
            )
            .when(chips.len() > 1, |this| {
                this.child(h_flex().flex_wrap().gap_2().children(chips))
            })
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(status),
            )
            .when(none, |this| {
                this.child(
                    div()
                        .py_6()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(t("No plugin matches.", "Tidak ada plugin yang cocok.")),
                )
            })
            .child(v_flex().gap_3().children(cards))
            .into_any_element()
    }

    fn render_chip(
        &self,
        chip: Option<Category>,
        selected: Option<Category>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = chip.map_or("all", Category::as_str);
        Button::new(ElementId::Name(format!("catalog-category-{name}").into()))
            .small()
            .outline()
            .selected(chip == selected)
            .label(chip.map_or(t("All", "Semua"), Category::label))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.category = chip;
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_card(&self, entry: &CatalogEntry, cx: &mut Context<Self>) -> AnyElement {
        let action = self.render_action(entry, cx);
        let theme = cx.theme();
        let id = entry.id.clone();
        h_flex()
            .id(ElementId::Name(format!("catalog-card-{id}").into()))
            .gap_3()
            .p_3()
            .rounded(theme.radius_lg)
            .bg(theme.secondary)
            .hover(|this| this.bg(theme.secondary_hover))
            .cursor_pointer()
            .child(tile(entry, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(byline(entry)),
                            ),
                    )
                    .child(div().text_sm().child(entry.description.clone())),
            )
            .child(action)
            .on_click(cx.listener(move |this, _, _, cx| this.open_detail(id.clone(), cx)))
            .into_any_element()
    }
}

/// The button that leads back from a plugin's page.
pub(super) fn back(cx: &mut Context<PluginsView>) -> Button {
    Button::new("plugin-page-back")
        .small()
        .ghost()
        .icon(IconName::ArrowLeft)
        .label(t("Back", "Kembali"))
        .on_click(cx.listener(|this, _, _, cx| {
            this.detail = None;
            cx.notify();
        }))
}

/// A titled part of a plugin's page.
pub(super) fn part(title: &'static str, content: impl IntoElement) -> Div {
    ui::section(title, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, category: &str, description: &str) -> CatalogEntry {
        CatalogEntry {
            id: format!("dev.test.{}", name.to_lowercase()),
            name: name.into(),
            category: category.into(),
            description: description.into(),
            ..CatalogEntry::default()
        }
    }

    fn names(hits: &[CatalogEntry]) -> Vec<&str> {
        hits.iter().map(|e| e.name.as_str()).collect()
    }

    // `gpui_kit::*` brings GPUI's own `test` attribute; use the built-in one.
    #[core::prelude::v1::test]
    fn search_needs_every_word_and_puts_names_first() {
        let all = [
            entry("Glass", "appearance", "A see-through window"),
            entry("Snow", "fun", "Snow over the window"),
            entry("Cat", "fun", "Walks in the snow"),
        ];
        assert_eq!(names(&found(&all, "", None)), ["Cat", "Glass", "Snow"]);
        assert_eq!(names(&found(&all, " SNOW ", None)), ["Snow", "Cat"]);
        assert_eq!(names(&found(&all, "window snow", None)), ["Snow"]);
        assert_eq!(names(&found(&all, "dev.test.glass", None)), ["Glass"]);
        assert!(found(&all, "docker", None).is_empty());
    }

    #[core::prelude::v1::test]
    fn a_category_narrows_and_an_unknown_one_is_other() {
        let all = [
            entry("Glass", "appearance", ""),
            entry("Snow", "fun", ""),
            entry("New", "from-the-future", ""),
        ];
        assert_eq!(names(&found(&all, "", Some(Category::Fun))), ["Snow"]);
        assert_eq!(names(&found(&all, "", Some(Category::Other))), ["New"]);
        assert!(found(&all, "glass", Some(Category::Fun)).is_empty());
    }
}
