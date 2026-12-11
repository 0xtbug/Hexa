//! The plugin's logic as plain functions: no Hexa calls, so `cargo test`
//! checks them directly.

/// What the button says after `clicks` clicks.
pub fn greeting(clicks: u32) -> String {
    match clicks {
        1 => "Hello!".to_string(),
        n => format!("Hello again ({n} times)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greets_then_counts() {
        assert_eq!(greeting(1), "Hello!");
        assert_eq!(greeting(3), "Hello again (3 times)");
    }
}
