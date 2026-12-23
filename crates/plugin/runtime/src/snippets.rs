//! Snippets as plugins read and save them (`snippets`).

/// Snippets one plugin may keep.
pub const SNIPPETS_MAX: usize = 200;
/// Longest snippet body, in bytes.
pub const SNIPPET_BODY_MAX: usize = 64 * 1024;
const NAME_MAX: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetInfo {
    pub id: u64,
    pub name: String,
    pub body: String,
    pub tags: Vec<String>,
    pub folder: Option<String>,
    /// The asking plugin made it.
    pub own: bool,
}

/// What `snippets.save` stores, checked by [`SnippetDraft::check`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnippetDraft {
    /// `None` adds a snippet.
    pub id: Option<u64>,
    pub name: String,
    pub body: String,
    pub tags: Vec<String>,
}

impl SnippetDraft {
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > NAME_MAX
            || self.name.contains(char::is_control)
        {
            return Err("the name is one line of 1 to 200 characters".into());
        }
        if self.body.trim().is_empty() {
            return Err("the snippet is empty".into());
        }
        if self.body.len() > SNIPPET_BODY_MAX {
            return Err("a snippet may hold at most 64 KB".into());
        }
        // Tags are stored as one comma-separated line.
        let bad = |t: &String| t.trim().is_empty() || t.chars().count() > 40 || t.contains(',');
        if self.tags.len() > 20 || self.tags.iter().any(bad) {
            return Err("at most 20 tags of 1 to 40 characters, without commas".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_bodies_and_tags_are_checked() {
        let good = SnippetDraft {
            id: None,
            name: "uptime".into(),
            body: "uptime".into(),
            tags: vec!["lab".into()],
        };
        assert!(good.check().is_ok());
        for bad in [
            SnippetDraft {
                name: " ".into(),
                ..good.clone()
            },
            SnippetDraft {
                body: String::new(),
                ..good.clone()
            },
            SnippetDraft {
                body: "x".repeat(SNIPPET_BODY_MAX + 1),
                ..good.clone()
            },
            SnippetDraft {
                tags: vec!["a,b".into()],
                ..good.clone()
            },
        ] {
            assert!(bad.check().is_err());
        }
    }
}
