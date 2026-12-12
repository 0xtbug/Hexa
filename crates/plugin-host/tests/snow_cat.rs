//! The snow-cat example driven headless: the plugin decides at 10 Hz, the
//! host's decoration state moves the cat in between.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "test code: a panic is a test failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use hexa_plugin_host::{
    DecorChange, DecorState, Effect, Engine, HostCtx, Instance, Particles, Permission, Sprite,
    SpriteView, WorldState, load_component,
};

const W: f32 = 1200.0;
const H: f32 = 800.0;
const FLOOR_Y: f32 = H - 36.0 - 10.0;

fn world(mouse: Option<(f32, f32)>, idle_ms: u32) -> WorldState {
    WorldState {
        width: W,
        height: H,
        mouse,
        idle_ms,
    }
}

struct Rig {
    instance: Instance,
    decor: DecorState,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let wasm = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../plugin-runtime/tests/fixtures/snow-cat.wasm");
        let engine = Engine::shared().unwrap();
        let (component, _) = load_component(engine, &wasm, &dir.path().join("cache")).unwrap();
        let ctx = HostCtx {
            plugin_id: "cat".into(),
            granted: BTreeSet::from([Permission::Decorations]),
            kv: Some(BTreeMap::new()),
            log_path: dir.path().join("cat.log"),
            local: None,
            network: Default::default(),
            files_dir: None,
            plugin_dir: None,
        };
        let mut instance = Instance::new(engine, &component, ctx).unwrap();
        instance.call_init().unwrap();
        let mut rig = Rig {
            instance,
            decor: DecorState::default(),
            _dir: dir,
        };
        rig.apply();
        rig.decor.advance(Duration::from_millis(100), (W, H));
        rig
    }

    fn apply(&mut self) {
        for effect in self.instance.take_effects() {
            if let Effect::Decor(change) = effect {
                self.decor.apply("cat", change);
            }
        }
    }

    /// Ticks the plugin and lets the host simulate 100 ms, like the app.
    fn run(&mut self, w: &WorldState, ticks: u32) {
        for _ in 0..ticks {
            self.instance.set_positions(self.decor.positions("cat"));
            self.instance.call_tick(*w).unwrap();
            self.apply();
            self.decor.advance(Duration::from_millis(100), (W, H));
        }
    }

    fn cat(&self) -> SpriteView {
        let sprites = self.decor.sprites("cat");
        assert_eq!(sprites.len(), 1, "{sprites:?}");
        sprites[0].clone()
    }
}

#[test]
fn snow_cat_wanders_chases_and_sleeps() {
    let mut rig = Rig::new();
    assert_eq!(rig.decor.particle_count("cat"), 140);
    assert_eq!(rig.cat().frames, vec![4], "starts sitting");
    assert!(rig.decor.is_active());

    // No mouse: it picks a spot and walks there along the floor.
    rig.run(&world(None, 3_000), 1);
    assert_eq!(rig.cat().frames, vec![0, 1, 2, 3], "walks");
    assert_eq!(rig.cat().target.1, FLOOR_Y);
    assert_eq!(rig.cat().speed, 60.0);

    // Mouse moving on the left: it runs there, facing left.
    rig.run(&world(Some((100.0, 400.0)), 200), 1);
    assert_eq!(rig.cat().speed, 160.0, "chases faster");
    assert_eq!(rig.cat().target.0, 100.0 - 24.0);
    rig.run(&world(Some((100.0, 400.0)), 200), 3);
    assert!(rig.cat().facing_left);

    // Given time it reaches the cursor and sits.
    rig.run(&world(Some((100.0, 400.0)), 200), 60);
    assert!((rig.cat().x - 76.0).abs() < 6.0, "x = {}", rig.cat().x);
    assert_eq!(rig.cat().frames, vec![4], "sits at the cursor");

    // Nothing happens for 7 seconds: it sleeps and stays put.
    let x = rig.cat().x;
    rig.run(&world(Some((100.0, 400.0)), 7_000), 10);
    assert_eq!(rig.cat().frames, vec![5], "sleeps");
    assert_eq!(rig.cat().x, x);
    assert!(!rig.decor.quads().is_empty());
}

fn sprite() -> Sprite {
    Sprite {
        width: 1,
        height: 1,
        palette: vec![0xffffffff],
        frames: vec![vec![1]],
        scale: 1,
    }
}

#[test]
fn caps_limit_particles_and_sprites() {
    let mut decor = DecorState::default();
    decor.apply(
        "p",
        DecorChange::StartParticles(Particles {
            count: 10_000,
            min_speed: 1.0,
            max_speed: 2.0,
            drift: 0.0,
            min_size: 1.0,
            max_size: 1.0,
            color: 0xffffffff,
        }),
    );
    for id in 0..20 {
        decor.apply(
            "p",
            DecorChange::Spawn {
                id,
                sprite: sprite(),
                x: 0.0,
                y: 0.0,
            },
        );
    }
    decor.advance(Duration::from_millis(16), (100.0, 100.0));
    assert_eq!(decor.particle_count("p"), 500);
    assert_eq!(decor.sprites("p").len(), 16);

    // Another plugin has its own allowance, and removing one plugin leaves
    // the other.
    decor.apply(
        "q",
        DecorChange::Spawn {
            id: 0,
            sprite: sprite(),
            x: 0.0,
            y: 0.0,
        },
    );
    assert_eq!(decor.sprites("q").len(), 1);
    decor.remove_plugin("p");
    assert_eq!(decor.particle_count("p"), 0);
    assert!(decor.is_active());
    decor.apply("q", DecorChange::Clear);
    assert!(!decor.is_active());
}
