//! A catalog plugin's own page: what it does, pictures of it, what it asks
//! for and what changed, to read before installing.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_i18n::{t, tf};
use hexa_theme::ui;

use super::browse::{back, byline, category, part, tile};
use super::{PluginsView, reach_lines};
use crate::catalog::{PageFiles, PageState};
use crate::{CatalogEntry, Permission};

/// `markdown` without the title it starts with, which the page already
/// shows.
fn without_title(markdown: &str) -> &str {
    let text = markdown.trim_start_matches('\u{feff}').trim_start();
    match text.strip_prefix("# ") {
        Some(rest) => rest.split_once('\n').map_or("", |(_, rest)| rest),
        None => text,
    }
    .trim()
}

fn size_text(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

impl PluginsView {
    pub(super) fn render_detail(&self, entry: &CatalogEntry, cx: &mut Context<Self>) -> AnyElement {
        let action = self.render_action(entry, cx);
        let page = self.host.read(cx).catalog().page(&entry.id).cloned();
        let muted = cx.theme().muted_foreground;
        let about = [
            byline(entry),
            category(entry).label().to_string(),
            size_text(entry.size),
        ]
        .join(" · ");
        let homepage = entry
            .homepage
            .starts_with("https://")
            .then(|| entry.homepage.clone());
        let head = h_flex()
            .gap_3()
            .child(tile(entry, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(entry.name.clone()),
                    )
                    .child(div().text_xs().text_color(muted).child(about)),
            )
            .children(homepage.map(|url| {
                Button::new("plugin-homepage")
                    .small()
                    .ghost()
                    .icon(IconName::ExternalLink)
                    .label(t("Website", "Situs"))
                    .tooltip(url.clone())
                    .on_click(move |_, _, cx| cx.open_url(&url))
            }))
            .child(action);
        let page = match page {
            _ if entry.page.is_none() => None,
            None | Some(PageState::Loading) => Some(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(t("Loading the page…", "Memuat halaman…"))
                    .into_any_element(),
            ),
            Some(PageState::Failed(why)) => {
                let id = entry.id.clone();
                Some(
                    h_flex()
                        .gap_3()
                        .text_sm()
                        .text_color(muted)
                        .child(tf!(
                            "Couldn't load the page: {}",
                            "Gagal memuat halaman: {}",
                            why
                        ))
                        .child(
                            Button::new("plugin-page-retry")
                                .small()
                                .ghost()
                                .label(t("Try again", "Coba lagi"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.host.update(cx, |host, cx| host.load_page(&id, cx));
                                })),
                        )
                        .into_any_element(),
                )
            }
            Some(PageState::Ready(files)) => Some(render_files(&entry.id, &files, cx)),
        };
        v_flex()
            .gap_6()
            .max_w(rems(56.))
            .child(h_flex().child(back(cx)))
            .child(head)
            .child(div().text_sm().child(entry.description.clone()))
            .child(part(
                t("What it may do", "Yang boleh dilakukannya"),
                render_permissions(entry, cx),
            ))
            .children(page)
            .into_any_element()
    }
}

/// The permissions in plain words, the risky ones with why.
fn render_permissions(entry: &CatalogEntry, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let known: Vec<Permission> = entry
        .permissions
        .iter()
        .filter_map(|p| Permission::parse(p))
        .collect();
    let line = |text: String, color: Hsla| {
        h_flex()
            .items_start()
            .gap_2()
            .text_color(color)
            .child("•")
            .child(div().flex_1().min_w_0().child(text))
    };
    v_flex()
        .gap_1()
        .text_sm()
        .when(entry.permissions.is_empty(), |this| {
            this.child(div().text_color(theme.muted_foreground).child(t(
                "Nothing that needs a permission.",
                "Tidak butuh izin apa pun.",
            )))
        })
        .children(known.into_iter().map(|p| match p.warning() {
            Some(warning) => line(format!("{}: {warning}", p.describe()), theme.danger),
            None => line(p.describe().to_string(), theme.foreground),
        }))
        .children(
            reach_lines(&entry.network, &entry.programs)
                .into_iter()
                .map(|text| line(text, theme.muted_foreground)),
        )
        .into_any_element()
}

/// The pictures, the README and the changelog.
fn render_files(id: &str, files: &PageFiles, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let readme = without_title(&files.readme).to_string();
    let changelog = without_title(&files.changelog).to_string();
    v_flex()
        .gap_6()
        .when(!files.screenshots.is_empty(), |this| {
            this.child(h_flex().flex_wrap().gap_3().children(
                files.screenshots.iter().enumerate().map(|(ix, path)| {
                    let open = path.clone();
                    div()
                        .id(("plugin-screenshot", ix))
                        .overflow_hidden()
                        .rounded(theme.radius_lg)
                        .border_1()
                        .border_color(theme.border)
                        .cursor_pointer()
                        .child(
                            img(path.clone())
                                .w(rems(27.))
                                .h(rems(17.))
                                .object_fit(ObjectFit::Contain)
                                .with_fallback(|| Icon::new(IconName::ImageOff).into_any_element()),
                        )
                        // Full size, in the system's picture viewer.
                        .on_click(move |_, _, cx| cx.open_with_system(&open))
                }),
            ))
        })
        .when(!readme.is_empty(), |this| {
            this.child(part(
                t("About", "Tentang"),
                ui::markdown(
                    ElementId::Name(format!("plugin-readme-{id}").into()),
                    readme,
                ),
            ))
        })
        .when(!changelog.is_empty(), |this| {
            this.child(part(
                t("What's new", "Yang baru"),
                ui::markdown(
                    ElementId::Name(format!("plugin-changes-{id}").into()),
                    changelog,
                ),
            ))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    // `gpui_kit::*` brings GPUI's own `test` attribute; use the built-in one.
    #[core::prelude::v1::test]
    fn the_title_is_dropped_once() {
        assert_eq!(without_title("# Cat\n\nA cat.\n"), "A cat.");
        assert_eq!(without_title("\u{feff}# Cat\r\nA cat."), "A cat.");
        assert_eq!(without_title("## 1.1.0\n- New"), "## 1.1.0\n- New");
        assert_eq!(without_title("# Only a title"), "");
    }

    #[core::prelude::v1::test]
    fn sizes_read_well() {
        assert_eq!(size_text(36_708), "36 KB");
        assert_eq!(size_text(3 * 1024 * 1024 / 2), "1.5 MB");
    }
}
