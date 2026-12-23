//! Drawing the widgets of a plugin's panels and tabs.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_plugin_host::{ButtonStyle, Group, Layout, TextSize, Widget, WidgetColor};

use super::super::Workspace;
use super::super::plugin_pages::{self, Field};

/// Height of a panel chart.
pub(super) const CHART_HEIGHT: f32 = 48.;

/// Draws the points as a line, the largest value at the top.
pub(super) fn paint_chart(
    points: &[f32],
    bounds: Bounds<Pixels>,
    color: Hsla,
    window: &mut Window,
) {
    if points.len() < 2 {
        return;
    }
    let max = points.iter().copied().fold(0f32, f32::max);
    let max = if max > 0. { max } else { 1. };
    let step = bounds.size.width / (points.len() - 1) as f32;
    let inset = px(3.);
    let height = bounds.size.height - inset * 2.;
    let mut path = PathBuilder::stroke(px(1.5));
    for (ix, value) in points.iter().enumerate() {
        let x = bounds.origin.x + step * ix as f32;
        let y = bounds.origin.y + inset + height * (1. - (value / max).clamp(0., 1.));
        if ix == 0 {
            path.move_to(point(x, y));
        } else {
            path.line_to(point(x, y));
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn widget_color(color: WidgetColor, theme: &Theme) -> Hsla {
    match color {
        WidgetColor::Text => theme.foreground,
        WidgetColor::Muted => theme.muted_foreground,
        WidgetColor::Accent => theme.primary,
        WidgetColor::Success => theme.success,
        WidgetColor::Warning => theme.warning,
        WidgetColor::Danger => theme.danger,
        WidgetColor::Info => theme.info,
        WidgetColor::Rgb(value) => rgb(value).into(),
    }
}

pub(super) fn bar(
    labels: impl IntoElement,
    fraction: f32,
    color: Hsla,
    theme: &Theme,
) -> AnyElement {
    v_flex()
        .gap_1()
        .child(labels)
        .child(
            div()
                .h(px(6.))
                .w_full()
                .rounded_full()
                .bg(theme.muted)
                .child(
                    div()
                        .h_full()
                        .rounded_full()
                        .bg(color)
                        .w(relative(fraction.clamp(0., 1.))),
                ),
        )
        .into_any_element()
}

pub(super) fn lay_out(group: &Group, inside: Vec<AnyElement>, theme: &Theme) -> AnyElement {
    // Equal shares, and long text is cut instead of pushing the others.
    let share = |widget: AnyElement| div().flex_1().min_w_0().child(widget);
    let body = match group.layout {
        Layout::Column => v_flex().children(inside),
        Layout::Row => div()
            .flex()
            .items_start()
            .children(inside.into_iter().map(share)),
        Layout::Flow => h_flex().flex_wrap().children(inside),
        Layout::Grid(columns) => div()
            .grid()
            .grid_cols(columns.into())
            .children(inside.into_iter().map(|w| div().min_w_0().child(w))),
    };
    body.w_full()
        .flex_none()
        .gap(px(group.gap.into()))
        .p(px(group.padding.into()))
        .when_some(group.background, |this, color| {
            // A theme color is a tint, so the theme's text stays readable.
            let fill = match color {
                WidgetColor::Rgb(value) => rgb(value).into(),
                WidgetColor::Muted => theme.muted,
                other => widget_color(other, theme).opacity(0.15),
            };
            this.bg(fill).rounded(theme.radius)
        })
        .when_some(group.border, |this, color| {
            let line = match color {
                WidgetColor::Muted => theme.border,
                other => widget_color(other, theme),
            };
            this.border_1().border_color(line).rounded(theme.radius)
        })
        .into_any_element()
}

impl Workspace {
    /// Draws one widget. `at` is its place in the page, such as "3" or
    /// "3-1" inside a group, which keeps element ids apart.
    pub(in crate::workspace) fn render_plugin_widget(
        &self,
        plugin: &str,
        at: &str,
        widget: Widget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let element_id = |kind: &str| -> ElementId {
            ElementId::Name(format!("plugin-{plugin}-{kind}-{at}").into())
        };
        let label_row = |label: String, value: String| {
            h_flex()
                .justify_between()
                .gap_2()
                .text_sm()
                .child(div().text_color(theme.muted_foreground).child(label))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(value),
                )
        };
        match widget {
            Widget::Heading(text) => div()
                .pt_1()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(text)
                .into_any_element(),
            Widget::Text(text) => div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element(),
            Widget::Stat { label, value } => label_row(label, value).into_any_element(),
            Widget::Bar {
                label,
                value,
                fraction,
            } => bar(label_row(label, value), fraction, theme.primary, &theme),
            Widget::Meter {
                label,
                value,
                fraction,
                color,
            } => bar(
                label_row(label, value),
                fraction,
                widget_color(color, &theme),
                &theme,
            ),
            Widget::Label {
                text,
                color,
                size,
                bold,
                mono,
            } => div()
                .map(|this| match size {
                    TextSize::Small => this.text_xs(),
                    TextSize::Normal => this.text_sm(),
                    TextSize::Large => this.text_lg(),
                    TextSize::Title => this.text_2xl(),
                })
                .text_color(widget_color(color, &theme))
                .when(bold, |this| this.font_weight(FontWeight::SEMIBOLD))
                .when(mono, |this| {
                    this.font_family(theme.mono_font_family.clone())
                })
                .child(text)
                .into_any_element(),
            Widget::StyledButton {
                id,
                label,
                style,
                icon,
            } => {
                let host = self.plugins.clone();
                let plugin = plugin.to_string();
                Button::new(element_id("button"))
                    .small()
                    .map(|this| match style {
                        ButtonStyle::Normal => this,
                        ButtonStyle::Primary => this.primary(),
                        ButtonStyle::Danger => this.danger(),
                        ButtonStyle::Quiet => this.ghost(),
                    })
                    .when_some(icon, |this, name| this.icon(crate::icons::by_name(&name)))
                    .label(label)
                    .on_click(move |_, _, cx| host.read(cx).click(&plugin, &id))
                    .into_any_element()
            }
            Widget::Group(group, inside) => {
                let inside: Vec<AnyElement> = inside
                    .into_iter()
                    .enumerate()
                    .map(|(ix, w)| self.render_plugin_widget(plugin, &format!("{at}-{ix}"), w, cx))
                    .collect();
                lay_out(&group, inside, &theme)
            }
            Widget::Chart { label, points } => {
                let last = points.last().map(|v| format!("{v:.1}")).unwrap_or_default();
                let color = theme.chart_1;
                v_flex()
                    .gap_1()
                    .child(label_row(label, last))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| paint_chart(&points, bounds, color, window),
                        )
                        .w_full()
                        .h(px(CHART_HEIGHT))
                        .rounded(theme.radius)
                        .bg(theme.muted),
                    )
                    .into_any_element()
            }
            Widget::Button { id, label } => {
                let host = self.plugins.clone();
                let plugin = plugin.to_string();
                Button::new(element_id("button"))
                    .small()
                    .label(label)
                    .on_click(move |_, _, cx| host.read(cx).click(&plugin, &id))
                    .into_any_element()
            }
            Widget::Rows(rows) => v_flex()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .children(rows.into_iter().enumerate().map(|(row_ix, row)| {
                    let host = self.plugins.clone();
                    let plugin = plugin.to_string();
                    let id = row.id;
                    h_flex()
                        .id(ElementId::Name(
                            format!("plugin-{plugin}-row-{at}-{row_ix}").into(),
                        ))
                        .gap_2()
                        .px_2()
                        .py_1()
                        .when(row_ix > 0, |this| {
                            this.border_t_1().border_color(theme.border)
                        })
                        .cursor_pointer()
                        .hover(|this| this.bg(theme.list_hover))
                        .on_click(move |_, _, cx| host.read(cx).click(&plugin, &id))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_sm().truncate().child(row.title))
                                .children(row.detail.map(|detail| {
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(theme.muted_foreground)
                                        .child(detail)
                                })),
                        )
                        .children(row.trailing.map(|trailing| {
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(trailing)
                        }))
                }))
                .into_any_element(),
            Widget::Image(image) => match self.plugins.read(cx).plugin_dir(plugin) {
                Some(dir) => img(dir.join(&image.path))
                    .w(px(f32::from(image.width)))
                    .h(px(f32::from(image.height)))
                    // A panel taller than the window would squeeze it to
                    // nothing.
                    .flex_none()
                    .into_any_element(),
                None => div().into_any_element(),
            },
            Widget::Markdown(text) => hexa_theme::ui::markdown(element_id("markdown"), text),
            Widget::Table { columns, rows } => {
                plugin_pages::table(self.plugins.clone(), plugin, at, columns, rows, cx)
            }
            Widget::Input { id, label, .. }
            | Widget::Password { id, label }
            | Widget::TextArea { id, label, .. }
            | Widget::Select { id, label, .. } => {
                let field = self
                    .plugin_inputs
                    .get(&(plugin.to_string(), id))
                    .map(|(field, _)| match field {
                        Field::Line(state) => Input::new(state).small().into_any_element(),
                        Field::Area(state) => Textarea::new(state).h(rems(7.)).into_any_element(),
                        Field::Select(state, ..) => Select::new(state).small().into_any_element(),
                    });
                v_flex()
                    .flex_none()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .children(field)
                    .into_any_element()
            }
            Widget::Toggle { id, label, on } => {
                let host = self.plugins.clone();
                let plugin = plugin.to_string();
                h_flex()
                    .justify_between()
                    .gap_2()
                    .text_sm()
                    .child(div().text_color(theme.foreground).child(label.clone()))
                    .child(
                        Switch::new(element_id("toggle"))
                            .checked(on)
                            .accessibility_label(label)
                            .on_click(move |on: &bool, _, cx| {
                                host.read(cx).toggled(&plugin, &id, *on);
                            }),
                    )
                    .into_any_element()
            }
            Widget::Separator => div().h(px(1.)).w_full().bg(theme.border).into_any_element(),
        }
    }
}
