//! The fake server files, forwarding rules and snippets behind `sftp`,
//! `forwards` and `snippets`.

use std::collections::BTreeMap;

use hexa_plugin_runtime::{
    ForwardInfo, ForwardState, NewForward, SftpEntry, SftpOp, SftpReply, SnippetDraft, SnippetInfo,
};

const DENIED: &str = "denied by the user";

/// A file (with its bytes) or a folder.
#[derive(Clone)]
struct Node {
    data: Option<Vec<u8>>,
    mode: u32,
}

#[derive(Default)]
pub(crate) struct FakeServers {
    /// Files and folders by session and absolute path.
    nodes: BTreeMap<(u64, String), Node>,
    pub(crate) forwards: Vec<ForwardInfo>,
    pub(crate) snippets: Vec<SnippetInfo>,
}

fn name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

fn entry(path: &str, node: &Node) -> SftpEntry {
    SftpEntry {
        name: name_of(path),
        is_folder: node.data.is_none(),
        is_link: false,
        size: node.data.as_ref().map_or(0, |d| d.len() as u64),
        modified: Some(0),
        permissions: Some(node.mode),
    }
}

/// Whether `path` lies somewhere under `folder`.
fn under(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder.trim_end_matches('/'))
        .is_some_and(|rest| rest.starts_with('/'))
}

impl FakeServers {
    /// Adds a file, and the folders above it.
    pub(crate) fn put(&mut self, session: u64, path: &str, data: &[u8]) {
        let folders = path.match_indices('/').map(|(at, _)| &path[..at]);
        for folder in folders.filter(|f| !f.is_empty()) {
            self.nodes
                .entry((session, folder.to_string()))
                .or_insert(Node {
                    data: None,
                    mode: 0o755,
                });
        }
        self.nodes.insert(
            (session, path.to_string()),
            Node {
                data: Some(data.to_vec()),
                mode: 0o644,
            },
        );
    }

    pub(crate) fn file(&self, session: u64, path: &str) -> Option<Vec<u8>> {
        self.nodes.get(&(session, path.to_string()))?.data.clone()
    }

    pub(crate) fn sftp(&mut self, session: u64, op: SftpOp) -> Result<SftpReply, String> {
        let key = |path: &str| (session, path.trim_end_matches('/').to_string());
        let missing = || "No such file".to_string();
        match op {
            SftpOp::List { path } => {
                let folder = path.trim_end_matches('/');
                // The root and the login folder always exist.
                let known = folder.is_empty()
                    || self
                        .nodes
                        .get(&key(folder))
                        .is_some_and(|n| n.data.is_none());
                if !known {
                    return Err(missing());
                }
                let entries = self
                    .nodes
                    .iter()
                    .filter(|((s, p), _)| {
                        *s == session
                            && p.rsplit_once('/')
                                .is_some_and(|(parent, _)| parent == folder)
                    })
                    .map(|((_, p), node)| entry(p, node))
                    .collect();
                return Ok(SftpReply::Entries(entries));
            }
            SftpOp::Stat { path } => {
                let node = self.nodes.get(&key(&path)).ok_or_else(missing)?;
                return Ok(SftpReply::Entry(entry(&path, node)));
            }
            SftpOp::Read { path } => {
                let data = self.file(session, &path).ok_or_else(missing)?;
                return Ok(SftpReply::Data(data));
            }
            SftpOp::Write { path, data } => self.put(session, &path, &data),
            SftpOp::CreateFolder { path } => {
                if self.nodes.contains_key(&key(&path)) {
                    return Err("the folder exists".into());
                }
                self.nodes.insert(
                    key(&path),
                    Node {
                        data: None,
                        mode: 0o755,
                    },
                );
            }
            SftpOp::Rename { from, to } => {
                if !self.nodes.contains_key(&key(&from)) {
                    return Err(missing());
                }
                // What a folder holds moves along.
                let moved: Vec<(u64, String)> = self
                    .nodes
                    .keys()
                    .filter(|(s, p)| *s == session && (*p == from || under(p, &from)))
                    .cloned()
                    .collect();
                for old in moved {
                    if let Some(node) = self.nodes.remove(&old) {
                        let path = format!("{to}{}", &old.1[from.len()..]);
                        self.nodes.insert((session, path), node);
                    }
                }
            }
            SftpOp::Remove { path } => {
                let full = self
                    .nodes
                    .keys()
                    .any(|(s, p)| *s == session && under(p, &path));
                if full {
                    return Err("the folder isn't empty".into());
                }
                self.nodes.remove(&key(&path)).ok_or_else(missing)?;
            }
            SftpOp::SetPermissions { path, mode } => {
                self.nodes.get_mut(&key(&path)).ok_or_else(missing)?.mode = mode;
            }
        }
        Ok(SftpReply::Done)
    }

    pub(crate) fn switch_forward(&mut self, id: u64, on: bool, ok: bool) -> Result<(), String> {
        let rule = self
            .forwards
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or_else(|| format!("no forwarding rule {id}"))?;
        if !ok {
            return Err(DENIED.into());
        }
        if !on && rule.state == ForwardState::Stopped {
            return Err("the rule isn't running".into());
        }
        rule.state = if on {
            ForwardState::Listening(format!(
                "{}:{}",
                rule.rule.bind_address, rule.rule.bind_port
            ))
        } else {
            ForwardState::Stopped
        };
        Ok(())
    }

    pub(crate) fn create_forward(&mut self, rule: NewForward, ok: bool) -> Result<u64, String> {
        if !ok {
            return Err(DENIED.into());
        }
        let id = self.forwards.iter().map(|r| r.id).max().unwrap_or(0) + 1;
        self.forwards.push(ForwardInfo {
            id,
            rule,
            autostart: false,
            state: ForwardState::Stopped,
            bytes_in: 0,
            bytes_out: 0,
        });
        Ok(id)
    }

    pub(crate) fn save_snippet(&mut self, draft: SnippetDraft) -> Result<u64, String> {
        if let Some(id) = draft.id {
            let own = self.own_snippet(id)?;
            let snippet = &mut self.snippets[own];
            snippet.name = draft.name;
            snippet.body = draft.body;
            snippet.tags = draft.tags;
            return Ok(id);
        }
        let id = self.snippets.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        self.snippets.push(SnippetInfo {
            id,
            name: draft.name,
            body: draft.body,
            tags: draft.tags,
            folder: Some("Test".into()),
            own: true,
        });
        Ok(id)
    }

    pub(crate) fn remove_snippet(&mut self, id: u64) -> Result<(), String> {
        let own = self.own_snippet(id)?;
        self.snippets.remove(own);
        Ok(())
    }

    fn own_snippet(&self, id: u64) -> Result<usize, String> {
        self.snippets
            .iter()
            .position(|s| s.id == id && s.own)
            .ok_or_else(|| format!("snippet {id} isn't this plugin's"))
    }
}
