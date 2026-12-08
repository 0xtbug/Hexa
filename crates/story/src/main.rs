//! Hexa gallery: the design system's color roles and core components,
//! rendered with the real theme so both modes can be reviewed side by side.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, TitleBar, h_flex, scroll::ScrollableElement as _,
    switch::Switch, v_flex,
};
use gpui_kit::*;

struct Gallery {
    switch_on: bool,
}

fn swatch(name: &'static str, color: Hsla, cx: &App) -> impl IntoElement {
    let theme = cx.theme();
    v_flex()
        .gap_1()
        .w_32()
        .child(
            div()
                .h_10()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(color),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(name),
        )
}

fn section(title: &'static str, cx: &App) -> Div {
    v_flex().gap_3().child(
        div()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().foreground)
            .child(title),
    )
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let roles: Vec<(&'static str, Hsla)> = vec![
            ("background", t.background),
            ("foreground", t.foreground),
            ("muted", t.muted),
            ("muted_foreground", t.muted_foreground),
            ("border", t.border),
            ("primary", t.primary),
            ("secondary", t.secondary),
            ("sidebar", t.sidebar),
            ("popover", t.popover),
            ("success", t.success),
            ("warning", t.warning),
            ("danger", t.danger),
            ("info", t.info),
            ("caret", t.caret),
        ];
        let ansi: Vec<(&'static str, Hsla)> = vec![
            ("red", t.red),
            ("green", t.green),
            ("yellow", t.yellow),
            ("blue", t.blue),
            ("magenta", t.magenta),
            ("cyan", t.cyan),
            ("red_light", t.red_light),
            ("green_light", t.green_light),
            ("yellow_light", t.yellow_light),
            ("blue_light", t.blue_light),
            ("magenta_light", t.magenta_light),
            ("cyan_light", t.cyan_light),
        ];
        let theme_name = t.theme_name().clone();
        let is_dark = t.is_dark();

        v_flex()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .pr_2()
                        .items_center()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Hexa Story"),
                        )
                        .child(div().flex_1())
                        .child(
                            div().id("mode-wrap").occlude().child(
                                Button::new("mode")
                                    .small()
                                    .ghost()
                                    .label(if is_dark { "Tema terang" } else { "Tema gelap" })
                                    .on_click(|_, _, cx| hexa_theme::toggle(cx)),
                            ),
                        ),
                ),
            )
            .child(
                v_flex()
                    .id("gallery")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_6()
                    .gap_8()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(theme_name),
                    )
                    .child(
                        section("Peran warna", cx).child(
                            h_flex()
                                .flex_wrap()
                                .gap_4()
                                .children(roles.into_iter().map(|(n, c)| swatch(n, c, cx))),
                        ),
                    )
                    .child(
                        section("Palet terminal (base.*)", cx).child(
                            h_flex()
                                .flex_wrap()
                                .gap_4()
                                .children(ansi.into_iter().map(|(n, c)| swatch(n, c, cx))),
                        ),
                    )
                    .child(
                        section("Tombol", cx).child(
                            h_flex()
                                .gap_2()
                                .child(Button::new("primary").primary().label("Simpan"))
                                .child(Button::new("secondary").label("Batal"))
                                .child(Button::new("ghost").ghost().label("Lainnya"))
                                .child(Button::new("danger").danger().label("Hapus"))
                                .child(Button::new("small").small().label("Kecil")),
                        ),
                    )
                    .child(
                        section("Kontrol", cx).child(
                            h_flex().gap_4().items_center().child(
                                Switch::new("switch")
                                    .checked(self.switch_on)
                                    .label("Auto-start aturan")
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.switch_on = *checked;
                                        cx.notify();
                                    })),
                            ),
                        ),
                    )
                    .child(
                        section("Terminal", cx).child(
                            v_flex()
                                .p_3()
                                .rounded(t.radius)
                                .border_1()
                                .border_color(t.border)
                                .font_family(t.mono_font_family.clone())
                                .text_size(t.mono_font_size)
                                .child(
                                    h_flex()
                                        .child(div().text_color(t.green).child("deploy@prod-api"))
                                        .child(":")
                                        .child(div().text_color(t.blue).child("~"))
                                        .child("$ systemctl status nginx"),
                                )
                                .child(div().text_color(t.green).child("● active (running)"))
                                .child(
                                    div()
                                        .text_color(t.muted_foreground)
                                        .child("since Fri 2026-12-04"),
                                ),
                        ),
                    ),
            )
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            hexa_theme::init(cx);

            let bounds = Bounds::centered(None, size(px(960.), px(760.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..TitleBar::window_options()
                },
                cx,
                |window, cx| {
                    window.set_window_title("Hexa Story");
                    cx.new(|_| Gallery { switch_on: true })
                },
            )
            .expect("failed to open the story window");

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}
