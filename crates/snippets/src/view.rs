//! The Snippets page: a searchable list on the left, the selected snippet's
//! editor on the right.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_store::{Snippet, Store};
use hexa_theme::ui;

use crate::variables;

#[derive(Clone, Debug)]
pub enum SnippetsEvent {
    /// Fill in and run this saved snippet.
    Run(i64),
}

struct Editor {
    /// 0 for a snippet not saved yet.
    id: i64,
    name: Entity<InputState>,
    tags: Entity<InputState>,
    package: Entity<InputState>,
    body: Entity<TextareaState>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

pub struct SnippetsView {
    store: Rc<Store>,
    search: Entity<InputState>,
    snippets: Vec<Snippet>,
    /// The package being browsed; `None` shows all packages.
    package: Option<String>,
    editor: Option<Editor>,
    focus_handle: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SnippetsEvent> for SnippetsView {}

impl Focusable for SnippetsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SnippetsView {
    pub fn new(store: Rc<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hexa_i18n::t("Search snippets…", "Cari snippet…"))
        });
        let subscriptions = vec![cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })];
        let snippets = store.snippets().unwrap_or_default();
        Self {
            store,
            search,
            snippets,
            package: None,
            editor: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    /// Reads the snippets again, after something else changed them.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.snippets = self.store.snippets().unwrap_or_default();
        cx.notify();
    }

    fn open(&mut self, snippet: Snippet, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hexa_i18n::t("Name, e.g. Check disk", "Nama, mis. Cek disk"))
                .default_value(snippet.name.clone())
        });
        let tags = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hexa_i18n::t(
                    "Tags, comma separated",
                    "Tag, pisahkan dengan koma",
                ))
                .default_value(snippet.tags.join(", "))
        });
        let package = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hexa_i18n::t("Package, e.g. Linux", "Paket, mis. Linux"))
                .default_value(snippet.package.clone())
        });
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("df -h {{path}}")
                .default_value(snippet.body.clone())
        });
        let subscriptions = vec![cx.subscribe(&body, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })];
        self.editor = Some(Editor {
            id: snippet.id,
            name,
            tags,
            package,
            body,
            error: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn new_snippet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snippet = Snippet {
            package: self.package.clone().unwrap_or_default(),
            ..Default::default()
        };
        self.open(snippet, window, cx);
        if let Some(editor) = &self.editor {
            editor.name.focus_handle(cx).focus(window, cx);
        }
    }

    /// Saves the editor; returns the snippet's id.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<i64> {
        let editor = self.editor.as_mut()?;
        let name = editor.name.read(cx).value().trim().to_string();
        let body = editor.body.read(cx).value().to_string();
        let tags = editor
            .tags
            .read(cx)
            .value()
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect();
        editor.error = if name.is_empty() {
            Some(hexa_i18n::t("Give this snippet a name", "Beri nama snippet ini").into())
        } else if body.trim().is_empty() {
            Some(hexa_i18n::t("The command is empty", "Perintahnya masih kosong").into())
        } else {
            None
        };
        if editor.error.is_some() {
            cx.notify();
            return None;
        }
        let package = editor.package.read(cx).value().trim().to_string();
        let mut snippet = Snippet {
            id: editor.id,
            name,
            body,
            tags,
            package,
        };
        if let Err(err) = self.store.save_snippet(&mut snippet) {
            window.push_notification(
                hexa_i18n::tf!("Snippet not saved: {err}", "Snippet tidak tersimpan: {err}"),
                cx,
            );
            return None;
        }
        editor.id = snippet.id;
        self.reload(cx);
        Some(snippet.id)
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        if editor.id == 0 {
            self.editor = None;
            cx.notify();
            return;
        }
        let id = editor.id;
        let name = editor.name.read(cx).value();
        let title: SharedString = hexa_i18n::tf!("Delete \"{name}\"?", "Hapus \"{name}\"?").into();
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let this = this.clone();
            alert
                .bg(hexa_theme::solid_background(cx))
                .title(title.clone())
                .confirm()
                .cancel_text(hexa_i18n::t("Cancel", "Batal"))
                .ok_text(hexa_i18n::t("Delete", "Hapus"))
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, _, cx| {
                    _ = this.update(cx, |this, cx| {
                        let _ = this.store.delete_snippet(id);
                        this.editor = None;
                        this.reload(cx);
                    });
                    true
                })
        });
    }

    fn render_main(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let selected = self.editor.as_ref().map(|e| e.id);
        let mut width = ui::page_width(window);
        if self.editor.is_some() {
            width -= rems(24.).to_pixels(window.rem_size());
        }
        let columns = ui::columns(width, window);
        // Searching looks in every package; otherwise the top level shows
        // packages as folders and the snippets outside any package.
        let browsing = query.is_empty();
        let mut packages: Vec<(String, usize)> = Vec::new();
        if browsing && self.package.is_none() {
            for snippet in &self.snippets {
                if snippet.package.is_empty() {
                    continue;
                }
                match packages
                    .iter_mut()
                    .find(|(name, _)| *name == snippet.package)
                {
                    Some((_, count)) => *count += 1,
                    None => packages.push((snippet.package.clone(), 1)),
                }
            }
            packages.sort_by_key(|(name, _)| name.to_lowercase());
        }
        let package_cards: Vec<AnyElement> = packages
            .into_iter()
            .map(|(name, count)| {
                let group: SharedString = format!("package-card-{name}").into();
                let open = name.clone();
                ui::card(
                    SharedString::from(format!("package-{name}")),
                    group,
                    (IconName::Folder, None),
                    name.clone(),
                    hexa_i18n::tf!("{} snippets", "{} snippet", count),
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.package = Some(open.clone());
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();
        let cards: Vec<AnyElement> = self
            .snippets
            .iter()
            .filter(|s| {
                if browsing {
                    s.package == self.package.clone().unwrap_or_default()
                } else {
                    s.name.to_lowercase().contains(&query)
                        || s.body.to_lowercase().contains(&query)
                        || s.tags.iter().any(|t| t.to_lowercase().contains(&query))
                        || s.package.to_lowercase().contains(&query)
                }
            })
            .map(|snippet| {
                let id = snippet.id;
                let active = selected == Some(id);
                let first_line = snippet.body.lines().next().unwrap_or("").to_string();
                let open = snippet.clone();
                let group: SharedString = format!("snippet-card-{id}").into();
                let ring = cx.theme().ring;
                ui::card(
                    ("snippet", id as u64),
                    group.clone(),
                    (IconName::Braces, None),
                    snippet.name.clone(),
                    first_line,
                    cx,
                )
                .aria_selected(active)
                .when(active, |this| this.border_color(ring))
                .on_click(
                    cx.listener(move |this, _, window, cx| this.open(open.clone(), window, cx)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .invisible()
                        .group_hover(group, |this| this.visible())
                        .child(
                            Button::new(("run-card", id as u64))
                                .small()
                                .ghost()
                                .icon(IconName::Play)
                                .tooltip(hexa_i18n::t("Run", "Jalankan"))
                                .accessibility_label(hexa_i18n::t("Run", "Jalankan"))
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(SnippetsEvent::Run(id));
                                })),
                        ),
                )
                .into_any_element()
            })
            .collect();
        let empty = self.snippets.is_empty();
        let no_match = !empty && cards.is_empty() && package_cards.is_empty();
        let breadcrumb = self.package.clone().filter(|_| browsing).map(|package| {
            h_flex()
                .gap_1()
                .text_sm()
                .child(
                    Button::new("all-snippets")
                        .ghost()
                        .small()
                        .label(hexa_i18n::t("All snippets", "Semua snippet"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.package = None;
                            cx.notify();
                        })),
                )
                .child(
                    Icon::new(IconName::ChevronRight)
                        .small()
                        .text_color(cx.theme().muted_foreground),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child(package))
        });

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                ui::toolbar(cx)
                    .child(
                        ui::pill(cx).child(
                            Button::new("new-snippet")
                                .small()
                                .ghost()
                                .icon(IconName::Plus)
                                .label(hexa_i18n::t("New snippet", "Snippet baru"))
                                .on_click(cx.listener(|this, _, window, cx| this.new_snippet(window, cx))),
                        ),
                    )
                    .child(div().flex_1())
                    .child(
                        div().w(rems(16.)).child(
                            Input::new(&self.search)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search).small()),
                        ),
                    ),
            )
            .child(if empty {
                ui::empty_state(
                    IconName::Braces,
                    hexa_i18n::t("Save commands you use often", "Simpan perintah yang sering dipakai"),
                    hexa_i18n::t("Write variables as {{name}}; their values are asked for when the snippet runs in one or more sessions.", "Tulis variabel sebagai {{nama}}; nilainya ditanyakan saat snippet dijalankan di satu atau banyak sesi."),
                    cx,
                )
                .into_any_element()
            } else if no_match {
                ui::page_body("snippet-list")
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(hexa_i18n::t("No snippets match.", "Tidak ada snippet yang cocok.")),
                    )
                    .into_any_element()
            } else {
                ui::page_body("snippet-list")
                    .children(breadcrumb)
                    .when(!package_cards.is_empty(), |this| {
                        this.child(ui::section(
                            hexa_i18n::t("Packages", "Paket"),
                            ui::grid(columns, package_cards),
                        ))
                    })
                    .when(!cards.is_empty(), |this| {
                        this.child(ui::section("Snippets", ui::grid(columns, cards)))
                    })
                    .into_any_element()
            })
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(editor) = &self.editor else {
            return div().into_any_element();
        };
        let vars = variables(&editor.body.read(cx).value());
        let label = |text: &'static str| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };

        v_flex()
            .id("snippet-editor")
            .w(rems(24.))
            .h_full()
            .flex_shrink_0()
            .bg(theme.sidebar)
            .border_l_1()
            .border_color(theme.sidebar_border)
            .overflow_y_scrollbar()
            .p_4()
            .gap_3()
            .child(
                h_flex()
                    .items_center()
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(
                        if editor.id == 0 {
                            hexa_i18n::t("New snippet", "Snippet baru")
                        } else {
                            hexa_i18n::t("Edit snippet", "Edit snippet")
                        },
                    ))
                    .child(
                        Button::new("close-snippet")
                            .ghost()
                            .small()
                            .icon(IconName::PanelRightClose)
                            .tooltip(hexa_i18n::t("Close", "Tutup"))
                            .accessibility_label(hexa_i18n::t("Close", "Tutup"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.editor = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label(hexa_i18n::t("Name", "Nama")))
                    .child(Input::new(&editor.name)),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label(hexa_i18n::t("Command", "Perintah")))
                    .child(Textarea::new(&editor.body).h(rems(12.))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(label(hexa_i18n::t("Variables", "Variabel")))
                    .when(vars.is_empty(), |this| {
                        this.child(label(hexa_i18n::t("none", "tidak ada")))
                    })
                    .children(
                        vars.into_iter()
                            .map(|v| Tag::secondary().small().child(format!("{{{{{v}}}}}"))),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label(hexa_i18n::t("Package", "Paket")))
                    .child(Input::new(&editor.package).small()),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(label("Tag"))
                    .child(Input::new(&editor.tags).small()),
            )
            .when_some(editor.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(theme.danger).child(error))
            })
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("delete-snippet")
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .label(if editor.id == 0 {
                                hexa_i18n::t("Discard", "Buang")
                            } else {
                                hexa_i18n::t("Delete", "Hapus")
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.confirm_delete(window, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("save-snippet")
                            .small()
                            .label(hexa_i18n::t("Save", "Simpan"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.save(window, cx).is_some() {
                                    window.push_notification(
                                        hexa_i18n::t("Snippet saved", "Snippet tersimpan"),
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new("run-snippet")
                            .small()
                            .primary()
                            .icon(IconName::Play)
                            .label(hexa_i18n::t("Run", "Jalankan"))
                            .tooltip(hexa_i18n::t(
                                "Save, then run in open sessions",
                                "Simpan, lalu jalankan di sesi terbuka",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                if let Some(id) = this.save(window, cx) {
                                    cx.emit(SnippetsEvent::Run(id));
                                }
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl Render for SnippetsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(self.render_main(window, cx))
            .child(self.render_editor(cx))
    }
}
