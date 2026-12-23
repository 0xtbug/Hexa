//! Shared page pieces, so every page has the same frame: a toolbar band on
//! top, headed grids of cards below, and a centered note when empty.

use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme as _, Icon, Theme, h_flex, v_flex};
use gpui_kit::*;

/// The band across the top of a page that holds its actions.
pub fn toolbar(cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .h(rems(3.5))
        .px_3()
        .gap_2()
        .items_center()
        .bg(cx.theme().secondary)
}

/// A filled pill for a page's main "new" action and its menu caret.
pub fn pill(cx: &App) -> Div {
    h_flex()
        .flex_shrink_0()
        .items_center()
        .rounded(cx.theme().radius_lg)
        .bg(cx.theme().muted)
}

/// The scrolling body below the toolbar.
pub fn page_body(id: impl Into<ElementId>) -> Stateful<Div> {
    v_flex()
        .id(id)
        .flex_1()
        .min_h_0()
        .px_7()
        .py_6()
        .gap_8()
        .overflow_y_scroll()
}

/// A titled block of the page, such as "Hosts" or "Keys".
pub fn section(title: impl Into<SharedString>, content: impl IntoElement) -> Div {
    v_flex()
        .child(
            div()
                .pb_3()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(content)
}

/// Markdown that Hexa didn't write. Images never load, since a remote one
/// would tell its server that the page was opened, and only https links
/// open.
pub fn markdown(id: impl Into<ElementId>, text: impl Into<SharedString>) -> AnyElement {
    div()
        .text_sm()
        .child(
            TextView::markdown(id, text)
                .selectable(true)
                .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
                .link(|link, _| link.url.starts_with("https://").then(|| link.clone())),
        )
        .into_any_element()
}

/// How many card columns fit in `width`.
pub fn columns(width: Pixels, window: &Window) -> u16 {
    let card = rems(18.).to_pixels(window.rem_size());
    ((width / card).floor() as u16).clamp(1, 6)
}

/// The page width left of the sidebar, for [`columns`].
pub fn page_width(window: &Window) -> Pixels {
    window.viewport_size().width - rems(14.).to_pixels(window.rem_size())
}

pub fn grid(columns: u16, items: impl IntoIterator<Item = AnyElement>) -> Div {
    div().grid().grid_cols(columns).gap_3().children(items)
}

/// The square colored tile that leads a card.
pub fn tile(color: Hsla, icon: IconName, theme: &Theme) -> Div {
    div()
        .size(rems(2.25))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.radius_lg)
        .bg(color)
        .text_color(theme.info_foreground)
        .child(Icon::new(icon))
}

/// One card: a tile, a title and a quiet subtitle. `group` names the hover
/// group, for controls that show only while the pointer is over the card;
/// `color` tints the tile (the theme's info color when `None`).
pub fn card(
    id: impl Into<ElementId>,
    group: impl Into<SharedString>,
    (icon, color): (IconName, Option<Hsla>),
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let tile = tile(color.unwrap_or(theme.info), icon, theme);
    card_with(id, group, tile, title, subtitle, cx)
}

/// [`card`] with a tile of the caller's own (a host's OS logo, say).
pub fn card_with(
    id: impl Into<ElementId>,
    group: impl Into<SharedString>,
    tile: impl IntoElement,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let title = title.into();
    h_flex()
        .id(id)
        .group(group)
        .role(Role::Button)
        .aria_label(title.clone())
        .h(rems(3.5))
        .px_3()
        .gap_3()
        .items_center()
        .rounded(theme.radius_lg)
        .border_1()
        .border_color(theme.secondary)
        .bg(theme.secondary)
        .cursor_pointer()
        .hover(|this| this.bg(theme.secondary_hover))
        .child(tile)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(subtitle.into()),
                ),
        )
}

/// What an empty page shows: a tile, a short title and one line on how to
/// start.
pub fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .p_8()
        .child(
            div()
                .size_12()
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme.radius_lg)
                .bg(theme.secondary)
                .child(Icon::new(icon)),
        )
        .child(
            div()
                .pt_3()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            div()
                .max_w(rems(28.))
                .text_sm()
                .text_center()
                .text_color(theme.muted_foreground)
                .child(description.into()),
        )
}
