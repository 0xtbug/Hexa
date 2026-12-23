
## The `Plugin` trait

A plugin is a type that implements `Plugin`, passed to `export_plugin!`.

| Method | When |
|---|---|
| `init() -> Result<(), String>` | Once after Hexa loads the plugin. Register commands, start timers and set status items here. An error stops the plugin and is shown to the user. |
| `run_command(id: String) -> Result<(), String>` | One of its commands was picked in the palette or with its shortcut. An error is shown to the user. |
| `tick(state: WorldState)` | About 10 times a second, only while the plugin has decorations. |
| `on_any_event(event: &Event)` | Every event, before the method for its kind; for logging. |
| `on_…` | One kind of event each: see [Events](#events). |
