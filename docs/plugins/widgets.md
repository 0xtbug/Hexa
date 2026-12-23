# Widgets

A panel in the side bar, a tab, and a page of a plugin's own are all lists of
widgets. You describe them with `ui::PanelBuilder`; Hexa draws them in its
own style, so they follow the user's theme and font.

![The widget gallery in Hexa](widgets.png)

This is the
[widget-gallery](https://github.com/0xtbug/Hexa-plugins/tree/main/examples/widget-gallery)
example. Load it in development mode to try each one.

```rust
ui::PanelBuilder::new("Server")
    .stat("Uptime", "3 days")
    .meter("Disk", "91%", 0.91, Color::Danger)
    .row(|r| r.button("start", "Start").button("stop", "Stop"))
    .show()?;
```

`show()` puts it in the side bar. `show_as_tab()` makes it a tab instead,
which `ui::open_tab(id)` brings to the front. Give each its own `id("…")`
when there is more than one. Showing the same id again replaces everything in
it, so draw the whole thing from your state each time.

## Showing something

| Method | |
|---|---|
| `heading(text)` | A heading. |
| `text(text)` | A paragraph. |
| `colored(text, color)` | Text in a color. |
| `label(ui::Label { … })` | Text with a color, size, weight, or the terminal's font. Start from `ui::label(text, color)`. |
| `markdown(text)` | Headings, lists, emphasis, code and `https` links. |
| `stat(label, value)` | A label with a value at the right. |
| `bar(label, value, fraction)` | The same with a bar, `fraction` from 0 to 1. |
| `meter(label, value, fraction, color)` | A bar in a color. |
| `chart(label, &points)` | A line chart of up to 120 numbers. |
| `image("assets/…", width, height)` | A picture from `assets/`. |
| `separator()` | A line. |

## Asking for something

Each has an id you choose. It comes back in the event.

| Method | Event |
|---|---|
| `button(id, label)` | `on_click(id)` |
| `styled_button(id, label, style, icon)` | `on_click(id)`. Styles: `Normal`, `Primary`, `Danger`, `Quiet`. |
| `rows(vec![ui::row(id, title)])` | `on_click(row id)`. A row may have a second line (`detail`) and text at the right (`trailing`). |
| `table(&columns, vec![ui::table_row(id, &cells)])` | `on_click(row id)`; none for a row with an empty id. |
| `input(id, label, value)` | `on_input(id, text)` as the user types |
| `text_area(id, label, value)` | `on_input(id, text)` |
| `password(id, label)` | `on_input(id, text)`; the text is hidden on screen. |
| `select(id, label, &options, selected)` | `on_input(id, option id)` |
| `toggle(id, label, on)` | `on_toggle(id, on)` |

## Laying out

Without these, widgets go below each other. Each takes a closure that adds
the widgets inside, and they nest up to 6 deep.

| Method | |
|---|---|
| `row(\|r\| …)` | Beside each other, sharing the width evenly. |
| `column(\|c\| …)` | Below each other, such as one half of a row. |
| `flow(\|f\| …)` | Beside each other, each as wide as it needs, wrapping. Good for buttons. |
| `grid(3, \|g\| …)` | In this many columns, 1 to 6. |
| `card(\|c\| …)` | Below each other in a bordered box. |
| `group(ui::Group { … }, \|g\| …)` | Any of these with your own gap, padding, background and border. Start from `ui::group(layout)`. |

## Colors and icons

Use the named colors, `Text`, `Muted`, `Accent`, `Success`, `Warning`,
`Danger` and `Info`: they change with the theme and stay readable.
`Color::Rgb(0xRRGGBB)` is always the same color.

Icons are [Lucide](https://lucide.dev/icons) names, such as `"play"`. A name
Hexa doesn't have shows a puzzle piece.

## Around the panel

- `ui::status(slot, text, tooltip)` puts text in the status bar; a click
  opens the panel. Slots are 0 to 2.
- `ui::set_menu(&items)` adds items to the right-click menus of hosts,
  terminals, tabs and files, and buttons to the title bar.
- `ui::confirm(title, text)` and `ui::prompt(title, label, default)` open
  dialogs. The answers come to `on_confirmed` and `on_prompted`.

A panel or tab holds at most 200 widgets, counting each group as two.
