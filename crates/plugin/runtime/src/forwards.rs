//! Port forwarding rules as plugins see and suggest them (`forwards`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardKind {
    Local,
    Remote,
    Dynamic,
}

/// How a rule is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ForwardState {
    #[default]
    Stopped,
    Starting,
    /// The address it listens on.
    Listening(String),
    Failed(String),
}

/// A rule a plugin wants saved, checked by [`NewForward::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewForward {
    pub host_id: u64,
    pub label: String,
    pub kind: ForwardKind,
    pub bind_address: String,
    pub bind_port: u16,
    pub target_host: String,
    pub target_port: u16,
}

impl NewForward {
    pub fn check(&self) -> Result<(), String> {
        let word = |s: &str| !s.is_empty() && s.len() <= 255 && !s.contains(char::is_whitespace);
        if !word(&self.bind_address) {
            return Err("the bind address is not an address".into());
        }
        if self.bind_port == 0 {
            return Err("the bind port is 1 to 65535".into());
        }
        if self.kind != ForwardKind::Dynamic && (!word(&self.target_host) || self.target_port == 0)
        {
            return Err("a local or remote forward needs a target host and port".into());
        }
        if self.label.chars().count() > 200 || self.label.contains(char::is_control) {
            return Err("the label is one line of at most 200 characters".into());
        }
        Ok(())
    }
}

/// A saved rule and how it is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardInfo {
    pub id: u64,
    pub rule: NewForward,
    pub autostart: bool,
    pub state: ForwardState,
    pub bytes_in: u64,
    pub bytes_out: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_is_needed_except_for_dynamic() {
        let mut rule = NewForward {
            host_id: 1,
            label: "db".into(),
            kind: ForwardKind::Local,
            bind_address: "127.0.0.1".into(),
            bind_port: 5433,
            target_host: "db".into(),
            target_port: 5432,
        };
        assert!(rule.check().is_ok());
        rule.target_host.clear();
        assert!(rule.check().is_err());
        rule.kind = ForwardKind::Dynamic;
        assert!(rule.check().is_ok());
        rule.bind_port = 0;
        assert!(rule.check().is_err());
    }
}
