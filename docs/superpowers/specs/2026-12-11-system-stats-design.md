# System stats for plugins: design

Plugin API 0.2 adds system stats and two places plugins can show things: a status bar and a side panel tab. The first plugin to use them, System Monitor, lives in its own repository, `0xtbug/Hexa-plugins`.

## Why

Hexa's plugin system is for the community: features should be plugins where they can be. The user wants to see a machine's CPU, memory, and upload/download speed while working. "Machine" means the server in the active tab, or this PC when there is none. That makes a good first community plugin, and the API it needs (stats, a status bar item, a panel) is useful to other plugins too.

## Goals

- **Stats for plugins:** CPU use, memory used/total, swap, network upload and download per second, root disk used/total, uptime, and load average. They come from:
  - the active tab's SSH server, if it runs Linux;
  - otherwise this PC.
- **Status bar:** a strip along the bottom of the window. Plugins put a short text item in it, such as `CPU 12% · RAM 3.1/8 GB · ↑ 20 KB/s ↓ 1.2 MB/s`.
- **Panel tab:** a plugin can fill a tab in the terminal side panel with headings, label/value rows, bars, and small line charts. Clicking a plugin's status item opens its panel.
- **System Monitor plugin** in `0xtbug/Hexa-plugins`. It shows the summary in the status bar and the details, with a 2-minute CPU and network chart, in its panel. Its README covers building and installing. CI builds it and attaches the `.hexa-plugin` to a GitHub release.

## Non-goals

- Plugins running commands on servers. That is a separate decision; it would need its own permission and a strong warning.
- Per-process lists, and history beyond what a plugin keeps itself.
- Stats from non-Linux servers. macOS and BSD servers show as "not available" for now.
- Moving `hello-command` and `snow-cat` out of Hexa. They are test fixtures and the guide links to them.

## Anti-goals

These would count as failures even if the feature works:

- The terminal stutters or typing lags while stats are collected.
- A new password or key prompt appears to collect stats, or a second SSH connection is opened.
- Stats are collected when no running plugin has asked for them.
- A plugin built for 0.1 stops loading.

## Approaches

- **A. Hexa collects, plugins show (chosen).** Hexa reads the numbers itself and hands plugins a finished record through a `system` interface, behind a `system-stats` permission. Plugins only format and lay out. A plugin can't run anything on a server.
- **B. Plugins run commands on the server.** The most flexible option: a plugin could read anything, for example `docker stats`. A malicious plugin could also run any command on every server you have open. Rejected for now.
- **C. Built into Hexa, no plugin.** The fastest to build, but it works against the goal that features can be plugins.

The user picked A.

## Design

### Collecting stats (Hexa)

The collector:

- Runs only while at least one running plugin has the `system-stats` permission.
- Takes one sample every 2 seconds, and only while a Hexa window is active.
- Runs on the session runtime, so nothing waits on the UI thread.

Where the numbers come from:

- **Remote:** one command over the tab's existing connection, using `Connection::run`. The command is fixed by Hexa; plugins can't change it:

  ```
  cat /proc/stat /proc/meminfo /proc/net/dev /proc/uptime /proc/loadavg; df -kP /
  ```

  Parsing is pure functions in `hexa-session`, unit-tested on captured output. CPU percent and network rates come from the difference between two samples. Loopback (`lo`) is left out of the network totals.
- **Local:** the `sysinfo` crate (already in the lockfile through a dependency; pin it directly).

Choosing the source:

- The active tab's source decides: an SSH tab uses its connection, and any other tab or page uses this PC.
- In a split tab, the focused pane decides. With several windows, the active window decides; there is one collector for the app, like the plugin host. (Calls made while writing this, not asked.)
- Each sample opens a short exec channel on the existing connection. That is cheap and needs no new authentication.
- When the source changes, rates restart: the first sample after a switch has no rates.
- If the remote command fails or the output can't be parsed (for example a non-Linux server), that tab shows "not available". It doesn't fall back to this PC, because showing local numbers under the server's name would mislead. Hexa doesn't retry the command on that connection until it reconnects.

### API 0.2 (WIT)

The changes only add to the WIT; nothing in 0.1 changes.

```wit
/// Permission `system-stats`.
interface system {
  enum source { remote, local, unavailable }
  record stats {
    source: source,
    /// The host's name in Hexa, or "This PC".
    label: string,
    cpu-percent: option<f32>,
    cores: option<u32>,
    mem-used: option<u64>, mem-total: option<u64>,
    swap-used: option<u64>, swap-total: option<u64>,
    /// Bytes per second; none on the first sample after a switch.
    net-rx: option<u64>, net-tx: option<u64>,
    disk-used: option<u64>, disk-total: option<u64>,
    uptime-secs: option<u64>,
    load: option<tuple<f32, f32, f32>>,
  }
  /// The latest sample, or none before the first one.
  current: func() -> option<stats>;
}

/// Permission `ui` (granted by default, like commands).
interface ui {
  variant row {
    heading(string),
    stat(tuple<string, string>),
    /// Label, value text, fill from 0 to 1.
    bar(tuple<string, string, f32>),
    /// Label and points, oldest first, drawn scaled to their max.
    chart(tuple<string, list<f32>>),
    text(string),
  }
  set-status: func(text: string, tooltip: option<string>);
  clear-status: func();
  set-panel: func(title: string, rows: list<row>);
  clear-panel: func();
}
```

How plugins get updates:

- A plugin with `system-stats` gets `tick` after each new sample, even with no decorations, and reads `system.current()` there.
- `tick` is the existing export, so the world gains no exports. That keeps 0.1 plugins loadable.
- The latest sample reaches the worker the same way sprite positions do: pushed with the tick and read by the import.

Limits:

- Status text: 80 characters, one line.
- A panel: at most 100 rows.
- A chart: at most 120 points.

Hexa cuts off anything longer and logs a warning in the plugin's log.

Versions:

- Manifests may say `api = "0.1"` or `"0.2"`; this Hexa accepts both.
- A plugin that uses the new interfaces says `0.2`. An older Hexa then refuses it with the existing clear message, instead of failing to link.
- Permissions: `system-stats` is shown in the install dialog as "See CPU, memory, disk and network use of this PC and the servers you open". `ui` is granted by default.

### Status bar (app)

- A strip under the tab content, one line high, in the sidebar background color.
- It shows only while some plugin has a status item.
- Items appear in order of plugin name, separated by a divider, and each has a tooltip.
- Clicking an item opens the side panel on that plugin's panel tab. If no terminal tab is open, the click does nothing and the tooltip says to open a terminal.
- When a plugin stops, its item and panel go away.

### Panel tab (app)

- The terminal side panel gets a fourth tab, Plugins, with the Puzzle icon. It appears only while some plugin has a panel.
- With more than one panel, a small dropdown at the top picks one.
- Rows use the existing theme:
  - headings use the section style;
  - stat rows put the label left and the value right;
  - bars are a thin track filled in the accent color;
  - charts are a line drawn on a `canvas`, 48 px high.

### Plugins repository: `0xtbug/Hexa-plugins`

The repository is public and empty now.

```
README.md                      list of plugins, how to install, how to build
system-monitor/
  Cargo.toml                   hexa-plugin-sdk from git (Hexa repo)
  plugin.toml                  id dev.hexa.system-monitor, api 0.2, permission system-stats
  src/lib.rs
  README.md
scripts/pack-plugin.sh / .ps1  copied from Hexa
.github/workflows/build.yml    build every plugin on PRs; on a tag
                               <plugin>-v<version>, attach its .hexa-plugin to a release
```

- **SDK dependency:** `hexa-plugin-sdk = { git = "https://github.com/0xtbug/Hexa", branch = "dev" }`. After a Hexa release that contains 0.2, it switches to `tag = "v<version>"`. Until 0.2 is on `dev`, the plugin can't build in CI, so the repository is pushed after the Hexa side is merged.
- **The plugin:**
  - Status text: `CPU 12% · RAM 3.1/8 GB · ↑ 20 KB/s ↓ 1.2 MB/s`, with the source label in the tooltip.
  - Panel: CPU and memory as bars, disk, swap, uptime and load as rows, and charts of the last 60 samples (2 minutes) for CPU and for download/upload.
  - It keeps no storage.

## Testing

- **Parser:** unit tests on captured `/proc` and `df` output, including a two-sample rate test, a missing-field test, and a test for garbage output.
- **Runtime:** a new fixture plugin, `stats`, sets a status item and a panel from `tick` using an injected sample. Tests cover:
  - the limits;
  - a plugin without `system-stats` gets none from `current()`;
  - the 0.1 `hello.wasm` still loads and runs.
- **Collector:** source switching resets rates, and nothing is sampled when no running plugin has the permission.
- **Manual:**
  - against a real Linux server, or WSL over SSH; the test server can't run commands;
  - local mode;
  - a status click opens the panel.

## Left to the builder

- Where the collector lives (an `app` module or a new `hexa-plugins` module fed by the app) and how it learns the active tab.
- Whether the WIT package version stays `0.1.0` or both versions are linked. The rule is fixed: 0.1 components must keep loading, and a test proves it.
- Exact spacing and colors within the theme.
- Byte and rate formatting in the plugin (KB/MB, one decimal).
