//! Changes a plugin suggests to the user's saved hosts.

const LABEL_MAX: usize = 200;
const ADDRESS_MAX: usize = 255;
const USERNAME_MAX: usize = 64;
const TAG_MAX: usize = 40;
const TAGS_MAX: usize = 20;

/// New values for a host's fields; `None` keeps what is there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostChange {
    pub label: Option<String>,
    pub address: Option<String>,
    pub port: Option<u16>,
    /// Empty clears it.
    pub username: Option<String>,
    /// By name; empty takes the host out of its group.
    pub group: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostEdit {
    Create(HostChange),
    Update(u64, HostChange),
    Remove(u64),
}

impl HostEdit {
    /// Trims the text fields and checks them against the host form's
    /// limits. Nothing is cut: the user approves exactly what is saved.
    pub fn check(mut self) -> Result<Self, String> {
        let (change, new) = match &mut self {
            Self::Create(change) => (change, true),
            Self::Update(_, change) => (change, false),
            Self::Remove(_) => return Ok(self),
        };
        for (name, field, max) in [
            ("label", &mut change.label, LABEL_MAX),
            ("address", &mut change.address, ADDRESS_MAX),
            ("username", &mut change.username, USERNAME_MAX),
            ("group", &mut change.group, LABEL_MAX),
        ] {
            if let Some(text) = field {
                *text = text.trim().to_string();
                check_text(name, text, max)?;
            }
        }
        if let Some(tags) = &change.tags {
            if tags.len() > TAGS_MAX {
                return Err(format!("a host has at most {TAGS_MAX} tags"));
            }
            for tag in tags {
                check_text("tag", tag, TAG_MAX)?;
                // Tags are typed and stored as a list with commas.
                if tag.trim().is_empty() || tag.contains(',') {
                    return Err("tags can't be empty or have a comma".into());
                }
            }
        }
        if change.label.as_deref() == Some("") {
            return Err("the label can't be empty".into());
        }
        let address = change.address.as_deref();
        if address == Some("") || (new && address.is_none()) {
            return Err("a host needs an address".into());
        }
        if address.is_some_and(|a| a.chars().any(char::is_whitespace)) {
            return Err("the address has a space".into());
        }
        if change.port == Some(0) {
            return Err("ports are 1 to 65535".into());
        }
        if !new && *change == HostChange::default() {
            return Err("nothing to change".into());
        }
        Ok(self)
    }
}

/// Control characters would let the approval dialog show something else
/// than what is saved.
fn check_text(name: &str, text: &str, max: usize) -> Result<(), String> {
    if text.chars().count() > max {
        return Err(format!("the {name} is at most {max} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("the {name} has a control character"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(label: &str, address: &str) -> HostChange {
        HostChange {
            label: Some(label.into()),
            address: Some(address.into()),
            ..Default::default()
        }
    }

    #[test]
    fn edits_are_checked() {
        let ok = HostEdit::Create(change(" web ", "10.0.0.1"))
            .check()
            .unwrap();
        assert_eq!(ok, HostEdit::Create(change("web", "10.0.0.1")));
        assert!(HostEdit::Create(HostChange::default()).check().is_err());
        assert!(HostEdit::Create(change("web", "")).check().is_err());
        assert!(HostEdit::Create(change("web", "a b")).check().is_err());
        assert!(HostEdit::Create(change("a\nb", "x")).check().is_err());
        assert!(HostEdit::Update(1, HostChange::default()).check().is_err());
        assert!(HostEdit::Remove(1).check().is_ok());
        let tags = |tags: &[&str]| HostChange {
            tags: Some(tags.iter().map(|t| t.to_string()).collect()),
            ..Default::default()
        };
        assert!(HostEdit::Update(1, tags(&["a", "b"])).check().is_ok());
        assert!(
            HostEdit::Update(1, tags(&[])).check().is_ok(),
            "clears them"
        );
        assert!(HostEdit::Update(1, tags(&["a,b"])).check().is_err());
    }
}
