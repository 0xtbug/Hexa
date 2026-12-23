use hexa_plugin_sdk::decorations::{move_to, play, spawn_sprite, start_particles};
use hexa_plugin_sdk::types::{Particles, Sprite};

fn snow() {
    start_particles(Particles {
        count: 100,
        min_speed: 20.0,
        max_speed: 50.0,
        drift: 15.0,
        min_size: 2.0,
        max_size: 4.0,
        color: 0xffffffcc,
    });
}

fn blinking_dot() {
    let dot = Sprite {
        width: 2,
        height: 2,
        palette: vec![0xff5555ff],
        // Two frames: on, and clear.
        frames: vec![vec![1; 4], vec![0; 4]],
        scale: 4,
    };
    let dot = spawn_sprite(&dot, 20.0, 20.0);
    play(dot, &[0, 1], 2);
    // Hexa moves it smoothly from here on.
    move_to(dot, 300.0, 20.0, 60.0);
}
