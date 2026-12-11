//! The decoration layer: a view over the whole window that draws what
//! plugins asked for, at most 30 times a second and only while the window
//! is active and some plugin has decorations.

use std::time::{Duration, Instant};

use gpui_kit::*;

use crate::host::PluginHost;
use hexa_plugin_runtime::WorldState;

/// Frames per second for decorations, whatever the display rate.
const FPS: u64 = 30;
/// Plugins tick every this many frames (10 Hz at 30 fps).
const TICK_EVERY: u32 = 3;
/// How often to check again while nothing is drawn.
const IDLE_CHECK: Duration = Duration::from_millis(500);

pub struct DecorLayer {
    host: Entity<PluginHost>,
    frame: u32,
    last_frame: Instant,
    last_mouse: Option<Point<Pixels>>,
    last_activity: Instant,
    _subscription: Subscription,
}

impl DecorLayer {
    pub fn new(host: Entity<PluginHost>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&host, |_, _, cx| cx.notify());
        cx.spawn(async move |this, cx| {
            loop {
                let busy = this
                    .update(cx, |layer, cx| {
                        let busy = layer.host.read(cx).decorating();
                        if busy {
                            cx.notify();
                        }
                        busy
                    })
                    .ok();
                let Some(busy) = busy else {
                    return;
                };
                let wait = if busy {
                    Duration::from_millis(1000 / FPS)
                } else {
                    IDLE_CHECK
                };
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
        let now = Instant::now();
        DecorLayer {
            host,
            frame: 0,
            last_frame: now,
            last_mouse: None,
            last_activity: now,
            _subscription: subscription,
        }
    }

    fn advance(&mut self, window: &Window, cx: &mut App) {
        let now = Instant::now();
        let dt = now
            .duration_since(self.last_frame)
            .min(Duration::from_millis(250));
        self.last_frame = now;
        let viewport = window.viewport_size();
        let (width, height) = (f32::from(viewport.width), f32::from(viewport.height));
        let mouse = window.mouse_position();
        let inside = mouse.x >= px(0.)
            && mouse.y >= px(0.)
            && mouse.x < viewport.width
            && mouse.y < viewport.height;
        let mouse = inside.then_some(mouse);
        if mouse != self.last_mouse {
            self.last_mouse = mouse;
            self.last_activity = now;
        }
        self.frame = self.frame.wrapping_add(1);
        let tick = self.frame.is_multiple_of(TICK_EVERY).then(|| WorldState {
            width,
            height,
            mouse: mouse.map(|p| (f32::from(p.x), f32::from(p.y))),
            idle_ms: u32::try_from(now.duration_since(self.last_activity).as_millis())
                .unwrap_or(u32::MAX),
        });
        self.host
            .update(cx, |host, _| host.advance_decor(dt, (width, height), tick));
    }
}

impl Render for DecorLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = self.host.read(cx);
        if !host.decorating() {
            self.last_frame = Instant::now();
            return div().into_any_element();
        }
        // Freeze, and skip plugin ticks, while the window is in the background.
        if window.is_window_active() {
            self.advance(window, cx);
        } else {
            self.last_frame = Instant::now();
        }
        let quads = self.host.read(cx).decor().quads();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                for (bounds, color) in quads {
                    window.paint_quad(fill(bounds, color));
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }
}
