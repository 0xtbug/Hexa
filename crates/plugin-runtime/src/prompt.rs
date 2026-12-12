//! Whether the line under the cursor is a password prompt, checked before
//! Hexa types a saved password for a plugin.

/// Ok when `line`, trimmed, ends with `:` and mentions "password" (any
/// case). A prompt of the form `… password for <name>:` must name
/// `login_user`, so a password isn't typed into another user's prompt, as
/// after a nested `ssh`; with no known login such a prompt is refused.
pub fn password_prompt(line: &str, login_user: Option<&str>) -> Result<(), String> {
    let line = line.trim();
    let lower = line.to_ascii_lowercase();
    if !line.ends_with(':') || !lower.contains("password") {
        return Err("the cursor line isn't a password prompt".into());
    }
    if let Some(at) = lower.rfind("password for ") {
        let name = line[at + "password for ".len()..]
            .trim_end_matches(':')
            .trim();
        if login_user != Some(name) {
            return Err("the prompt is for another user".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_prompt_cases() {
        assert!(password_prompt("[sudo] password for budi: ", Some("budi")).is_ok());
        assert!(password_prompt("Password:", Some("budi")).is_ok());
        assert!(password_prompt("PASSWORD:  ", None).is_ok());
        assert!(password_prompt("budi@web:~$ ", Some("budi")).is_err());
        assert!(password_prompt("echo password:x", Some("budi")).is_err());
        assert!(password_prompt("[sudo] password for root:", Some("budi")).is_err());
        assert!(password_prompt("Password for root:", Some("budi")).is_err());
        assert!(password_prompt("[sudo] password for budi:", None).is_err());
    }

    #[test]
    fn errors_say_why() {
        assert_eq!(
            password_prompt("$ ", None).unwrap_err(),
            "the cursor line isn't a password prompt"
        );
        assert_eq!(
            password_prompt("[sudo] password for root:", Some("budi")).unwrap_err(),
            "the prompt is for another user"
        );
    }
}
