//! The shortcuts plugins may suggest for their commands.

/// `text` in one spelling (`ctrl-alt-shift-secondary-key`), or why it can't
/// be a plugin's shortcut. Two modifiers are required so a plugin can't
/// take over typing or a terminal's own keys such as Ctrl+C.
pub fn plugin_shortcut(text: &str) -> Result<String, String> {
    const ORDER: [&str; 4] = ["ctrl", "alt", "shift", "secondary"];
    let refuse = |why: &str| Err(format!("shortcut {text:?}: {why}"));
    let lower = text.to_ascii_lowercase();
    let mut parts: Vec<&str> = lower.split('-').collect();
    let key = parts.pop().unwrap_or_default();
    let function_key = key
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n) && key == format!("f{n}"));
    let single = key.len() == 1 && key.bytes().all(|b| b.is_ascii_alphanumeric());
    if !function_key && !single {
        return refuse("the key is a letter, a digit or f1 to f12");
    }
    if parts.iter().any(|p| !ORDER.contains(p)) {
        return refuse("modifiers are ctrl, alt, shift and secondary");
    }
    let held: Vec<&str> = ORDER.into_iter().filter(|m| parts.contains(m)).collect();
    if held.len() != parts.len() {
        return refuse("a modifier is repeated");
    }
    // `secondary` is Ctrl on Windows and Linux, so the pair is one key there.
    if held.len() < 2 || (held.contains(&"ctrl") && held.contains(&"secondary")) {
        return refuse("use at least two different modifiers");
    }
    Ok(format!("{}-{key}", held.join("-")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_modifiers_and_a_plain_key() {
        assert_eq!(plugin_shortcut("alt-ctrl-M").as_deref(), Ok("ctrl-alt-m"));
        assert_eq!(
            plugin_shortcut("secondary-shift-f5").as_deref(),
            Ok("shift-secondary-f5")
        );
        for bad in [
            "",
            "m",
            "ctrl-c",
            "shift-a",
            "ctrl-ctrl-a",
            "ctrl-alt-",
            "ctrl-alt-enter",
            "ctrl-alt-f13",
            "ctrl-alt-f05",
            "ctrl-secondary-a",
            "hyper-ctrl-a",
            "ctrl-alt-a b",
        ] {
            assert!(plugin_shortcut(bad).is_err(), "{bad}");
        }
    }
}
