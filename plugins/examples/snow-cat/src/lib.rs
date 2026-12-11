//! Snow Cat: falling snow and a pixel cat that wanders along the bottom of
//! the window, chases the mouse, and falls asleep when nothing happens.
//!
//! The host simulates the snow and moves the cat between ticks; this plugin
//! only decides what the cat does next, about 10 times a second.

use std::sync::Mutex;

use hexa_plugin_sdk::decorations::{move_to, play, position, remove, spawn_sprite, start_particles};
use hexa_plugin_sdk::types::{Particles, Sprite};
use hexa_plugin_sdk::{Level, Plugin, WorldState, export_plugin, host};

/// Pixel cat, 16x12, facing right. `.` clear, `k` outline, `o` fur,
/// `c` cream, `p` pink, `e` eyes. Generated from a preview sheet.
const CAT: [[&str; 12]; 6] = [
    // walk1
    [
        "..........k...k.",
        ".........kpk.kpk",
        ".........koooook",
        ".........koeoeok",
        ".........kocpcck",
        "kk.....kkkoooook",
        ".kokkkkooooook..",
        "..kooooooooook..",
        "..kooocccccook..",
        "..kkkkkkkkkkkk..",
        "...k.k....k.k...",
        "...k.k....k.k...",
    ],
    // walk2
    [
        "..........k...k.",
        ".........kpk.kpk",
        ".........koooook",
        ".........koeoeok",
        ".........kocpcck",
        "kk.....kkkoooook",
        ".kokkkkooooook..",
        "..kooooooooook..",
        "..kooocccccook..",
        "..kkkkkkkkkkkk..",
        "..k...k..k...k..",
        ".k.....k.k....k.",
    ],
    // walk3
    [
        "..........k...k.",
        ".........kpk.kpk",
        ".........koooook",
        ".........koeoeok",
        ".........kocpcck",
        "kk.....kkkoooook",
        ".kokkkkooooook..",
        "..kooooooooook..",
        "..kooocccccook..",
        "..kkkkkkkkkkkk..",
        "...k.k....k.k...",
        "...k.k....k.k...",
    ],
    // walk4
    [
        "..........k...k.",
        ".........kpk.kpk",
        ".........koooook",
        ".........koeoeok",
        ".........kocpcck",
        "kk.....kkkoooook",
        ".kokkkkooooook..",
        "..kooooooooook..",
        "..kooocccccook..",
        "..kkkkkkkkkkkk..",
        "....kk.....kk...",
        "....kk.....kk...",
    ],
    // sit
    [
        "..........k...k.",
        ".........kpk.kpk",
        ".........koooook",
        ".........koeoeok",
        ".........kocpcck",
        ".......kkkoooook",
        "..kkkkkooooook..",
        "..kooooooooook..",
        "..kooocccccook..",
        "..kkkkkkkkkkkk..",
        "...kkk....kkk...",
        "................",
    ],
    // sleep
    [
        "..........k...k.",
        ".........kpk.kpk",
        ".........koooook",
        ".........kokokok",
        ".........kocpcck",
        ".......kkkoooook",
        "..kkkkkooooook..",
        "..kooooooooook..",
        "..kooocccccook..",
        "..kkkkkkkkkkkk..",
        "...kkk....kkk...",
        "................",
    ],
];

const SCALE: u32 = 3;
const CAT_W: f32 = 16.0 * SCALE as f32;
const CAT_H: f32 = 12.0 * SCALE as f32;
/// Gap between the cat's feet and the bottom of the window.
const FLOOR: f32 = 10.0;

const WALK: [u32; 4] = [0, 1, 2, 3];
const SIT: [u32; 1] = [4];
const SLEEP: [u32; 1] = [5];

/// Idle this long and the cat sleeps.
const SLEEP_AFTER_MS: u32 = 6_000;
/// The mouse counts as "playing" while it moved this recently.
const CHASE_WITHIN_MS: u32 = 1_500;

#[derive(Clone, Copy, PartialEq)]
enum Anim {
    Walk,
    Sit,
    Sleep,
}

struct Cat {
    handle: u32,
    /// `init` doesn't know the window size, so the cat is moved onto the
    /// floor on the first tick.
    placed: bool,
    anim: Option<Anim>,
    target_x: Option<f32>,
    /// Ticks left sitting before wandering again.
    rest: u32,
    rng: u32,
}

static CAT_STATE: Mutex<Option<Cat>> = Mutex::new(None);

impl Cat {
    fn random(&mut self) -> f32 {
        // xorshift32: plenty for picking where to walk.
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x % 10_000) as f32 / 10_000.0
    }

    fn set_anim(&mut self, anim: Anim) {
        if self.anim == Some(anim) {
            return;
        }
        self.anim = Some(anim);
        match anim {
            Anim::Walk => play(self.handle, &WALK, 8),
            Anim::Sit => play(self.handle, &SIT, 1),
            Anim::Sleep => play(self.handle, &SLEEP, 1),
        }
    }

    fn tick(&mut self, state: &WorldState) {
        let floor = state.height - CAT_H - FLOOR;
        if !self.placed {
            remove(self.handle);
            self.handle = spawn_sprite(&cat_sprite(), state.width * 0.3, floor);
            self.anim = None;
            self.rng ^= state.width as u32;
            self.placed = true;
        }
        let (x, _) = position(self.handle);
        let max_x = (state.width - CAT_W - 8.0).max(8.0);

        if state.idle_ms > SLEEP_AFTER_MS {
            self.target_x = None;
            move_to(self.handle, x, floor, 0.0);
            self.set_anim(Anim::Sleep);
            return;
        }

        if let Some((mx, _)) = state.mouse.filter(|_| state.idle_ms < CHASE_WITHIN_MS) {
            let target = (mx - CAT_W / 2.0).clamp(8.0, max_x);
            self.target_x = None;
            if (target - x).abs() < 6.0 {
                move_to(self.handle, x, floor, 0.0);
                self.set_anim(Anim::Sit);
            } else {
                move_to(self.handle, target, floor, 160.0);
                self.set_anim(Anim::Walk);
            }
            return;
        }

        if self.rest > 0 {
            self.rest -= 1;
            self.set_anim(Anim::Sit);
            return;
        }
        match self.target_x {
            Some(target) if (target - x).abs() > 2.0 => {
                move_to(self.handle, target, floor, 60.0);
                self.set_anim(Anim::Walk);
            }
            Some(_) => {
                // Arrived: sit for 2 to 5 seconds, then pick a new spot.
                self.target_x = None;
                self.rest = 20 + (self.random() * 30.0) as u32;
                self.set_anim(Anim::Sit);
            }
            None => {
                let target = 8.0 + self.random() * (max_x - 8.0);
                self.target_x = Some(target);
                move_to(self.handle, target, floor, 60.0);
                self.set_anim(Anim::Walk);
            }
        }
    }
}

fn cat_sprite() -> Sprite {
    let palette = vec![
        0x5b3a1eff, // k outline
        0xf4a340ff, // o fur
        0xffe0b0ff, // c cream
        0xff8fa3ff, // p pink
        0x101010ff, // e eyes
    ];
    let index = |ch: char| match ch {
        'k' => 1,
        'o' => 2,
        'c' => 3,
        'p' => 4,
        'e' => 5,
        _ => 0,
    };
    let frames = CAT
        .iter()
        .map(|rows| rows.iter().flat_map(|row| row.chars().map(index)).collect())
        .collect();
    Sprite {
        width: 16,
        height: 12,
        palette,
        frames,
        scale: SCALE,
    }
}

struct SnowCat;

impl Plugin for SnowCat {
    fn init() -> Result<(), String> {
        start_particles(Particles {
            count: 140,
            min_speed: 18.0,
            max_speed: 55.0,
            drift: 18.0,
            min_size: 2.0,
            max_size: 4.0,
            color: 0xffffffcc,
        });
        let handle = spawn_sprite(&cat_sprite(), 0.0, 0.0);
        let mut cat = Cat {
            handle,
            placed: false,
            anim: None,
            target_x: None,
            rest: 0,
            rng: 0x9e37_79b9,
        };
        cat.set_anim(Anim::Sit);
        if let Ok(mut slot) = CAT_STATE.lock() {
            *slot = Some(cat);
        }
        host::log(Level::Info, "snow-cat ready");
        Ok(())
    }

    fn tick(state: WorldState) {
        if let Ok(mut slot) = CAT_STATE.lock()
            && let Some(cat) = slot.as_mut()
        {
            cat.tick(&state);
        }
    }
}

export_plugin!(SnowCat);
