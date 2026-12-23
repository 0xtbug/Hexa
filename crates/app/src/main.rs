#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod backup;
mod chrome;
mod icons;
mod known_hosts;
mod layout;
mod login;
mod logs;
mod menus;
mod palette;
mod panels;
mod plugin_terminal;
mod section;
mod serial;
mod ssh;
mod status_bar;
mod templates;
mod updater;
mod workspace;

use std::rc::Rc;

use gpui_kit::component::TitleBar;
use gpui_kit::*;

use crate::workspace::Workspace;

/// Portable mode: when the program's file name contains "portable", or a
/// `data` folder sits next to it, Hexa keeps everything in that `data`
/// folder instead of the user's data directory, so it can run from a USB
/// drive. `HEXA_DATA_DIR`, when set, still wins.
fn use_portable_data_dir() {
    if std::env::var_os("HEXA_DATA_DIR").is_some() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let Some(dir) = exe.parent() else {
        return;
    };
    let named_portable = exe
        .file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.to_ascii_lowercase().contains("portable"));
    let data = dir.join("data");
    if named_portable || data.is_dir() {
        // SAFETY: runs first thing in `main`, before any other thread exists.
        unsafe { std::env::set_var("HEXA_DATA_DIR", &data) };
    }
}

fn main() {
    use_portable_data_dir();
    gpui_kit::application()
        .with_assets(icons::AppAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            hexa_theme::init(cx);
            hexa_terminal::init(cx);
            menus::init(cx);

            let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(720.), px(480.))),
                ..TitleBar::window_options()
            };

            // Hosts, vault and known hosts live in one SQLite file in the
            // user's data directory; without it there is nothing to show.
            let store = match hexa_store::Store::open_default() {
                Ok(store) => Rc::new(store),
                Err(err) => {
                    eprintln!("hexa: cannot open the database: {err:#}");
                    cx.quit();
                    return;
                }
            };

            updater::init(store.clone(), cx);
            hexa_settings::window_look(&store).set(cx);

            #[expect(clippy::expect_used, reason = "no window means nothing to run")]
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("Hexa");
                hexa_theme::WindowLook::get(cx).apply_to(window);
                cx.new(|cx| Workspace::new(store, window, cx))
            })
            .expect("failed to open the Hexa window");

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
