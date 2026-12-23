//! The strip along the bottom of a window with the plugins' status items.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use hexa_plugin_host::PluginHost;

/// What a click on a status item asks the window to do.
pub enum StatusBarEvent {
    /// Show this plugin's panel in the side panel.
    /// Open the plugin's panel: plugin id and panel id.
    OpenPanel(String, String),
}

pub struct StatusBar {
    host: Entity<PluginHost>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StatusBarEvent> for StatusBar {}

impl StatusBar {
    pub fn new(host: Entity<PluginHost>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.observe(&host, |_, _, cx| cx.notify())];
        Self {
            host,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for StatusBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.host.read(cx).ui().status_items();
        if items.is_empty() {
            return div().into_any_element();
        }
        let theme = cx.theme().clone();
        h_flex()
            .id("plugin-status-bar")
            .h(px(26.))
            .px_2()
            .gap_1()
            .justify_end()
            .flex_shrink_0()
            .bg(theme.title_bar)
            .border_t_1()
            .border_color(theme.border)
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (plugin, slot, item))| {
                        let host = self.host.clone();
                        let opens = item.opens_panel;
                        Button::new(("plugin-status", ix))
                            .ghost()
                            .xsmall()
                            .label(item.text)
                            .when_some(item.tooltip, |this, tip| this.tooltip(tip))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                host.read(cx).status_clicked(&plugin, slot);
                                if let Some(panel) = &opens {
                                    cx.emit(StatusBarEvent::OpenPanel(
                                        plugin.clone(),
                                        panel.clone(),
                                    ));
                                }
                            }))
                    }),
            )
            .into_any_element()
    }
}
