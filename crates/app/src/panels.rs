use gpui_kit::base::motion::{Keyframe, Keyframes, Timing, animate_keyframes};
use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::*;
use hexa_terminal::{TerminalEvent, TerminalView};

use crate::section::Section;
use crate::workspace::Workspace;
use hexa_theme::ui;

/// A sidebar destination: the section's view, or, until its milestone lands,
/// a note on what it will hold.
pub struct SectionPanel {
    section: Section,
    content: Option<AnyView>,
    workspace: WeakEntity<Workspace>,
    focus_handle: FocusHandle,
    /// Bumped each time the tab is shown, to replay the entrance.
    shown: usize,
}

impl SectionPanel {
    pub fn new(
        section: Section,
        content: Option<AnyView>,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| Self {
            section,
            content,
            workspace,
            focus_handle: cx.focus_handle(),
            shown: 0,
        })
    }
}

impl EventEmitter<PanelEvent> for SectionPanel {}

impl Focusable for SectionPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SectionPanel {
    fn panel_name(&self) -> &'static str {
        "SectionPanel"
    }

    fn closable(&self, _: &App) -> bool {
        self.section != Section::Hosts
    }

    fn set_active(&mut self, active: bool, _: &mut Window, cx: &mut Context<Self>) {
        if active {
            self.shown += 1;
            cx.notify();
        }
    }
}

impl Panel for SectionPanel {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some(self.section.label().into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.section.label()
    }

    fn inner_padding(&self, _: &App) -> bool {
        self.content.is_none()
    }
}

impl SectionPanel {
    /// Replays the entrance the next time the page is drawn.
    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.shown += 1;
        cx.notify();
    }

    /// Page entrance (PRD 7.3): fade in while settling up by the short
    /// motion distance. Reduced motion lands on the end state at once.
    fn entrance(&self, window: &mut Window, cx: &mut App) -> (Pixels, f32) {
        let motion = cx.theme().motion_tokens().clone();
        #[expect(clippy::expect_used, reason = "the keyframes are constant and ordered")]
        let frames = Keyframes::try_new([Keyframe::new(0.0, 0.0_f32), Keyframe::new(1.0, 1.0_f32)])
            .expect("two ordered keyframes");
        let id = SharedString::from(format!("enter-{}-{}", self.section.label(), self.shown));
        let progress = animate_keyframes(
            id,
            &frames,
            Timing::new(motion.duration_normal).ease(motion.easing_enter.clone()),
            window,
            cx,
        )
        .value;
        let distance = motion.distance_short.to_pixels(window.rem_size());
        (distance * (1.0 - progress), progress)
    }
}

impl Render for SectionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (offset, opacity) = self.entrance(window, cx);
        if let Some(content) = &self.content {
            return div()
                .track_focus(&self.focus_handle)
                .size_full()
                .bg(cx.theme().background)
                .child(
                    div()
                        .size_full()
                        .relative()
                        .top(offset)
                        .opacity(opacity)
                        .child(content.clone()),
                )
                .into_any_element();
        }
        let (title, description) = match self.section {
            Section::History => (
                hexa_i18n::t("No logs yet", "Belum ada log"),
                hexa_i18n::t(
                    "Session history and connection results will show up here.",
                    "Riwayat sesi dan hasil koneksi akan muncul di sini.",
                ),
            ),
            _ => (
                self.section.label(),
                hexa_i18n::t(
                    "This page is not available yet.",
                    "Halaman ini belum tersedia.",
                ),
            ),
        };
        let _ = &self.workspace;
        div()
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .top(offset)
            .opacity(opacity)
            .child(ui::empty_state(self.section.icon(), title, description, cx))
            .into_any_element()
    }
}

/// A dock tab hosting one terminal session.
pub struct TerminalPanel {
    terminal: Result<Entity<TerminalView>, SharedString>,
    focus_handle: FocusHandle,
    _subscription: Option<Subscription>,
}

impl TerminalPanel {
    pub fn local(cx: &mut App) -> Entity<Self> {
        let terminal = TerminalView::local(cx).map_err(|err| format!("{err:#}").into());
        cx.new(|cx| {
            let subscription = terminal
                .as_ref()
                .ok()
                .map(|terminal| cx.subscribe(terminal, |_, _, _: &TerminalEvent, cx| cx.notify()));
            Self {
                terminal,
                focus_handle: cx.focus_handle(),
                _subscription: subscription,
            }
        })
    }

    /// Why the terminal could not start, if it could not.
    pub fn error(&self) -> Option<String> {
        self.terminal.as_ref().err().map(|e| e.to_string())
    }

    pub fn terminal(&self) -> Option<Entity<TerminalView>> {
        self.terminal.as_ref().ok().cloned()
    }

    pub fn label(&self, cx: &App) -> SharedString {
        match &self.terminal {
            // Windows consoles report the full executable path as the title;
            // the file name is enough for a tab.
            Ok(terminal) => {
                let title = terminal.read(cx).title();
                match std::path::Path::new(title.as_ref()).file_name() {
                    Some(name) if title.contains(['\\', '/']) => {
                        name.to_string_lossy().into_owned().into()
                    }
                    _ => title,
                }
            }
            Err(_) => "Terminal".into(),
        }
    }
}

impl EventEmitter<PanelEvent> for TerminalPanel {}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.terminal {
            Ok(terminal) => terminal.focus_handle(cx),
            Err(_) => self.focus_handle.clone(),
        }
    }
}

impl BasePanel for TerminalPanel {
    fn panel_name(&self) -> &'static str {
        "TerminalPanel"
    }

    fn set_active(&mut self, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        if active && let Ok(terminal) = &self.terminal {
            terminal.focus_handle(cx).focus(window, cx);
        }
    }
}

impl Panel for TerminalPanel {
    fn tab_name(&self, cx: &App) -> Option<SharedString> {
        Some(self.label(cx))
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.label(cx)
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.terminal {
            Ok(terminal) => terminal.clone().into_any_element(),
            Err(err) => v_flex()
                .track_focus(&self.focus_handle)
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(hexa_i18n::t(
                    "The terminal could not be opened",
                    "Terminal tidak bisa dibuka",
                )))
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(err.clone()),
                )
                .into_any_element(),
        }
    }
}
