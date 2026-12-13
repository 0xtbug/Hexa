//! Whether the line under the cursor is a password prompt, checked before
//! Hexa types a saved password for a plugin.

/// Ok when `line`, trimmed, ends with `:` and mentions "password" (any
/// case). A prompt of the form `… password for <name>:` must name
/// `login_user`, so a password isn't typed into another user's prompt, as
/// after a nested `ssh`; with no known login such a prompt is refused.
/// ssh's own `user@host's password:` is always refused: it logs in to
/// another server.
pub fn password_prompt(line: &str, login_user: Option<&str>) -> Result<(), String> {
    let line = line.trim();
    let lower = line.to_ascii_lowercase();
    if !line.ends_with(':') || !lower.contains("password") {
        return Err("the cursor line isn't a password prompt".into());
    }
    // ssh's own prompt, "user@host's password:", is a login to another
    // server (a nested ssh), never this session's.
    if lower.contains("'s password") {
        return Err("the prompt is another server's login".into());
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
    fn refuses_another_servers_login() {
        // A nested `ssh` asking for another server's password: the vault
        // password must never go there, whoever the user is.
        for line in [
            "budi@10.0.0.5's password: ",
            "budi@web-2's password:",
            "root@db's Password:",
        ] {
            assert_eq!(
                password_prompt(line, Some("budi")).unwrap_err(),
                "the prompt is another server's login",
                "{line}"
            );
        }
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
