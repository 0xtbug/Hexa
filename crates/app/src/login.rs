//! Asks for what a host's saved login lacks: the username, the password, or both.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use zeroize::Zeroizing;

pub struct LoginForm {
    pub username: Entity<InputState>,
    pub password: Entity<InputState>,
    ask_password: bool,
    has_username: bool,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

pub enum LoginFormEvent {
    Submit,
}

impl EventEmitter<LoginFormEvent> for LoginForm {}

impl LoginForm {
    pub fn new(
        username: Option<String>,
        ask_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let has_username = username.as_deref().is_some_and(|u| !u.is_empty());
        let user_value = username.unwrap_or_default();
        let username = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Username")
                .default_value(user_value)
        });
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
        });
        let submit_on_enter =
            |_: &mut Self, _: Entity<InputState>, event: &InputEvent, cx: &mut Context<Self>| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    cx.emit(LoginFormEvent::Submit);
                }
            };
        let subscriptions = vec![
            cx.subscribe(&username, submit_on_enter),
            cx.subscribe(&password, submit_on_enter),
        ];
        Self {
            username,
            password,
            ask_password,
            has_username,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    /// The field the user most likely needs to fill.
    pub fn first_empty(&self, cx: &App) -> FocusHandle {
        if !self.has_username || !self.ask_password {
            self.username.read(cx).focus_handle(cx)
        } else {
            self.password.read(cx).focus_handle(cx)
        }
    }

    pub fn values(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<(String, Option<Zeroizing<String>>)> {
        let username = self.username.read(cx).value().trim().to_string();
        if username.is_empty() {
            self.error = Some(hexa_i18n::t("Username is required", "Username wajib diisi").into());
            cx.notify();
            return None;
        }
        let password = self
            .ask_password
            .then(|| Zeroizing::new(self.password.read(cx).value().to_string()));
        Some((username, password))
    }
}

impl Render for LoginForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_3()
            .child(Input::new(&self.username))
            .when(self.ask_password, |this| {
                this.child(Input::new(&self.password).mask_toggle())
            })
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
    }
}
