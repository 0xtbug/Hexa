//! Decorations: particles and sprites that plugins asked for, simulated
//! and drawn by the host. [`DecorState`] holds no window; the decoration
//! layer view advances it each frame and paints its quads.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use gpui_kit::{Bounds, Hsla, Pixels, point, px, rgba, size};

use crate::runtime::{DecorChange, Particles, Sprite};

/// Particles one plugin may have at once.
pub const MAX_PARTICLES: u32 = 500;
/// Sprites one plugin may have at once.
pub const MAX_SPRITES: usize = 16;

struct Flake {
    x: f32,
    y: f32,
    speed: f32,
    size: f32,
    phase: f32,
}

struct SpriteState {
    sprite: Sprite,
    palette: Vec<Hsla>,
    x: f32,
    y: f32,
    target: (f32, f32),
    speed: f32,
    frames: Vec<u32>,
    fps: u32,
    clock: f32,
    facing_left: bool,
}

/// A sprite as the host sees it, for tests and the Plugins page.
#[derive(Clone, Debug, PartialEq)]
pub struct SpriteView {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub target: (f32, f32),
    pub speed: f32,
    pub frames: Vec<u32>,
    pub facing_left: bool,
}

#[derive(Default)]
struct PluginDecor {
    /// The flakes are made once the window size is known.
    particles: Option<(Particles, Vec<Flake>)>,
    sprites: BTreeMap<u32, SpriteState>,
}

impl PluginDecor {
    fn is_empty(&self) -> bool {
        self.particles.is_none() && self.sprites.is_empty()
    }
}

pub struct DecorState {
    plugins: BTreeMap<String, PluginDecor>,
    width: f32,
    height: f32,
    /// Seconds since the first frame, for the flakes' sway.
    time: f32,
    rng: u32,
}

impl Default for DecorState {
    fn default() -> Self {
        DecorState {
            plugins: BTreeMap::new(),
            width: 0.0,
            height: 0.0,
            time: 0.0,
            rng: 0x2545_f491,
        }
    }
}

impl DecorState {
    fn random(&mut self) -> f32 {
        // xorshift32: placement of snow needs no better.
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x % 100_000) as f32 / 100_000.0
    }

    fn new_flake(&mut self, p: &Particles, anywhere: bool) -> Flake {
        Flake {
            x: self.random() * self.width,
            y: if anywhere {
                self.random() * self.height
            } else {
                -p.max_size
            },
            speed: p.min_speed + self.random() * (p.max_speed - p.min_speed),
            size: (p.min_size + self.random() * (p.max_size - p.min_size)).round(),
            phase: self.random() * std::f32::consts::TAU,
        }
    }

    /// Applies one decorations call from `plugin`. Calls past the caps or
    /// for unknown sprites are ignored.
    pub fn apply(&mut self, plugin: &str, change: DecorChange) {
        let decor = self.plugins.entry(plugin.to_string()).or_default();
        match change {
            DecorChange::StartParticles(mut p) => {
                p.count = p.count.min(MAX_PARTICLES);
                decor.particles = Some((p, Vec::new()));
            }
            DecorChange::Spawn { id, sprite, x, y } => {
                if decor.sprites.len() < MAX_SPRITES {
                    let palette = sprite.palette.iter().map(|&c| rgba(c).into()).collect();
                    decor.sprites.insert(
                        id,
                        SpriteState {
                            sprite,
                            palette,
                            x,
                            y,
                            target: (x, y),
                            speed: 0.0,
                            frames: vec![0],
                            fps: 1,
                            clock: 0.0,
                            facing_left: false,
                        },
                    );
                }
            }
            DecorChange::Play { id, frames, fps } => {
                if let Some(s) = decor.sprites.get_mut(&id) {
                    let count = s.sprite.frames.len() as u32;
                    s.frames = frames.into_iter().filter(|&f| f < count).collect();
                    if s.frames.is_empty() {
                        s.frames.push(0);
                    }
                    s.fps = fps.clamp(1, 30);
                    s.clock = 0.0;
                }
            }
            DecorChange::MoveTo { id, x, y, speed } => {
                if let Some(s) = decor.sprites.get_mut(&id) {
                    s.target = (x, y);
                    s.speed = speed.max(0.0);
                }
            }
            DecorChange::Remove(id) => {
                decor.sprites.remove(&id);
            }
            DecorChange::Clear => {
                decor.particles = None;
                decor.sprites.clear();
            }
        }
        if self.plugins.get(plugin).is_some_and(PluginDecor::is_empty) {
            self.plugins.remove(plugin);
        }
    }

    /// Moves everything on by `dt` in a window of `size` (width, height).
    pub fn advance(&mut self, dt: Duration, (width, height): (f32, f32)) {
        self.width = width;
        self.height = height;
        let dt = dt.as_secs_f32();
        self.time += dt;
        let ids: Vec<String> = self.plugins.keys().cloned().collect();
        for id in ids {
            let Some(mut decor) = self.plugins.remove(&id) else {
                continue;
            };
            if let Some((p, flakes)) = decor.particles.as_mut() {
                if flakes.len() < p.count as usize && width > 0.0 && height > 0.0 {
                    let p = p.clone();
                    while flakes.len() < p.count as usize {
                        flakes.push(self.new_flake(&p, true));
                    }
                }
                for ix in 0..flakes.len() {
                    flakes[ix].y += flakes[ix].speed * dt;
                    if flakes[ix].y > height {
                        let p = p.clone();
                        flakes[ix] = self.new_flake(&p, false);
                    }
                }
            }
            for s in decor.sprites.values_mut() {
                let (dx, dy) = (s.target.0 - s.x, s.target.1 - s.y);
                let dist = (dx * dx + dy * dy).sqrt();
                let step = s.speed * dt;
                if dist > 0.5 && step > 0.0 {
                    if dx.abs() > 0.5 {
                        s.facing_left = dx < 0.0;
                    }
                    let k = (step / dist).min(1.0);
                    s.x += dx * k;
                    s.y += dy * k;
                }
                s.clock += dt;
            }
            self.plugins.insert(id, decor);
        }
    }

    /// Whether any plugin has something on screen.
    pub fn is_active(&self) -> bool {
        !self.plugins.is_empty()
    }

    /// The plugins that have decorations, which are the ones to tick.
    pub fn active_plugins(&self) -> Vec<String> {
        self.plugins.keys().cloned().collect()
    }

    /// Where each of the plugin's sprites is now.
    pub fn positions(&self, plugin: &str) -> HashMap<u32, (f32, f32)> {
        self.plugins
            .get(plugin)
            .map(|d| d.sprites.iter().map(|(id, s)| (*id, (s.x, s.y))).collect())
            .unwrap_or_default()
    }

    pub fn sprites(&self, plugin: &str) -> Vec<SpriteView> {
        self.plugins
            .get(plugin)
            .map(|d| {
                d.sprites
                    .iter()
                    .map(|(id, s)| SpriteView {
                        id: *id,
                        x: s.x,
                        y: s.y,
                        target: s.target,
                        speed: s.speed,
                        frames: s.frames.clone(),
                        facing_left: s.facing_left,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn particle_count(&self, plugin: &str) -> usize {
        self.plugins
            .get(plugin)
            .and_then(|d| d.particles.as_ref())
            .map_or(0, |(_, flakes)| flakes.len())
    }

    /// Drops everything a plugin drew (it was disabled or stopped).
    pub fn remove_plugin(&mut self, plugin: &str) {
        self.plugins.remove(plugin);
    }

    /// Squares to paint, in window coordinates.
    pub fn quads(&self) -> Vec<(Bounds<Pixels>, Hsla)> {
        let mut quads = Vec::new();
        for decor in self.plugins.values() {
            if let Some((p, flakes)) = &decor.particles {
                let color: Hsla = rgba(p.color).into();
                for f in flakes {
                    let x = f.x + (self.time * 0.8 + f.phase).sin() * p.drift;
                    quads.push((
                        Bounds::new(
                            point(px(x.round()), px(f.y.round())),
                            size(px(f.size), px(f.size)),
                        ),
                        color,
                    ));
                }
            }
            for s in decor.sprites.values() {
                let frame_ix = (s.clock * s.fps as f32) as usize % s.frames.len().max(1);
                let Some(pixels) = s
                    .frames
                    .get(frame_ix)
                    .and_then(|&f| s.sprite.frames.get(f as usize))
                else {
                    continue;
                };
                let scale = s.sprite.scale.max(1) as f32;
                let w = (s.sprite.width as usize).max(1);
                for (i, &ix) in pixels.iter().enumerate() {
                    if ix == 0 {
                        continue;
                    }
                    let Some(&color) = s.palette.get(ix as usize - 1) else {
                        continue;
                    };
                    let (mut col, row) = (i % w, i / w);
                    if s.facing_left {
                        col = w - 1 - col;
                    }
                    let x = (s.x + col as f32 * scale).round();
                    let y = (s.y + row as f32 * scale).round();
                    quads.push((
                        Bounds::new(point(px(x), px(y)), size(px(scale), px(scale))),
                        color,
                    ));
                }
            }
        }
        quads
    }
}
