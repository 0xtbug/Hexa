# API reference

Every call and event of plugin API 0.9, with the names of the Rust SDK. New
here? Start with [Your first plugin](first-plugin.md).

- A call that has to wait (for a server, a file, or the user's answer)
  returns a request id at once. The answer comes later to the `on_…` method
  named with it, with the same id; `requests::Pending` helps to match them.
- Every call that can fail returns `Result<_, String>` with a reason you can
  show or log. A call without its permission fails that way too.
- "Permission" names what to put under `[permissions]` in `plugin.toml`; see
  [the manifest](manifest.md).
- All of it is under `hexa_plugin_sdk::`, such as
  `hexa_plugin_sdk::terminal::watch`.

This page is made from the source by a test, so it can't fall behind. The
sample code is built in CI.

| | |
|---|---|
| Basics | [`host`](#host), [`commands`](#commands), [`storage`](#storage), [`timers`](#timers) |
| What the user sees | [`ui`](#ui), [`pages`](#pages), [`appearance`](#appearance), [`theme`](#theme), [`decorations`](#decorations) |
| Sessions and terminals | [`sessions`](#sessions), [`terminal`](#terminal), [`terminals`](#terminals) |
| Servers | [`remote`](#remote), [`sftp`](#sftp), [`forwards`](#forwards), [`hosts`](#hosts), [`secrets`](#secrets), [`snippets`](#snippets) |
| This PC | [`local`](#local), [`programs`](#programs), [`clipboard`](#clipboard), [`files`](#files) |
| The network and other plugins | [`http`](#http), [`sockets`](#sockets), [`messages`](#messages) |
| Also | [Events](#events), [shared types](#types), [the `Plugin` trait](#the-plugin-trait) |

## The `Plugin` trait

A plugin is a type that implements `Plugin`, passed to `export_plugin!`.

| Method | When |
|---|---|
| `init() -> Result<(), String>` | Once after Hexa loads the plugin. Register commands, start timers and set status items here. An error stops the plugin and is shown to the user. |
| `run_command(id: String) -> Result<(), String>` | One of its commands was picked in the palette or with its shortcut. An error is shown to the user. |
| `tick(state: WorldState)` | About 10 times a second, only while the plugin has decorations. |
| `on_any_event(event: &Event)` | Every event, before the method for its kind; for logging. |
| `on_…` | One kind of event each: see [Events](#events). |

## Basics

### host

Always available, no permission needed.

```rust
use hexa_plugin_sdk::{Level, host};

fn saved(name: &str) {
    // For the author, in the plugin's log file.
    host::log(Level::Info, &format!("saved {name}"));
    // For the user, in Hexa's window.
    host::notify(Level::Success, "Saved.");
}
```

#### `host::log`

```rust
host::log(level: types::Level, text: &str)
```

A line in the plugin's own log file.

#### `host::notify`

```rust
host::notify(level: types::Level, text: &str)
```

A notification in Hexa's window.

### commands

Permission `commands`: entries in the command palette.

```rust
use hexa_plugin_sdk::commands::{self, Command};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        commands::register(&Command {
            id: "greet".into(),
            title: "Say hello".into(),
            keywords: vec!["hi".into()],
            shortcut: Some("ctrl-alt-h".into()),
        })
    }

    // An error returned here is shown to the user.
    fn run_command(id: String) -> Result<(), String> {
        match id.as_str() {
            "greet" => host::notify(Level::Info, "Hello!"),
            _ => return Err(format!("unknown command {id}")),
        }
        Ok(())
    }
}
```

More: [Shortcuts](behavior.md#shortcuts).

#### `commands::register`

```rust
commands::register(cmd: &Command) -> Result<(), String>
```

Adds a command, or replaces the one with its id. Fails for a shortcut
that isn't in the form `command.shortcut` describes.

#### struct `commands::Command`

| Field | |
|---|---|
| `id: String` | Unique within the plugin; passed back to `run_command`. |
| `title: String` |  |
| `keywords: Vec<String>` | Extra words the palette search matches. |
| `shortcut: Option<String>` | A suggested shortcut, such as "ctrl-alt-m": at least two of `ctrl`, `alt`, `shift` and `secondary` (Cmd on macOS, Ctrl elsewhere), not only `shift`, then a letter, a digit or `f1` to `f12`. It is left unset while something else uses the keys; the user can change it in Settings. |

### storage

Permission `storage`: a small key/value store, sealed with the vault
key. While the vault is locked, `get` returns none and `set` fails.

```rust
use hexa_plugin_sdk::{kv, storage};

fn count_up() -> Result<u32, String> {
    // `kv` stores text; `storage` takes any bytes.
    let count = kv::get_str("count").and_then(|c| c.parse().ok());
    let count = count.unwrap_or(0) + 1;
    kv::set_str("count", &count.to_string())?;
    Ok(count)
}

fn start_over() {
    storage::remove("count");
}
```

#### `storage::get`

```rust
storage::get(key: &str) -> Option<Vec<u8>>
```

#### `storage::set`

```rust
storage::set(key: &str, value: &[u8]) -> Result<(), String>
```

#### `storage::remove`

```rust
storage::remove(key: &str)
```

### timers

No permission: timers fire `on_timer` through `on_…`.

```rust
use hexa_plugin_sdk::{Plugin, timers};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        timers::set_interval(30_000);
        Ok(())
    }

    // `id` is what set_interval or set_timeout returned.
    fn on_timer(_id: u32) {
        refresh();
    }
}

fn refresh() {}
```

#### `timers::set_interval`

```rust
timers::set_interval(ms: u32) -> u32
```

Every `ms` milliseconds (raised to 250 if lower). Returns the timer id.

#### `timers::set_timeout`

```rust
timers::set_timeout(ms: u32) -> u32
```

Once, after `ms` milliseconds. Returns the timer id.

#### `timers::clear`

```rust
timers::clear(id: u32)
```

## What the user sees

### ui

Permission `ui` (granted by default): status bar items, a panel, and
dialogs, drawn by Hexa in its own style.

```rust
use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::ui::{self, ButtonStyle, MenuPick, MenuPlace, PanelBuilder, menu_item};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        // Clicking the status item opens the panel "main".
        ui::status(0, "3 jobs", Some("Running jobs"))?;
        ui::set_menu(&[menu_item(MenuPlace::Host, "check", "Check this host")])?;
        PanelBuilder::new("Jobs")
            .stat("Running", "3")
            .bar("Done", "42%", 0.42)
            .row(|r| {
                r.button("refresh", "Refresh").styled_button(
                    "stop",
                    "Stop all",
                    ButtonStyle::Danger,
                    Some("square"),
                )
            })
            .show()
    }

    fn on_click(id: String) {
        if id == "stop" {
            // The answer arrives in on_confirmed, with the id this returns.
            ui::confirm("Stop all jobs?", "They can't be continued.");
        }
    }

    fn on_confirmed(_id: u32, yes: bool) {
        if yes { /* stop them */ }
    }

    fn on_menu_picked(pick: MenuPick) {
        if let Some(_host) = pick.host { /* check it */ }
    }
}
```

More: [Panels](behavior.md#panels), [More widgets](behavior.md#more-widgets), [Layout](behavior.md#layout), [Tabs](behavior.md#tabs), [Menus and title bar buttons](behavior.md#menus-and-title-bar-buttons).

#### `ui::set_status`

```rust
ui::set_status(slot: u8, item: Option<&StatusItem>) -> Result<(), String>
```

Slots 0 to 2; none removes the item.

#### `ui::set_panel`

```rust
ui::set_panel(id: &str, title: &str, widgets: &[Widget]) -> Result<(), String>
```

Adds or replaces the panel `id` (1 to 32 lowercase letters, digits
and dashes); at most 4 panels per plugin and 200 widgets each.

#### `ui::clear_panel`

```rust
ui::clear_panel(id: &str)
```

#### `ui::set_tab`

```rust
ui::set_tab(id: &str, title: &str, widgets: &[Widget]) -> Result<(), String>
```

Adds or replaces a tab in the title bar, with the same ids and widgets
as a panel; at most 8 per plugin. It shows once `open_tab` is called
and stays until the user or `clear_tab` closes it.

#### `ui::open_tab`

```rust
ui::open_tab(id: &str) -> Result<(), String>
```

Brings the tab to the front of the active window.

#### `ui::clear_tab`

```rust
ui::clear_tab(id: &str)
```

#### `ui::set_menu`

```rust
ui::set_menu(items: &[MenuItem]) -> Result<(), String>
```

Replaces the plugin's menu items: at most 5 per place, 2 in the
toolbar. Picks arrive as `on_menu_picked`.

#### `ui::reload_files`

```rust
ui::reload_files()
```

Shows the SFTP tab's folders again, after changing files in them.

#### `ui::confirm`

```rust
ui::confirm(title: &str, text: &str) -> u32
```

Yes/no; the answer arrives as `on_confirmed`.

#### `ui::prompt`

```rust
ui::prompt(title: &str, label: &str, default: &str) -> u32
```

A line of text; the answer arrives as `on_prompted`.

#### struct `ui::Bar`

| Field | |
|---|---|
| `label: String` |  |
| `value: String` |  |
| `fraction: f32` | From 0 to 1. |

#### struct `ui::Chart`

| Field | |
|---|---|
| `label: String` |  |
| `points: Vec<f32>` | Oldest first, at most 120; drawn scaled to their maximum. |

#### struct `ui::Button`

| Field | |
|---|---|
| `id: String` |  |
| `label: String` |  |

#### struct `ui::Input`

| Field | |
|---|---|
| `id: String` |  |
| `label: String` |  |
| `value: String` |  |

#### struct `ui::Toggle`

| Field | |
|---|---|
| `id: String` |  |
| `label: String` |  |
| `on: bool` |  |

#### struct `ui::Row`

One line of a `rows` widget; clicking it sends `on_click`.

| Field | |
|---|---|
| `id: String` |  |
| `title: String` |  |
| `detail: Option<String>` | A second, dimmer line. |
| `trailing: Option<String>` | Text on the right, such as a size or a state. |

#### struct `ui::Image`

A file from the plugin's `assets/` folder: PNG, JPEG, GIF, WebP or
SVG, at most 1 MB, drawn at 1 to 512 pixels each way.

| Field | |
|---|---|
| `path: String` | Such as "assets/logo.png". |
| `width: u16` |  |
| `height: u16` |  |

#### struct `ui::TableRow`

| Field | |
|---|---|
| `id: String` | Sent as `on_click` when the row is clicked; empty for a row that isn't clickable. |
| `cells: Vec<String>` |  |

#### struct `ui::Table`

A heading row and rows of cells.

| Field | |
|---|---|
| `columns: Vec<String>` |  |
| `rows: Vec<TableRow>` | At most 500. |

#### struct `ui::Choice`

| Field | |
|---|---|
| `id: String` |  |
| `label: String` |  |

#### struct `ui::Select`

A dropdown; a pick arrives as `on_input`.

| Field | |
|---|---|
| `id: String` |  |
| `label: String` |  |
| `options: Vec<Choice>` | At most 200. |
| `selected: Option<String>` | The id of the choice shown. |

#### enum `ui::Color`

A color that follows the theme, or a fixed one.

| Case | |
|---|---|
| `Text` |  |
| `Muted` |  |
| `Accent` |  |
| `Success` |  |
| `Warning` |  |
| `Danger` |  |
| `Info` |  |
| `Rgb(u32)` | 0xRRGGBB. |

#### enum `ui::TextSize`

`Small`, `Normal`, `Large`, `Title`

#### struct `ui::Label`

Text with a style.

| Field | |
|---|---|
| `text: String` |  |
| `color: Color` |  |
| `size: TextSize` |  |
| `bold: bool` |  |
| `mono: bool` | In the terminal's font. |

#### struct `ui::Meter`

A `Bar` in a color.

| Field | |
|---|---|
| `label: String` |  |
| `value: String` |  |
| `fraction: f32` |  |
| `color: Color` |  |

#### enum `ui::ButtonStyle`

`Normal`, `Primary`, `Danger`, `Quiet`

#### struct `ui::StyledButton`

| Field | |
|---|---|
| `id: String` |  |
| `label: String` |  |
| `style: ButtonStyle` |  |
| `icon: Option<String>` | A Lucide name such as "play". |

#### enum `ui::Layout`

| Case | |
|---|---|
| `Column` | Below each other. |
| `Row` | Beside each other, sharing the width evenly. |
| `Flow` | Beside each other, each as wide as it needs, wrapping. |
| `Grid(u8)` | This many columns, 1 to 6, filled row by row. |

#### struct `ui::Group`

Lays out the widgets up to its `GroupEnd`. Groups nest 6 deep.

| Field | |
|---|---|
| `layout: Layout` |  |
| `gap: u8` | Pixels between the widgets, at most 48. |
| `padding: u8` | Pixels around them, at most 48. |
| `background: Option<Color>` |  |
| `border: Option<Color>` |  |

#### enum `ui::Widget`

| Case | |
|---|---|
| `Heading(String)` |  |
| `Text(String)` |  |
| `Stat((String, String))` | Label and value. |
| `Bar(Bar)` |  |
| `Chart(Chart)` |  |
| `Button(Button)` |  |
| `Input(Input)` |  |
| `Toggle(Toggle)` |  |
| `Separator` |  |
| `Rows(Vec<Row>)` | At most 100 rows. |
| `Image(Image)` |  |
| `Markdown(String)` | Markdown: headings, lists, emphasis, code and https links. At most 20000 characters; images and HTML aren't shown. |
| `Table(Table)` |  |
| `Select(Select)` |  |
| `Password(Button)` | A field that hides what is typed; changes arrive as `on_input`. Its value is never put back by Hexa. |
| `TextArea(Input)` | A field of several lines. |
| `Label(Label)` |  |
| `Meter(Meter)` |  |
| `StyledButton(StyledButton)` |  |
| `GroupStart(Group)` | Every start needs its `GroupEnd`; both count as widgets. |
| `GroupEnd` |  |

#### struct `ui::StatusItem`

| Field | |
|---|---|
| `text: String` | One line, at most 80 characters. |
| `tooltip: Option<String>` |  |
| `opens_panel: Option<String>` | Clicking opens the plugin's panel with this id (an event is sent either way). |

#### enum `ui::MenuPlace`

Where a menu item shows.

| Case | |
|---|---|
| `Host` | Right-click on a saved host. |
| `Terminal` | Right-click in a terminal. |
| `Tab` | Right-click on a session's tab. |
| `Toolbar` | A button in the title bar. |
| `Sftp` | Right-click on files in the SFTP tab. |

#### struct `ui::MenuItem`

| Field | |
|---|---|
| `id: String` | 1 to 64 characters. |
| `label: String` | At most 40 characters; shown with the plugin's name. |
| `place: MenuPlace` |  |

#### struct `ui::FilePick`

A file or folder in the SFTP tab.

| Field | |
|---|---|
| `path: String` | Its full path. |
| `is_folder: bool` |  |
| `on_this_pc: bool` | On this PC, not on the server. |

#### struct `ui::MenuPick`

Which item was picked, and on what.

| Field | |
|---|---|
| `id: String` |  |
| `place: MenuPlace` |  |
| `host: Option<u64>` | The host right-clicked, or the session's saved host; for `Sftp`, the host the tab is connected to. |
| `session: Option<u64>` | The session right-clicked, or for `Toolbar` the one in front; for `Sftp`, an open session on the same host. |
| `files: Vec<FilePick>` | For `Sftp`, what the item was picked on; otherwise empty. |

### pages

Permission `pages`: the list of pages at the left. It lasts while the
plugin runs.

```rust
use hexa_plugin_sdk::pages::{self, NewPage, Page, PageChange};
use hexa_plugin_sdk::ui::PanelBuilder;

fn change_pages() -> Result<(), String> {
    // A page shows one of the plugin's tabs, so set the tab first.
    PanelBuilder::new("Dashboard")
        .id("dashboard")
        .text("Hello")
        .show_as_tab()?;
    let logs = PageChange {
        page: Page::Logs,
        hidden: true,
        title: None,
        icon: None,
        replaced_by: None,
    };
    let dashboard = NewPage {
        tab: "dashboard".into(),
        title: "Dashboard".into(),
        icon: "layout-dashboard".into(),
    };
    pages::customize(&[logs], &[dashboard])
}
```

More: [Hexa's pages](behavior.md#hexas-pages).

#### `pages::customize`

```rust
pages::customize(changes: &[PageChange], new_pages: &[NewPage]) -> Result<(), String>
```

Replaces what the plugin changed before; two empty lists undo it. At
most 4 new pages. Plugins and Settings always stay as they are.

#### enum `pages::Page`

`Hosts`, `Keychain`, `PortForwarding`, `Snippets`, `KnownHosts`, `Logs`

#### struct `pages::PageChange`

| Field | |
|---|---|
| `page: Page` |  |
| `hidden: bool` | Takes it off the list; Hosts can't be hidden. The command palette still opens it. |
| `title: Option<String>` | 1 to 40 characters. |
| `icon: Option<String>` | A Lucide name such as "server". |
| `replaced_by: Option<String>` | Shows the plugin's tab with this id in the page's place, with a button that goes to Hexa's own page. |

#### struct `pages::NewPage`

A page of the plugin's own, after Hexa's.

| Field | |
|---|---|
| `tab: String` | The id of a tab set with `ui::set_tab`, whose widgets it shows. |
| `title: String` |  |
| `icon: String` |  |

### appearance

Permission `appearance`: how Hexa looks. Color schemes for terminals
come from the `themes` list in `plugin.toml`, not from a call.

```rust
use hexa_plugin_sdk::appearance::{self, Look, UiColors};

fn restyle() -> Result<(), String> {
    // What is left out stays as the user has it.
    let dark = UiColors {
        background: Some(0x101418),
        text: Some(0xe6edf3),
        accent: Some(0x4fd1a5),
        accent_text: Some(0x06281d),
        muted_text: None,
        sidebar: None,
        title_bar: None,
        surface: None,
        menu: None,
        border: None,
    };
    appearance::set_look(&Look {
        dark: Some(dark),
        light: None,
        font: None,
        font_size: None,
        radius: Some(10.0),
        terminal_font: None,
        terminal_font_size: None,
        terminal_scheme: None,
    })?;
    appearance::set_icons(&[("server".into(), "assets/server.svg".into())])
}
```

More: [Hexa's look](behavior.md#hexas-look), [Window background and themes](behavior.md#window-background-and-themes).

#### `appearance::set_backdrop`

```rust
appearance::set_backdrop(backdrop: Backdrop, opacity: f32) -> Result<(), String>
```

Sets the backdrop of every Hexa window, saved as the user's own
Settings choice. `opacity` (0.0 to 1.0) is how solid the window's
surfaces stay, raised to 0.5 so text stays readable; Opaque ignores it.
Mica and Mica Alt need Windows 11 and look blurred or transparent
elsewhere. Fails for an opacity outside 0.0 to 1.0.

#### `appearance::set_look`

```rust
appearance::set_look(look: &Look) -> Result<(), String>
```

Restyles every window while the plugin runs; the user's own settings
stay as they are and come back when it stops. The last plugin to call
it wins. Fails when text would be hard to read (contrast under 3 to 1)
or a value is out of range. A font that isn't installed is skipped.

#### `appearance::clear_look`

```rust
appearance::clear_look()
```

#### `appearance::set_icons`

```rust
appearance::set_icons(icons: &[(String, String)]) -> Result<(), String>
```

Replaces icons everywhere while the plugin runs. Each is a Lucide name
such as "server" and an SVG from `assets/`, at most 64 KB, drawn in
the color of its place. At most 200; replaces the earlier list.

#### enum `appearance::Backdrop`

`Opaque`, `Transparent`, `Blurred`, `Mica`, `MicaAlt`

#### struct `appearance::UiColors`

The window's colors as 0xRRGGBB; none keeps Hexa's. Lighter and darker
shades for hovering and borders follow from these.

| Field | |
|---|---|
| `background: Option<u32>` |  |
| `text: Option<u32>` |  |
| `muted_text: Option<u32>` | Labels and hints. |
| `sidebar: Option<u32>` | The page list at the left. |
| `title_bar: Option<u32>` | The tabs at the top. |
| `surface: Option<u32>` | Fields, cards and plain buttons. |
| `menu: Option<u32>` | Menus and dropdowns. |
| `border: Option<u32>` |  |
| `accent: Option<u32>` | Main buttons, links and what is picked. |
| `accent_text: Option<u32>` | Text on the accent. |

#### struct `appearance::Look`

| Field | |
|---|---|
| `dark: Option<UiColors>` | With the dark and with the light theme; each may be left out. |
| `light: Option<UiColors>` |  |
| `font: Option<String>` | An installed font, for everything but terminals. |
| `font_size: Option<f32>` | 10 to 24 pixels. |
| `radius: Option<f32>` | How round corners are, 0 to 24 pixels. |
| `terminal_font: Option<String>` |  |
| `terminal_font_size: Option<f32>` | 9 to 28. |
| `terminal_scheme: Option<String>` | A color scheme's name, for terminals without one of their own. |

### theme

Sent as `on_theme_changed`; no permission.

```rust
use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::theme::Colors;
use hexa_plugin_sdk::ui::{Color, PanelBuilder};

struct MyPlugin;

impl Plugin for MyPlugin {
    // `Color::Accent` and the others follow the theme by themselves. This
    // is for a color you work out.
    fn on_theme_changed(colors: Colors) {
        let mark = if colors.dark { 0xffd166 } else { 0x8a5a00 };
        let _ = PanelBuilder::new("My plugin")
            .colored("Marked", Color::Rgb(mark))
            .show();
    }
}
```

#### struct `theme::Colors`

The window's colors now, as 0xRRGGBB. They follow the terminal color
scheme in front.

| Field | |
|---|---|
| `dark: bool` |  |
| `background: u32` |  |
| `foreground: u32` |  |
| `accent: u32` |  |

### decorations

Permission `decorations`: particles and sprites drawn by the host.

```rust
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
```

#### `decorations::start_particles`

```rust
decorations::start_particles(p: types::Particles)
```

#### `decorations::spawn_sprite`

```rust
decorations::spawn_sprite(s: &types::Sprite, x: f32, y: f32) -> u32
```

Returns a handle for the other calls.

#### `decorations::play`

```rust
decorations::play(sprite: u32, frames: &[u32], fps: u32)
```

Loop these frames at `fps`.

#### `decorations::move_to`

```rust
decorations::move_to(sprite: u32, x: f32, y: f32, speed: f32)
```

Walk to a point at `speed` pixels per second; the host flips the
sprite to face the way it moves.

#### `decorations::position`

```rust
decorations::position(sprite: u32) -> (f32, f32)
```

Where the sprite is now.

#### `decorations::remove`

```rust
decorations::remove(sprite: u32)
```

#### `decorations::clear`

```rust
decorations::clear()
```

Removes all of this plugin's particles and sprites.

## Sessions and terminals

### sessions

Permission `sessions` (granted by default): the open terminal sessions.

```rust
use hexa_plugin_sdk::sessions::{self, Kind, Session};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

impl Plugin for MyPlugin {
    // The tab in front changed. In init, ask sessions::active().
    fn on_session_activated(session: Option<Session>) {
        if let Some(s) = session.filter(|s| s.kind == Kind::Ssh && s.connected) {
            host::log(Level::Info, &format!("now on {}", s.label));
        }
    }

    fn on_session_open_done(_request: u32, result: Result<u64, String>) {
        if let Err(why) = result {
            host::notify(Level::Error, &why);
        }
    }
}

/// `host` is an id from `hosts::list` or a menu pick.
fn connect(host: u64) -> Result<(), String> {
    sessions::open(host).map(drop)
}
```

More: [Opening and closing sessions](behavior.md#opening-and-closing-sessions).

#### `sessions::active`

```rust
sessions::active() -> Option<Session>
```

The active window's active tab; in a split tab, the focused pane.

#### `sessions::all`

```rust
sessions::all() -> Vec<Session>
```

Every open session.

#### `sessions::open`

```rust
sessions::open(host: u64) -> Result<u32, String>
```

Permission `sessions.control`: opens a terminal on a saved host, as if
the user had picked it. Asks per host. Answered with
`on_session_open_done` and the session's id; whether it connects
comes later (`on_session_activated`, `on_session_failed`).

#### `sessions::close`

```rust
sessions::close(session: u64) -> Result<u32, String>
```

Permission `sessions.control`: closes a session. One the plugin opened
closes at once; for any other the user is asked, per host. Answered with
`on_session_close_done`.

#### enum `sessions::Kind`

`Plugin` is a terminal a plugin opened (`terminals::open`).

`Ssh`, `Telnet`, `Serial`, `Local`, `Plugin`

#### struct `sessions::Session`

| Field | |
|---|---|
| `id: u64` | Stable for as long as the session is open. |
| `kind: Kind` |  |
| `host_id: Option<i64>` | The saved host, or none for a quick connection or a local shell. |
| `label: String` |  |
| `connected: bool` |  |

### terminal

Permission `terminal.read`: what a session's terminal shows, on hosts
the user approves. SSH and Telnet sessions only.

```rust
use hexa_plugin_sdk::terminal::{self, Highlight, HighlightColor, Line, LineAnswer};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// Needs `terminal.read`: the output comes to on_terminal_output.
fn watch(session: u64) -> Result<(), String> {
    terminal::watch(session).map(drop)
}

/// Needs `terminal.write`: "\r" is Enter.
fn run_uptime(session: u64) -> Result<(), String> {
    terminal::send_input(session, "uptime\r").map(drop)
}

/// Needs `terminal.highlight`.
fn mark_errors() -> Result<(), String> {
    terminal::set_highlights(&[Highlight {
        pattern: r"(?i)\berror\b".into(),
        color: HighlightColor::Red,
        bold: true,
        underline: false,
    }])
}

/// Needs `terminal.intercept`: typed lines come to on_line_entered.
fn check_lines(session: u64) -> Result<(), String> {
    terminal::intercept(session).map(drop)
}

impl Plugin for MyPlugin {
    fn on_terminal_output(session: u64, text: String) {
        if text.contains("build finished") {
            host::notify(Level::Success, &format!("Session {session} is done."));
        }
    }

    fn on_line_entered(_id: u32, line: Line) -> LineAnswer {
        match line.input.as_deref() {
            Some("reboot") => {
                host::notify(Level::Warning, "Use the maintenance script.");
                LineAnswer::Drop
            }
            Some("ll") => LineAnswer::Replace("ls -la".into()),
            _ => LineAnswer::Send,
        }
    }
}
```

More: [Reading terminals](behavior.md#reading-terminals), [Typing into terminals](behavior.md#typing-into-terminals), [Typing the password](behavior.md#typing-the-password), [Checking typed lines](behavior.md#checking-typed-lines), [Marking text](behavior.md#marking-text).

#### `terminal::watch`

```rust
terminal::watch(session: u64) -> Result<u32, String>
```

Starts sending the session's output as `on_terminal_output`,
batched at most every 100 ms with escape sequences removed. The first
watch on a host waits for the user's approval; the answer arrives as
`on_watch_done`. Works on every kind of session; a local shell or
serial port has no saved host, so each session asks. Fails right away
when the session doesn't exist.

#### `terminal::unwatch`

```rust
terminal::unwatch(session: u64)
```

Stops the events for that session.

#### `terminal::send_password`

```rust
terminal::send_password(session: u64) -> Result<u32, String>
```

Permission `terminal.password`: asks Hexa to type the password of the
session's login, then Enter, if the line under the cursor is a
password prompt. The plugin never sees the password. The answer
arrives as `on_password_sent`.

#### `terminal::send_input`

```rust
terminal::send_input(session: u64, text: &str) -> Result<u32, String>
```

Permission `terminal.write`: types `text` into the session as if the
user had (add "\r" for Enter), at most 64 KB. The first input on a
host waits for the user's approval; the answer arrives as
`on_input_sent`. Works on every kind of session; a local shell or
serial port asks per session. Fails right away when the session
doesn't exist.

#### `terminal::set_highlights`

```rust
terminal::set_highlights(rules: &[Highlight]) -> Result<(), String>
```

Permission `terminal.highlight`: marks matching text in every
terminal. Hexa does the matching and the plugin sees none of the text.
Replaces the plugin's earlier list (at most 32; empty removes it).

#### `terminal::intercept`

```rust
terminal::intercept(session: u64) -> Result<u32, String>
```

Permission `terminal.intercept`: lines typed or pasted into the
session wait for the plugin before Enter is sent. The first call on a
host waits for the user's approval; the answer arrives as
`on_intercept_done`. Then `on_line_changed` follows the line and
`on_line_entered` asks about it. A plugin that doesn't answer
within 250 ms lets the line through, so this helps the user but is no
security barrier. Full-screen programs are left alone.

#### `terminal::stop_intercept`

```rust
terminal::stop_intercept(session: u64)
```

#### `terminal::answer_line`

```rust
terminal::answer_line(id: u32, answer: &LineAnswer) -> Result<(), String>
```

Answers `on_line_entered`. If several plugins intercept, one
`Drop` wins, then the first `Replace`.

#### `terminal::suggest`

```rust
terminal::suggest(session: u64, text: Option<&str>) -> Result<(), String>
```

Shows `text` dimmed after the cursor of an intercepted session, as a
completion the user takes with Right or End. It goes away at the next
key; none removes it. One line of at most 1000 characters.

#### enum `terminal::HighlightColor`

Colors from the terminal's own scheme, so marked text stays readable.

`Red`, `Yellow`, `Green`, `Blue`, `Magenta`, `Cyan`

#### struct `terminal::Highlight`

| Field | |
|---|---|
| `pattern: String` | A regular expression matched within one line, at most 200 characters. |
| `color: HighlightColor` |  |
| `bold: bool` |  |
| `underline: bool` |  |

#### struct `terminal::Line`

The line a session's cursor is on, as the screen shows it. What a
program doesn't show, such as a password being typed, isn't here.

| Field | |
|---|---|
| `session: u64` |  |
| `text: String` | The whole line, prompt included, wrapped rows joined. |
| `input: Option<String>` | The part after what was there when the user began to type; none when that can't be told, such as after the screen was cleared. |

#### enum `terminal::LineAnswer`

What happens to a line the user entered.

| Case | |
|---|---|
| `Send` | Enter goes through. |
| `Replace(String)` | The typed line is cleared and this is entered in its place: one line without control characters. The clearing keys work in shells with the usual line editing. |
| `Drop` | Enter isn't sent. The line stays, for the user to change. |
| `Hold` | The plugin needs longer, such as for `ui::confirm`: the terminal waits up to 2 minutes for another answer, then drops the line. Ctrl+C ends the wait. |

### terminals

Permission `terminals`: terminal tabs of the plugin's own, such as a
shell in a container. Hexa draws them like any other, with the plugin's
name.

```rust
use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::programs::Command;
use hexa_plugin_sdk::terminals::{self, Source};

struct MyPlugin;

/// A program on this PC. Needs `programs` too, with "docker" in the list.
fn container_shell(name: &str) -> Result<(), String> {
    let command = Command {
        program: "docker".into(),
        args: vec!["exec".into(), "-it".into(), name.into(), "sh".into()],
        cwd: None,
        env: Vec::new(),
    };
    terminals::open(name, &Source::Program(command)).map(drop)
}

/// A command on a server. Needs `remote.exec` too.
fn top_on(session: u64) -> Result<(), String> {
    terminals::open("top", &Source::Remote((session, "top".into()))).map(drop)
}

/// The plugin itself is the other end.
fn own() -> Result<(), String> {
    terminals::open("Echo", &Source::Plugin).map(drop)
}

impl Plugin for MyPlugin {
    fn on_terminal_input(session: u64, keys: Vec<u8>) {
        // Nothing shows until the plugin writes it.
        let _ = terminals::write(session, &keys);
    }
}
```

More: [Terminals](behavior.md#terminals).

#### `terminals::open`

```rust
terminals::open(title: &str, source: &Source) -> Result<u32, String>
```

Opens a tab in front. `title` is one line of at most 80 characters.
Answered with `on_terminal_opened` and the session's id, which the
`sessions` and `Terminal` calls take too. At most 8 at a time.

#### `terminals::write`

```rust
terminals::write(session: u64, data: &[u8]) -> Result<(), String>
```

Shows output in a terminal with the source `Plugin`, at most 1 MB.

#### `terminals::finish`

```rust
terminals::finish(session: u64, message: Option<&str>) -> Result<(), String>
```

Ends a terminal with the source `Plugin`. The tab stays and shows the
message; `sessions::close` closes it.

#### enum `terminals::Source`

| Case | |
|---|---|
| `Plugin` | The plugin is the other end: `on_terminal_input` brings what the user types and `write` shows output, escape sequences included. |
| `Program(programs::Command)` | Permission `programs`: a program on this PC, approved like any other, such as `docker exec -it web sh` or `mosh`. |
| `Remote((u64, String))` | Permission `remote.exec`: a command with a terminal on an SSH session's server, on a host the user approves, over the session's connection. The session's id and the command. |

## Servers

### remote

Permission `remote.exec`: run commands on servers the user approves.

```rust
use hexa_plugin_sdk::remote::{self, Output};
use hexa_plugin_sdk::{Level, Plugin, host, sessions};

struct MyPlugin;

/// Hexa asks the user the first time on each server.
fn ask_disk() -> Result<(), String> {
    let session = sessions::active().ok_or("Open a server first.")?;
    remote::exec(session.id, "df -h /", 5_000).map(drop)
}

impl Plugin for MyPlugin {
    fn on_exec_done(_request: u32, result: Result<Output, String>) {
        match result {
            Ok(out) if out.exit_code == Some(0) => {
                host::log(Level::Info, &String::from_utf8_lossy(&out.stdout));
            }
            Ok(out) => host::log(Level::Error, &String::from_utf8_lossy(&out.stderr)),
            // Such as "denied by the user" or a closed session.
            Err(why) => host::log(Level::Error, &why),
        }
    }
}
```

More: [Commands on servers](behavior.md#commands-on-servers).

#### `remote::exec`

```rust
remote::exec(session: u64, command: &str, timeout_ms: u32) -> Result<u32, String>
```

Starts `command` on the session's server and returns a request id; the
result arrives as `on_exec_done`. The first command on a host waits
for the user's approval. Fails right away only when the session
doesn't exist or isn't SSH.

#### struct `remote::Output`

| Field | |
|---|---|
| `exit_code: Option<u32>` |  |
| `stdout: Vec<u8>` | Each stream is cut at 1 MB. |
| `stderr: Vec<u8>` |  |

### sftp

Files on the session's server over SFTP, on hosts the user approves.
Permission `sftp.read` for `list`, `stat` and `read`; `sftp.write` for
the rest, asked separately. SSH sessions only. Each call returns a
request id and its answer arrives as an event; the first call on a host
waits for the user's approval. At most 32 requests at a time. Paths use
"/"; one that doesn't start with it is relative to the login folder.

```rust
use hexa_plugin_sdk::{Level, Plugin, host, sftp};

struct MyPlugin;

fn read_config(session: u64) -> Result<(), String> {
    sftp::read(session, ".ssh/config").map(drop)
}

fn write_note(session: u64) -> Result<(), String> {
    sftp::write(session, "note.txt", b"hello\n").map(drop)
}

impl Plugin for MyPlugin {
    fn on_sftp_read(_request: u32, result: Result<Vec<u8>, String>) {
        match result {
            Ok(data) => host::log(Level::Info, &format!("{} bytes", data.len())),
            Err(why) => host::notify(Level::Error, &why),
        }
    }

    // The answer to every call that changes something.
    fn on_sftp_done(_request: u32, result: Result<(), String>) {
        if let Err(why) = result {
            host::notify(Level::Error, &why);
        }
    }
}
```

More: [Files on servers](behavior.md#files-on-servers).

#### `sftp::list`

```rust
sftp::list(session: u64, path: &str) -> Result<u32, String>
```

What a folder holds ("" for the login folder), folders first; fails
over 5000 entries. Answered with `on_sftp_listed`.

#### `sftp::stat`

```rust
sftp::stat(session: u64, path: &str) -> Result<u32, String>
```

Answered with `on_sftp_stat`.

#### `sftp::read`

```rust
sftp::read(session: u64, path: &str) -> Result<u32, String>
```

A file of at most 8 MB. Answered with `on_sftp_read`.

#### `sftp::write`

```rust
sftp::write(session: u64, path: &str, data: &[u8]) -> Result<u32, String>
```

Creates or replaces a file with `data`, at most 8 MB. This and every
call below is answered with `on_sftp_done`.

#### `sftp::create_folder`

```rust
sftp::create_folder(session: u64, path: &str) -> Result<u32, String>
```

#### `sftp::rename`

```rust
sftp::rename(session: u64, old_path: &str, new_path: &str) -> Result<u32, String>
```

#### `sftp::remove`

```rust
sftp::remove(session: u64, path: &str) -> Result<u32, String>
```

Removes a file, a link, or an empty folder.

#### `sftp::set_permissions`

```rust
sftp::set_permissions(session: u64, path: &str, mode: u32) -> Result<u32, String>
```

`mode` is Unix mode bits, 0 to 0o7777.

#### struct `sftp::Entry`

| Field | |
|---|---|
| `name: String` | Without its folder. |
| `is_folder: bool` | For a link, whether it points at a folder. |
| `is_link: bool` |  |
| `size: u64` | 0 for a folder. |
| `modified: Option<i64>` | Seconds since 1970. |
| `permissions: Option<u32>` | Unix mode bits, such as 0o644. |

### forwards

Permission `forwards`: the saved port forwarding rules.

```rust
use hexa_plugin_sdk::forwards::{self, Kind, NewRule, Rule, State};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// The user confirms the rule before it is saved.
fn forward_database(host: u64) -> Result<(), String> {
    forwards::create(&NewRule {
        host_id: host,
        label: "Database".into(),
        kind: Kind::Local,
        bind_address: "127.0.0.1".into(),
        bind_port: 5432,
        target_host: "localhost".into(),
        target_port: 5432,
    })
    .map(drop)
}

impl Plugin for MyPlugin {
    fn on_forward_created(_request: u32, result: Result<u64, String>) {
        if let Ok(rule) = result {
            // Needs an open session to that host.
            let _ = forwards::start(rule);
        }
    }

    fn on_forwards_listed(_request: u32, result: Result<Vec<Rule>, String>) {
        let rules = result.unwrap_or_default();
        let on = rules
            .iter()
            .filter(|r| matches!(r.state, State::Listening(_)));
        host::log(Level::Info, &format!("{} rules are on", on.count()));
    }
}
```

More: [Port forwarding](behavior.md#port-forwarding).

#### `forwards::list`

```rust
forwards::list() -> Result<u32, String>
```

Every rule and how it is doing. Answered with `on_forwards_listed`;
fails while the vault is locked.

#### `forwards::start`

```rust
forwards::start(rule: u64) -> Result<u32, String>
```

Starts a rule over an open SSH session to its host. Answered with
`on_forward_done` once it listens or failed. The user is asked
first unless they always allow the plugin on that host.

#### `forwards::stop`

```rust
forwards::stop(rule: u64) -> Result<u32, String>
```

Stops a running rule; asks like `start`.

#### `forwards::create`

```rust
forwards::create(rule: &NewRule) -> Result<u32, String>
```

Saves a new rule, not started, after the user confirms it. Every rule
asks. Answered with `on_forward_created` and the rule's id.

#### enum `forwards::Kind`

Local listens on this PC, remote on the server, dynamic is a SOCKS5
proxy on this PC.

`Local`, `Remote`, `Dynamic`

#### enum `forwards::State`

| Case | |
|---|---|
| `Stopped` |  |
| `Starting` |  |
| `Listening(String)` | The address it listens on. |
| `Failed(String)` |  |

#### struct `forwards::Rule`

| Field | |
|---|---|
| `id: u64` |  |
| `host_id: u64` | The saved host it goes through, as in `hosts::SavedHost`. |
| `label: String` |  |
| `kind: Kind` |  |
| `bind_address: String` |  |
| `bind_port: u16` |  |
| `target_host: String` | Empty and 0 for dynamic. |
| `target_port: u16` |  |
| `autostart: bool` | Starts when a session to the host connects. |
| `state: State` |  |
| `bytes_in: u64` | Bytes since it started. |
| `bytes_out: u64` |  |

#### struct `forwards::NewRule`

| Field | |
|---|---|
| `host_id: u64` |  |
| `label: String` |  |
| `kind: Kind` |  |
| `bind_address: String` |  |
| `bind_port: u16` |  |
| `target_host: String` |  |
| `target_port: u16` |  |

### hosts

Permission `hosts.write`: groups of hosts the plugin keeps up to date.

```rust
use hexa_plugin_sdk::hosts::{self, Entry, HostChange, SavedHost};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// Needs `hosts.write`: the group "My cloud" holds exactly these after it.
fn sync() -> Result<(), String> {
    let web = Entry {
        key: "vm-1".into(),
        label: "web-1".into(),
        address: "10.0.0.5".into(),
        port: 22,
        username: Some("deploy".into()),
        tags: vec!["cloud".into()],
    };
    hosts::sync("My cloud", None, &[web]).map(drop)
}

/// Needs `hosts.edit`: the user sees the change and says yes or no.
fn move_to_group(id: u64, group: &str) -> Result<(), String> {
    let change = HostChange {
        group: Some(group.into()),
        label: None,
        address: None,
        port: None,
        username: None,
        tags: None,
    };
    hosts::update(id, &change).map(drop)
}

impl Plugin for MyPlugin {
    fn init() -> Result<(), String> {
        // Needs `hosts.read`.
        hosts::list().map(drop)
    }

    fn on_hosts_listed(_request: u32, result: Result<Vec<SavedHost>, String>) {
        match result {
            Ok(list) => host::log(Level::Info, &format!("{} hosts", list.len())),
            Err(why) => host::log(Level::Warning, &why),
        }
    }
}
```

More: [Saved hosts](behavior.md#saved-hosts), [Host groups](behavior.md#host-groups), [Changing saved hosts](behavior.md#changing-saved-hosts).

#### `hosts::sync`

```rust
hosts::sync(group: &str, via: Option<u64>, entries: &[Entry]) -> Result<u32, String>
```

Makes the plugin's group `group` hold exactly `entries`: hosts it made
before and no longer lists are removed, and hosts the user made are
never touched. With `via`, new hosts use that session's saved host as
their jump host. The answer arrives as `on_synced`. Fails right away
for an entry without a key, or over 2000 entries; fields longer than
the host form allows are cut.

#### `hosts::list`

```rust
hosts::list() -> Result<u32, String>
```

Permission `hosts.read`: every saved host. The answer arrives as
`on_hosts_listed`; it fails while the vault is locked.

#### `hosts::create`

```rust
hosts::create(host: &HostChange) -> Result<u32, String>
```

Permission `hosts.edit`: adds, changes or deletes any saved host. Each
call shows the user exactly what would change and waits for a yes.
Passwords, keys and jump hosts can't be seen or set. Answered with
`on_host_edited` and the host's id.

#### `hosts::update`

```rust
hosts::update(id: u64, change: &HostChange) -> Result<u32, String>
```

#### `hosts::remove`

```rust
hosts::remove(id: u64) -> Result<u32, String>
```

#### struct `hosts::Entry`

| Field | |
|---|---|
| `key: String` | Stable within the group, such as "pve1/qemu/101"; matches entries between syncs. |
| `label: String` |  |
| `address: String` |  |
| `port: u16` |  |
| `username: Option<String>` |  |
| `tags: Vec<String>` |  |

#### struct `hosts::Summary`

| Field | |
|---|---|
| `added: u32` |  |
| `updated: u32` |  |
| `removed: u32` |  |

#### struct `hosts::SavedHost`

A saved host as `list` gives it: never its identity, password, key,
jump host or environment.

| Field | |
|---|---|
| `id: u64` |  |
| `label: String` |  |
| `address: String` |  |
| `port: u16` |  |
| `username: Option<String>` |  |
| `group: Option<String>` |  |
| `tags: Vec<String>` |  |

#### struct `hosts::HostChange`

What `create` and `update` set. In `update`, none keeps what is there;
`create` needs an address. An empty username or group clears it.

| Field | |
|---|---|
| `label: Option<String>` |  |
| `address: Option<String>` |  |
| `port: Option<u16>` |  |
| `username: Option<String>` |  |
| `group: Option<String>` | By name; made if there is no such group. |
| `tags: Option<Vec<String>>` |  |

### secrets

Permission `secrets.request`: one saved password, each time the user
allows it in a dialog that names the plugin, the host and the reason.

```rust
use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::secrets::{self, Credential};

struct MyPlugin;

fn log_in(host: u64) -> Result<(), String> {
    // The user reads the reason in the dialog.
    secrets::request_password(host, "To sign in to the web console").map(drop)
}

impl Plugin for MyPlugin {
    fn on_credential(_request: u32, result: Result<Credential, String>) {
        if let Ok(login) = result {
            // Use it here. Don't store or log it.
            sign_in(&login.username, &login.password);
        }
    }
}

fn sign_in(_username: &str, _password: &str) {}
```

More: [Saved passwords](behavior.md#saved-passwords).

#### `secrets::request_password`

```rust
secrets::request_password(host: u64, reason: &str) -> Result<u32, String>
```

Asks for the password of saved host `host`; the answer arrives as
`on_credential`. Hosts that log in with a key give an error.

#### struct `secrets::Credential`

| Field | |
|---|---|
| `username: String` |  |
| `password: String` |  |

### snippets

Saved snippets: permission `snippets.read` for `list`, `snippets.write`
for the rest.

```rust
use hexa_plugin_sdk::snippets::{self, Snippet};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// Hexa asks for `{{service}}` when the user runs it.
fn add() -> Result<(), String> {
    let body = "sudo systemctl restart {{service}}";
    snippets::save(None, "Restart a service", body, &["systemd".into()]).map(drop)
}

impl Plugin for MyPlugin {
    fn on_snippets_listed(_request: u32, result: Result<Vec<Snippet>, String>) {
        for snippet in result.unwrap_or_default().iter().filter(|s| s.mine) {
            host::log(Level::Info, &snippet.name);
        }
    }
}
```

More: [Snippets](behavior.md#snippets).

#### `snippets::list`

```rust
snippets::list() -> Result<u32, String>
```

Answered with `on_snippets_listed`.

#### `snippets::save`

```rust
snippets::save(id: Option<u64>, name: &str, body: &str, tags: &[String]) -> Result<u32, String>
```

Adds a snippet to the plugin's own folder, or with `id` changes one it
made. At most 200 per plugin and 64 KB each. Answered with
`on_snippet_saved` and the snippet's id.

#### `snippets::remove`

```rust
snippets::remove(id: u64) -> Result<u32, String>
```

Removes a snippet the plugin made. Answered with
`on_snippet_removed`.

#### struct `snippets::Snippet`

| Field | |
|---|---|
| `id: u64` |  |
| `name: String` |  |
| `body: String` | May hold `{{name}}` placeholders. |
| `tags: Vec<String>` |  |
| `folder: Option<String>` | The package (folder) it is in. |
| `mine: bool` | This plugin made it, so it may change and remove it. |

## This PC

### local

Permission `local.stats`: this PC's system use.

```rust
use hexa_plugin_sdk::{local, ui};

fn show_cpu() -> Result<(), String> {
    let pc = local::stats()?;
    let memory = pc.mem_used * 100 / pc.mem_total.max(1);
    let text = format!("CPU {:.0}% · RAM {memory}%", pc.cpu_percent);
    ui::status(0, &text, None)
}
```

#### `local::stats`

```rust
local::stats() -> Result<Usage, String>
```

#### struct `local::Disk`

| Field | |
|---|---|
| `mount: String` |  |
| `used: u64` |  |
| `total: u64` |  |

#### struct `local::Usage`

| Field | |
|---|---|
| `cpu_percent: f32` | Over the last second. |
| `cores: u32` |  |
| `mem_used: u64` |  |
| `mem_total: u64` |  |
| `swap_used: u64` |  |
| `swap_total: u64` |  |
| `net_rx_total: u64` | Bytes since boot over every interface but loopback; rates are the plugin's to work out. |
| `net_tx_total: u64` |  |
| `disks: Vec<Disk>` |  |
| `uptime_secs: u64` |  |

### programs

Permission `programs`: programs on this PC, from the `programs` list in
`plugin.toml`. The user approves each one the first time it runs, for
the file it was found at.

```rust
use hexa_plugin_sdk::programs::{self, Command};
use hexa_plugin_sdk::remote::Output;
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// "git" is in `programs` in plugin.toml. There is no shell in between, so
/// arguments need no quoting.
fn git_status(folder: &str) -> Result<(), String> {
    let command = Command {
        program: "git".into(),
        args: vec!["status".into(), "--short".into()],
        cwd: Some(folder.into()),
        env: Vec::new(),
    };
    programs::run(&command, b"", 10_000).map(drop)
}

impl Plugin for MyPlugin {
    fn on_program_done(_id: u32, result: Result<Output, String>) {
        match result {
            Ok(out) => host::log(Level::Info, &String::from_utf8_lossy(&out.stdout)),
            Err(why) => host::notify(Level::Error, &why),
        }
    }
}
```

More: [Programs on this PC](behavior.md#programs-on-this-pc).

#### `programs::run`

```rust
programs::run(command: &Command, input: &[u8], timeout_ms: u32) -> Result<u32, String>
```

Runs a program to its end with `input` as its standard input. At most
10 minutes; each stream is cut at 1 MB. Answered with
`on_program_done`.

#### `programs::start`

```rust
programs::start(command: &Command) -> Result<u32, String>
```

Starts a program that keeps running and returns its id. What it writes
arrives as `on_program_output`; `on_program_exited` says it
ended or couldn't start. It stops with the plugin. At most 8 programs
at a time, `run` included.

#### `programs::write`

```rust
programs::write(id: u32, data: &[u8]) -> Result<(), String>
```

To a started program's standard input, at most 1 MB.

#### `programs::close_input`

```rust
programs::close_input(id: u32)
```

Closes its standard input, which ends many programs.

#### `programs::stop`

```rust
programs::stop(id: u32)
```

Ends it at once.

#### struct `programs::Command`

| Field | |
|---|---|
| `program: String` | A name from the manifest's list, such as "git"; found on PATH. |
| `args: Vec<String>` | Passed as they are, without a shell. |
| `cwd: Option<String>` | An existing folder, as a full path; none for the user's home folder. |
| `env: Vec<(String, String)>` | Set on top of the user's environment. |

#### enum `programs::OutputStream`

`Stdout`, `Stderr`

### clipboard

The system clipboard, text only.

```rust
use hexa_plugin_sdk::{Level, Plugin, clipboard, host};

struct MyPlugin;

/// Needs `clipboard.write`.
fn copy_address(address: &str) -> Result<(), String> {
    clipboard::write(address)
}

/// Needs `clipboard.read`.
fn look() -> Result<(), String> {
    clipboard::read().map(drop)
}

impl Plugin for MyPlugin {
    fn on_clipboard_read(_request: u32, result: Result<String, String>) {
        if let Ok(text) = result {
            host::log(Level::Info, &format!("{} characters", text.chars().count()));
        }
    }
}
```

More: [Clipboard](behavior.md#clipboard).

#### `clipboard::write`

```rust
clipboard::write(text: &str) -> Result<(), String>
```

Permission `clipboard.write`: replaces what is on it, at most 1 MB.

#### `clipboard::read`

```rust
clipboard::read() -> Result<u32, String>
```

Permission `clipboard.read`: what is on it now, wherever it was
copied, only while a Hexa window is in front. Answered with
`on_clipboard_read`. With this permission the plugin also gets
`on_copied` for text copied from a terminal.

### files

Permission `files`: a private folder, and files the user picks.

```rust
use hexa_plugin_sdk::files::{self, Picked};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// In the plugin's own folder.
fn remember(report: &str) -> Result<(), String> {
    files::write("reports/last.txt", report.as_bytes())
}

/// Anywhere else, the user picks the file.
fn export(report: &str) -> Result<(), String> {
    files::pick_save("report.txt", report.as_bytes()).map(drop)
}

fn import() -> Result<(), String> {
    files::pick_open("Pick a report").map(drop)
}

impl Plugin for MyPlugin {
    fn on_file_picked(_request: u32, result: Result<Picked, String>) {
        // An error means the user cancelled.
        if let Ok(file) = result {
            host::log(Level::Info, &format!("read {}", file.name));
        }
    }
}
```

More: [Files](behavior.md#files), [Files in the SFTP tab](behavior.md#files-in-the-sftp-tab).

#### `files::read`

```rust
files::read(path: &str) -> Result<Vec<u8>, String>
```

Paths are relative to the plugin's folder, separated by "/", without
"..". At most 8 MB a file and 64 MB in all.

#### `files::write`

```rust
files::write(path: &str, data: &[u8]) -> Result<(), String>
```

#### `files::remove`

```rust
files::remove(path: &str) -> Result<(), String>
```

#### `files::list`

```rust
files::list(dir: &str) -> Result<Vec<String>, String>
```

The names in a folder ("" for the top); folders end in "/".

#### `files::pick_open`

```rust
files::pick_open(title: &str) -> Result<u32, String>
```

Shows the system's open dialog; the file (8 MB at most) arrives as
`on_file_picked`, or an error when the user cancels.

#### `files::pick_save`

```rust
files::pick_save(name: &str, data: &[u8]) -> Result<u32, String>
```

Shows the save dialog for `data`, suggesting `name`; the chosen file
name arrives as `on_file_saved`.

#### `files::folder`

```rust
files::folder() -> Result<String, String>
```

The private folder's full path, for handing its files to a program
(see `programs`).

#### struct `files::Picked`

| Field | |
|---|---|
| `name: String` | The file's name, without its folder. |
| `data: Vec<u8>` |  |

## The network and other plugins

### http

Permission `network`: HTTPS requests to the hosts listed under
`network` in `plugin.toml`.

```rust
use hexa_plugin_sdk::http::{self, Request, Response};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

/// "api.github.com" is in `network` in plugin.toml.
fn latest_release() -> Result<(), String> {
    http::fetch(&Request {
        method: "GET".into(),
        url: "https://api.github.com/repos/0xtbug/Hexa/releases/latest".into(),
        headers: vec![("user-agent".into(), "my-hexa-plugin".into())],
        body: Vec::new(),
    })
    .map(drop)
}

impl Plugin for MyPlugin {
    fn on_http_done(_request: u32, result: Result<Response, String>) {
        match result {
            Ok(r) if r.status == 200 => host::log(Level::Info, "got it"),
            Ok(r) => host::log(Level::Warning, &format!("status {}", r.status)),
            Err(why) => host::log(Level::Error, &why),
        }
    }
}
```

More: [HTTP](behavior.md#http), [Servers the user approves](behavior.md#servers-the-user-approves).

#### `http::fetch`

```rust
http::fetch(request: &Request) -> Result<u32, String>
```

Sends the request; the answer arrives as `on_http_done`. Redirects
are not followed. Times out after 30 s; at most 4 at a time. Fails
right away for a URL that isn't https or whose host isn't listed.

#### struct `http::Request`

| Field | |
|---|---|
| `method: String` | GET, POST, PUT, PATCH, DELETE or HEAD. |
| `url: String` | `https://` only; the host must be on the manifest's list, or (with `network-ask`) a server the user approves. |
| `headers: Vec<(String, String)>` |  |
| `body: Vec<u8>` | At most 1 MB. |

#### struct `http::Response`

| Field | |
|---|---|
| `status: u16` |  |
| `headers: Vec<(String, String)>` |  |
| `body: Vec<u8>` | Cut at 1 MB. |

### sockets

Permission `network`: long-lived connections to the plugin's servers.

```rust
use hexa_plugin_sdk::sockets::{self, Data};
use hexa_plugin_sdk::{Level, Plugin, host};

struct MyPlugin;

fn connect() -> Result<u32, String> {
    // Keep the id: it names the socket in every call and event.
    sockets::connect("wss://events.example.com/feed")
}

impl Plugin for MyPlugin {
    fn on_socket_opened(socket: u32, result: Result<(), String>) {
        match result {
            Ok(()) => drop(sockets::send(socket, &Data::Text("subscribe".into()))),
            Err(why) => host::log(Level::Error, &why),
        }
    }

    fn on_socket_data(_socket: u32, data: Data) {
        if let Data::Text(text) = data {
            host::log(Level::Info, &text);
        }
    }

    fn on_socket_closed(_socket: u32, _reason: Option<String>) {
        // To connect again, wait a while first: timers::set_timeout.
    }
}
```

More: [Sockets](behavior.md#sockets).

#### `sockets::connect`

```rust
sockets::connect(url: &str) -> Result<u32, String>
```

Connects to `wss://host/path`, `ws://host/path`, `tls://host:port` or
`tcp://host:port`. `wss` and `tls` follow the rules of `http::fetch`:
the host is on the manifest's list, or with `network-ask` the user
approves its certificate. `ws` and `tcp` aren't encrypted, so they
need `network-ask` and the user approves every such server. Returns
the socket's id; `on_socket_opened` says how it went. At most 4 at
a time.

#### `sockets::send`

```rust
sockets::send(socket: u32, data: &Data) -> Result<(), String>
```

At most 1 MB. Fails for a socket that isn't open.

#### `sockets::close`

```rust
sockets::close(socket: u32)
```

#### enum `sockets::Data`

| Case | |
|---|---|
| `Text(String)` | A WebSocket text message. |
| `Binary(Vec<u8>)` | A WebSocket binary message, or bytes of a TCP or TLS stream. |

### messages

Permission `messages`: talking to other plugins. Hexa fills in the
sender, and only plugins that have this permission receive any.

```rust
use hexa_plugin_sdk::Plugin;
use hexa_plugin_sdk::messages::{self, Message};

struct MyPlugin;

fn tell_everyone() -> Result<(), String> {
    messages::publish("deploy.done", b"web-1")
}

impl Plugin for MyPlugin {
    fn on_message(message: Message) {
        // Hexa fills in the sender, so it can be trusted.
        if message.sender == "com.example.deploy" && message.topic == "ping" {
            let _ = messages::send(&message.sender, "pong", b"");
        }
    }
}
```

More: [Messages](behavior.md#messages).

#### `messages::send`

```rust
messages::send(plugin: &str, topic: &str, data: &[u8]) -> Result<(), String>
```

To the plugin with this id, if it is running. At most 64 KB.

#### `messages::publish`

```rust
messages::publish(topic: &str, data: &[u8]) -> Result<(), String>
```

To every other running plugin with the permission.

#### struct `messages::Message`

| Field | |
|---|---|
| `sender: String` | The id of the plugin that sent it. |
| `topic: String` |  |
| `data: Vec<u8>` |  |

## types

Shapes shared by the host and plugins.

#### struct `types::WorldState`

What a plugin sees of the window on each tick.

| Field | |
|---|---|
| `width: f32` |  |
| `height: f32` |  |
| `mouse: Option<(f32, f32)>` | Mouse position in the window, or none when it is outside. |
| `idle_ms: u32` | Milliseconds since the mouse last moved or a key was pressed. |

#### enum `types::Level`

How a notification or log line is shown.

`Info`, `Success`, `Warning`, `Error`

#### struct `types::Particles`

Host-simulated particles, such as snow. No plugin call per frame.

| Field | |
|---|---|
| `count: u32` |  |
| `min_speed: f32` | Fall speed range in pixels per second. |
| `max_speed: f32` |  |
| `drift: f32` | Sideways sway in pixels. |
| `min_size: f32` | Square size range in pixels. |
| `max_size: f32` |  |
| `color: u32` | 0xRRGGBBAA. |

#### struct `types::Sprite`

Pixel art: frames of palette indices, row by row. Index 0 is clear.

| Field | |
|---|---|
| `width: u32` |  |
| `height: u32` |  |
| `palette: Vec<u32>` | 0xRRGGBBAA for indices 1.. (index 0 is transparent). |
| `frames: Vec<Vec<u8>>` |  |
| `scale: u32` | Integer scale keeps the pixels sharp. |

## Events

Methods of the `Plugin` trait. Each has an empty default, so write only the
ones you use. A type without a path is the one of the same name above.

| Method | When |
|---|---|
| `on_timer(id: u32)` | A timer from `timers` fired. |
| `on_session_activated(session: Option<sessions::Session>)` | The session in front changed; `None` when no session is. |
| `on_session_opened(session: sessions::Session)` | A session was opened, connected or not yet. |
| `on_session_closed(id: u64)` | A session was closed; its id is never used again. |
| `on_exec_done(request: u32, result: Result<remote::Output, String>)` | A `remote::exec` request ended. Match `request` to what you asked with `requests::Pending`. |
| `on_click(id: String)` | A button, or a row of a list or table, was clicked. |
| `on_input(id: String, value: String)` | A field's text changed, or a dropdown's choice was picked. |
| `on_toggle(id: String, on: bool)` | A toggle was switched. |
| `on_status_clicked(slot: u8)` | A status item was clicked. The panel it names opens by itself. |
| `on_confirmed(id: u32, yes: bool)` | The answer to `ui::confirm`. |
| `on_prompted(id: u32, value: Option<String>)` | The answer to `ui::prompt`; `None` when it was cancelled. |
| `on_watch_done(request: u32, result: Result<(), String>)` | The answer to `terminal::watch`: an error when the user said no. |
| `on_terminal_output(session: u64, text: String)` | Text a watched terminal showed, at most every 100 ms, without escape sequences. |
| `on_password_sent(request: u32, result: Result<(), String>)` | The answer to `terminal::send_password`. |
| `on_synced(request: u32, result: Result<hosts::Summary, String>)` | The answer to `hosts::sync`. |
| `on_input_sent(request: u32, result: Result<(), String>)` | The answer to `terminal::send_input`: an error when the user said no or the session closed. |
| `on_hosts_listed(request: u32, result: Result<Vec<hosts::SavedHost>, String>)` | The answer to `hosts::list`. |
| `on_http_done(request: u32, result: Result<http::Response, String>)` | The answer to `http::fetch`. |
| `on_file_picked(request: u32, result: Result<files::Picked, String>)` | The answer to `files::pick_open`: an error when the user cancelled. |
| `on_file_saved(request: u32, result: Result<String, String>)` | The answer to `files::pick_save`: the file's name. |
| `on_credential(request: u32, result: Result<secrets::Credential, String>)` | The answer to `secrets::request_password`. Keep the password only as long as you need it. |
| `on_session_failed(id: u64, reason: String)` | A session couldn't connect or lost its connection. |
| `on_host_selected(host: Option<u64>)` | The saved host picked on the Hosts page (`hosts.read`). |
| `on_theme_changed(colors: theme::Colors)` | The window's colors: once after the plugin starts, then on every change. |
| `on_sftp_listed(request: u32, result: Result<Vec<sftp::Entry>, String>)` | The answer to `sftp::list`. |
| `on_sftp_stat(request: u32, result: Result<sftp::Entry, String>)` | The answer to `sftp::stat`. |
| `on_sftp_read(request: u32, result: Result<Vec<u8>, String>)` | The answer to `sftp::read`. |
| `on_sftp_done(request: u32, result: Result<(), String>)` | The answer to the `sftp` calls that change something. |
| `on_forwards_listed(request: u32, result: Result<Vec<forwards::Rule>, String>)` | The answer to `forwards::list`. |
| `on_forward_done(request: u32, result: Result<(), String>)` | The answer to `forwards::start` and `forwards::stop`. |
| `on_forward_created(request: u32, result: Result<u64, String>)` | The answer to `forwards::create`: the new rule's id. |
| `on_snippets_listed(request: u32, result: Result<Vec<snippets::Snippet>, String>)` | The answer to `snippets::list`. |
| `on_snippet_saved(request: u32, result: Result<u64, String>)` | The answer to `snippets::save`: the snippet's id. |
| `on_snippet_removed(request: u32, result: Result<(), String>)` | The answer to `snippets::remove`. |
| `on_menu_picked(pick: ui::MenuPick)` | An item from `ui::set_menu` was picked. |
| `on_tab_closed(id: String)` | The user closed the plugin's tab with this id. `ui::open_tab` shows it again. |
| `on_session_open_done(request: u32, result: Result<u64, String>)` | The answer to `sessions::open`: the new session's id. |
| `on_session_close_done(request: u32, result: Result<(), String>)` | The answer to `sessions::close`. |
| `on_host_edited(request: u32, result: Result<u64, String>)` | The answer to `hosts::create`, `hosts::update` and `hosts::remove`: the host's id, or an error when the user said no. |
| `on_socket_opened(socket: u32, result: Result<(), String>)` | The answer to `sockets::connect`. |
| `on_socket_data(socket: u32, data: sockets::Data)` | Something arrived on an open socket. |
| `on_socket_closed(socket: u32, reason: Option<String>)` | The socket closed; `reason` when it wasn't a normal close. |
| `on_message(message: messages::Message)` | Another plugin sent a message. |
| `on_intercept_done(request: u32, result: Result<(), String>)` | The answer to `terminal::intercept`: an error when the user said no. |
| `on_line_changed(line: terminal::Line)` | The line in an intercepted session changed as the user typed. |
| `on_line_entered(id: u32, line: terminal::Line) -> terminal::LineAnswer` | The user pressed Enter in an intercepted session. The answer is sent at once; return `terminal::LineAnswer::Hold` to answer later with `terminal::answer_line` and `id`. |
| `on_program_done(id: u32, result: Result<remote::Output, String>)` | The answer to `programs::run`. |
| `on_program_output(id: u32, stream: programs::OutputStream, data: Vec<u8>)` | A program from `programs::start` wrote something. |
| `on_program_exited(id: u32, result: Result<Option<i32>, String>)` | A program from `programs::start` ended, with its exit code if it has one, or couldn't start. |
| `on_terminal_opened(request: u32, result: Result<u64, String>)` | The answer to `terminals::open`: the session's id. |
| `on_terminal_input(session: u64, data: Vec<u8>)` | What the user typed into a terminal this plugin draws. |
| `on_terminal_resized(session: u64, columns: u16, rows: u16)` | That terminal's size, once it shows and then on every change. |
| `on_terminal_closed(session: u64)` | A terminal this plugin opened was closed. |
| `on_clipboard_read(request: u32, result: Result<String, String>)` | The answer to `clipboard::read`. |
| `on_copied(text: String)` | The user copied text from a terminal (`clipboard.read`). |
