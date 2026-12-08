//! The "run snippet" form: a value for each variable, the sessions to type
//! into, and a preview of the command that will be sent.

use std::collections::BTreeSet;

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_store::Snippet;

use crate::{fill, variables};

/// A session a snippet can be typed into. `key` is the caller's own id.
#[derive(Clone, Debug)]
pub struct RunTarget {
    pub key: usize,
    pub label: SharedString,
    /// "SSH" or "Lokal", shown next to the label.
    pub kind: SharedString,
}

/// Emitted when Enter is pressed in the last variable field.
pub struct RunFormSubmit;

pub struct RunForm {
    snippet: Snippet,
    fields: Vec<(String, Entity<InputState>)>,
    targets: Vec<RunTarget>,
    chosen: BTreeSet<usize>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<RunFormSubmit> for RunForm {}

impl RunForm {
    /// `preselected` are the target keys ticked at first (the session the
    /// user was in, for example).
    pub fn new(
        snippet: Snippet,
        targets: Vec<RunTarget>,
        preselected: impl IntoIterator<Item = usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subscriptions = Vec::new();
        let names = variables(&snippet.body);
        let count = names.len();
        let fields: Vec<_> = names
            .into_iter()
            .enumerate()
            .map(|(ix, name)| {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(name.clone()));
                let last = ix + 1 == count;
                subscriptions.push(cx.subscribe(&input, move |_, _, event: &InputEvent, cx| {
                    match event {
                        InputEvent::Change => cx.notify(),
                        InputEvent::PressEnter { .. } if last => cx.emit(RunFormSubmit),
                        _ => {}
                    }
                }));
                (name, input)
            })
            .collect();
        let mut chosen: BTreeSet<usize> = preselected.into_iter().collect();
        if targets.len() == 1 {
            chosen.insert(targets[0].key);
        }
        Self {
            snippet,
            fields,
            targets,
            chosen,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// The first variable field, to focus when the form opens.
    pub fn first_field(&self, cx: &App) -> Option<FocusHandle> {
        self.fields.first().map(|(_, input)| input.focus_handle(cx))
    }

    pub fn has_targets(&self) -> bool {
        !self.targets.is_empty()
    }

    fn command(&self, cx: &App) -> String {
        let values: Vec<(String, String)> = self
            .fields
            .iter()
            .map(|(name, input)| (name.clone(), input.read(cx).value().to_string()))
            .collect();
        fill(&self.snippet.body, &values)
    }

    /// The filled command and the chosen targets, or `None` with the
    /// reason shown in the form.
    pub fn submit(&mut self, cx: &mut Context<Self>) -> Option<(String, Vec<usize>)> {
        let empty = self
            .fields
            .iter()
            .find(|(_, input)| input.read(cx).value().trim().is_empty());
        self.error = if let Some((name, _)) = empty {
            Some(hexa_i18n::tf!("Enter a value for {{{{{name}}}}}", "Isi nilai untuk {{{{{name}}}}}").into())
        } else if self.chosen.is_empty() {
            Some(hexa_i18n::t("Pick at least one session", "Pilih minimal satu sesi").into())
        } else {
            None
        };
        cx.notify();
        if self.error.is_some() {
            return None;
        }
        Some((self.command(cx), self.chosen.iter().copied().collect()))
    }
}

impl Render for RunForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let preview = self.command(cx);

        let fields = self.fields.iter().map(|(name, input)| {
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(format!("{{{{{name}}}}}")),
                )
                .child(Input::new(input).small())
        });

        let targets = self.targets.iter().map(|target| {
            let key = target.key;
            Checkbox::new(("target", key))
                .checked(self.chosen.contains(&key))
                .label(format!("{} · {}", target.label, target.kind))
                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                    if *on {
                        this.chosen.insert(key);
                    } else {
                        this.chosen.remove(&key);
                    }
                    this.error = None;
                    cx.notify();
                }))
        });

        v_flex()
            .gap_3()
            .children(fields)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t("Command", "Perintah")),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded(theme.radius)
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .child(preview),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(hexa_i18n::t("Run in", "Jalankan di")),
                    )
                    .when(self.targets.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(hexa_i18n::t("No open sessions. Open an SSH session or a local terminal first.", "Belum ada sesi terbuka. Buka sesi SSH atau terminal lokal dulu.")),
                        )
                    })
                    .children(targets),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    h_flex()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(error),
                )
            })
    }
}
