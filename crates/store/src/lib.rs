//! Hexa persistence: one SQLite file holding hosts, groups, vault records
//! and known hosts. Secrets never reach this crate in plain text; the vault
//! hands it sealed bytes.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use rusqlite::{Connection, OptionalExtension as _, params};

mod defaults;
mod model;
mod seal;
pub use model::*;
pub use seal::LOCKED;

/// The text columns sealed with the vault key: everything that names or
/// locates a server.
const SEALED_COLUMNS: &[(&str, &[&str])] = &[
    (
        "hosts",
        &["label", "address", "username", "tags", "env", "proxy"],
    ),
    ("groups", &["name", "default_username"]),
    ("identities", &["name", "username"]),
    ("known_hosts", &["host"]),
    ("forward_rules", &["bind_address", "target_host", "label"]),
    ("history", &["label", "target", "error"]),
    ("plugin_kv", &["value"]),
    ("plugin_groups", &["name"]),
    ("plugin_hosts", &["entry_key"]),
    ("plugin_net_grants", &["origin"]),
];

/// Schema versions, applied in order. Each entry moves `user_version` up by one.
const MIGRATIONS: &[&str] = &[
    r#"
    CREATE TABLE groups (
        id INTEGER PRIMARY KEY,
        parent_id INTEGER REFERENCES groups(id) ON DELETE SET NULL,
        name TEXT NOT NULL,
        default_username TEXT,
        default_identity_id INTEGER REFERENCES identities(id) ON DELETE SET NULL
    );
    CREATE TABLE identities (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        kind TEXT NOT NULL,
        username TEXT,
        public_key TEXT,
        sealed BLOB NOT NULL
    );
    CREATE TABLE hosts (
        id INTEGER PRIMARY KEY,
        label TEXT NOT NULL,
        address TEXT NOT NULL,
        port INTEGER NOT NULL DEFAULT 22,
        username TEXT,
        identity_id INTEGER REFERENCES identities(id) ON DELETE SET NULL,
        jump_host_id INTEGER REFERENCES hosts(id) ON DELETE SET NULL,
        group_id INTEGER REFERENCES groups(id) ON DELETE SET NULL,
        tags TEXT NOT NULL DEFAULT '',
        color TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE known_hosts (
        host TEXT NOT NULL,
        port INTEGER NOT NULL,
        key_type TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        first_seen INTEGER NOT NULL,
        PRIMARY KEY (host, port)
    );
    CREATE TABLE vault_meta (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        salt BLOB NOT NULL,
        check_value BLOB NOT NULL
    );
"#,
    r#"
    CREATE TABLE forward_rules (
        id INTEGER PRIMARY KEY,
        host_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        bind_address TEXT NOT NULL,
        bind_port INTEGER NOT NULL,
        target_host TEXT NOT NULL DEFAULT '',
        target_port INTEGER NOT NULL DEFAULT 0,
        autostart INTEGER NOT NULL DEFAULT 0,
        label TEXT NOT NULL DEFAULT ''
    );
"#,
    r#"
    CREATE TABLE snippets (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        body TEXT NOT NULL DEFAULT '',
        tags TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
"#,
    r#"
    CREATE TABLE history (
        id INTEGER PRIMARY KEY,
        at INTEGER NOT NULL,
        kind TEXT NOT NULL,
        host_id INTEGER,
        label TEXT NOT NULL,
        target TEXT NOT NULL DEFAULT '',
        error TEXT
    );
"#,
    r#"
    ALTER TABLE hosts ADD COLUMN startup_snippet_id INTEGER REFERENCES snippets(id) ON DELETE SET NULL;
    ALTER TABLE hosts ADD COLUMN env TEXT NOT NULL DEFAULT '';
    ALTER TABLE hosts ADD COLUMN backspace TEXT NOT NULL DEFAULT '';
    ALTER TABLE hosts ADD COLUMN scheme TEXT NOT NULL DEFAULT '';
"#,
    r#"
    ALTER TABLE snippets ADD COLUMN package TEXT NOT NULL DEFAULT '';
"#,
    r#"
    ALTER TABLE hosts ADD COLUMN protocol TEXT NOT NULL DEFAULT '';
    ALTER TABLE hosts ADD COLUMN agent_forwarding INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE hosts ADD COLUMN proxy TEXT NOT NULL DEFAULT '';
"#,
    r#"
    ALTER TABLE hosts ADD COLUMN charset TEXT NOT NULL DEFAULT '';
"#,
    r#"
    ALTER TABLE hosts ADD COLUMN os TEXT NOT NULL DEFAULT '';
"#,
    r#"
    CREATE TABLE plugins (
        id TEXT PRIMARY KEY,
        version TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 0,
        granted TEXT NOT NULL DEFAULT '',
        wasm_hash TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE plugin_kv (
        plugin_id TEXT NOT NULL,
        key TEXT NOT NULL,
        value TEXT NOT NULL,
        PRIMARY KEY (plugin_id, key)
    );
"#,
    // Hosts a plugin may run commands on ("Allow always"). Host ids alone
    // don't name a server, so nothing here is sealed.
    r#"
    CREATE TABLE plugin_host_grants (
        plugin_id TEXT NOT NULL,
        host_id INTEGER NOT NULL,
        PRIMARY KEY (plugin_id, host_id)
    );
"#,
    // Host grants per capability ("remote.exec", "terminal.read"), and the
    // groups and hosts plugins keep with `hosts.sync`. A group's name and an
    // entry's key name or locate servers, so they are sealed.
    r#"
    CREATE TABLE plugin_host_grants_new (
        plugin_id TEXT NOT NULL,
        host_id INTEGER NOT NULL,
        capability TEXT NOT NULL DEFAULT 'remote.exec',
        PRIMARY KEY (plugin_id, host_id, capability)
    );
    INSERT INTO plugin_host_grants_new (plugin_id, host_id)
        SELECT plugin_id, host_id FROM plugin_host_grants;
    DROP TABLE plugin_host_grants;
    ALTER TABLE plugin_host_grants_new RENAME TO plugin_host_grants;
    CREATE TABLE plugin_groups (
        plugin_id TEXT NOT NULL,
        name TEXT NOT NULL,
        group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE
    );
    CREATE TABLE plugin_hosts (
        plugin_id TEXT NOT NULL,
        group_id INTEGER NOT NULL,
        entry_key TEXT NOT NULL,
        host_id INTEGER NOT NULL REFERENCES hosts(id) ON DELETE CASCADE
    );
"#,
    r#"
    CREATE TABLE plugin_net_grants (
        id INTEGER PRIMARY KEY,
        plugin_id TEXT NOT NULL,
        origin TEXT NOT NULL,
        pin TEXT NOT NULL
    );
"#,
    r#"
    ALTER TABLE plugins ADD COLUMN author_key TEXT;
"#,
    // Which snippets a plugin made, so it can change only those.
    r#"
    CREATE TABLE plugin_snippets (
        plugin_id TEXT NOT NULL,
        snippet_id INTEGER PRIMARY KEY REFERENCES snippets(id) ON DELETE CASCADE
    );
"#,
];

pub struct Store {
    conn: Connection,
    /// The vault key, once the vault is open; until then sealed columns
    /// read as [`LOCKED`] and new values are written plain.
    key: std::cell::RefCell<Option<seal::FieldKey>>,
}

/// Brings a database up to the newest schema.
fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    for (ix, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        conn.execute_batch(&format!(
            "BEGIN; {sql}; PRAGMA user_version = {}; COMMIT;",
            ix + 1
        ))
        .with_context(|| format!("applying migration {}", ix + 1))?;
    }
    Ok(())
}

/// A file in the temp folder for one backup step.
fn scratch_path(what: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("hexa-{what}-{}-{nanos}.db", std::process::id()))
}

/// The setting behind "Update plugins automatically".
const PLUGIN_UPDATE_KEY: &str = "plugins.auto_update";

impl Store {
    /// The database in the user's data directory (`%APPDATA%/Hexa` on Windows).
    pub fn open_default() -> Result<Self> {
        let path = default_path()?;
        adopt_legacy_data(&path);
        let store = Self::open(&path)?;
        store.seed_default_snippets()?;
        // Shortcuts saved before the rename name the old action namespace.
        store.conn.execute(
            "UPDATE OR REPLACE settings SET key = 'keys.hexa::' || substr(key, 14)
             WHERE substr(key, 1, 13) = 'keys.lintas::'",
            [],
        )?;
        Ok(store)
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        migrate(&conn)?;
        Ok(Self {
            conn,
            key: std::cell::RefCell::new(None),
        })
    }

    /// Gives the store the vault key and seals what is still plain.
    pub fn set_field_key(&self, key: [u8; 32]) -> Result<()> {
        *self.key.borrow_mut() = Some(zeroize::Zeroizing::new(key));
        self.seal_plain_rows()
    }

    /// Seals every plain value left in [`SEALED_COLUMNS`]: rows from
    /// before sealing, or written while the vault was closed.
    fn seal_plain_rows(&self) -> Result<()> {
        let key = self.key.borrow();
        let Some(key) = key.as_ref() else {
            return Ok(());
        };
        let tx = self.conn.unchecked_transaction()?;
        for (table, columns) in SEALED_COLUMNS {
            for column in *columns {
                let plain: Vec<(i64, String)> = {
                    let mut stmt = tx.prepare(&format!(
                        "SELECT rowid, {column} FROM {table}
                         WHERE {column} IS NOT NULL AND {column} != '' AND substr({column}, 1, 5) != 'enc1:'"
                    ))?;
                    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                    rows.collect::<rusqlite::Result<_>>()?
                };
                for (rowid, text) in plain {
                    tx.execute(
                        &format!("UPDATE {table} SET {column} = ?1 WHERE rowid = ?2"),
                        params![seal::seal(key, &text), rowid],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// A column value for writing: sealed when the vault key is known.
    fn seal(&self, text: &str) -> String {
        match self.key.borrow().as_ref() {
            Some(key) => seal::seal(key, text),
            None => text.to_string(),
        }
    }

    fn seal_opt(&self, text: &Option<String>) -> Option<String> {
        text.as_deref().map(|t| self.seal(t))
    }

    /// A column value as read: opened when sealed.
    fn unseal(&self, text: String) -> String {
        seal::open(self.key.borrow().as_ref(), text)
    }

    fn unseal_opt(&self, text: Option<String>) -> Option<String> {
        text.map(|t| self.unseal(t))
    }

    /// The whole database as one file's bytes, for a backup.
    pub fn snapshot(&self) -> Result<Vec<u8>> {
        let path = scratch_path("snapshot");
        let _ = std::fs::remove_file(&path);
        self.conn
            .execute("VACUUM INTO ?1", [path.to_string_lossy()])
            .context("copying the database")?;
        let bytes = std::fs::read(&path);
        let _ = std::fs::remove_file(&path);
        Ok(bytes?)
    }

    /// Replaces everything with a database from [`Self::snapshot`].
    pub fn restore_from(&self, bytes: &[u8]) -> Result<()> {
        let path = scratch_path("restore");
        std::fs::write(&path, bytes)?;
        let result = (|| -> Result<()> {
            let target = self
                .conn
                .path()
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .context("this database lives in memory")?;
            let backup = Connection::open(&path).context("reading the backup")?;
            let version: i64 = backup.pragma_query_value(None, "user_version", |r| r.get(0))?;
            if version < 1 || version as usize > MIGRATIONS.len() {
                anyhow::bail!("this backup is not from a Hexa version this one can read");
            }
            // Copied page by page over the live file; this connection sees
            // the new contents on its next query.
            backup
                .backup(
                    rusqlite::MAIN_DB,
                    &target,
                    None::<fn(rusqlite::backup::Progress)>,
                )
                .context("restoring the database")?;
            drop(backup);
            migrate(&self.conn)
        })();
        let _ = std::fs::remove_file(&path);
        result
    }

    // Groups

    pub fn groups(&self) -> Result<Vec<Group>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, parent_id, name, default_username, default_identity_id
             FROM groups",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Group {
                id: r.get(0)?,
                parent_id: r.get(1)?,
                name: self.unseal(r.get(2)?),
                default_username: self.unseal_opt(r.get(3)?),
                default_identity_id: r.get(4)?,
            })
        })?;
        let mut groups: Vec<Group> = rows.collect::<rusqlite::Result<_>>()?;
        groups.sort_by_key(|g| g.name.to_lowercase());
        Ok(groups)
    }

    /// Inserts when `group.id` is 0 and writes the new id back.
    pub fn save_group(&self, group: &mut Group) -> Result<()> {
        if group.id == 0 {
            self.conn.execute(
                "INSERT INTO groups (parent_id, name, default_username, default_identity_id)
                 VALUES (?1, ?2, ?3, ?4)",
                params![
                    group.parent_id,
                    self.seal(&group.name),
                    self.seal_opt(&group.default_username),
                    group.default_identity_id
                ],
            )?;
            group.id = self.conn.last_insert_rowid();
        } else {
            self.conn.execute(
                "UPDATE groups SET parent_id = ?1, name = ?2, default_username = ?3,
                 default_identity_id = ?4 WHERE id = ?5",
                params![
                    group.parent_id,
                    self.seal(&group.name),
                    self.seal_opt(&group.default_username),
                    group.default_identity_id,
                    group.id
                ],
            )?;
        }
        Ok(())
    }

    /// Hosts and subgroups of a deleted group move to the top level.
    pub fn delete_group(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM groups WHERE id = ?1", params![id])?;
        Ok(())
    }

    // Hosts

    pub fn hosts(&self) -> Result<Vec<Host>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, label, address, port, username, identity_id, jump_host_id, group_id,
                    tags, color, startup_snippet_id, env, backspace, scheme,
                    protocol, agent_forwarding, proxy, charset, os
             FROM hosts",
        )?;
        let rows = stmt.query_map([], |r| {
            let tags = self.unseal(r.get(8)?);
            Ok(Host {
                id: r.get(0)?,
                label: self.unseal(r.get(1)?),
                address: self.unseal(r.get(2)?),
                port: r.get(3)?,
                username: self.unseal_opt(r.get(4)?),
                identity_id: r.get(5)?,
                jump_host_id: r.get(6)?,
                group_id: r.get(7)?,
                tags: split_tags(&tags),
                color: r.get(9)?,
                startup_snippet_id: r.get(10)?,
                env: split_env(&self.unseal(r.get(11)?)),
                backspace: r.get(12)?,
                scheme: r.get(13)?,
                protocol: r.get(14)?,
                agent_forwarding: r.get(15)?,
                proxy: self.unseal(r.get(16)?),
                charset: r.get(17)?,
                os: r.get(18)?,
            })
        })?;
        let mut hosts: Vec<Host> = rows.collect::<rusqlite::Result<_>>()?;
        hosts.sort_by_key(|h| h.label.to_lowercase());
        Ok(hosts)
    }

    /// Remembers the operating system found on a host.
    pub fn set_host_os(&self, id: i64, os: &str) -> Result<()> {
        self.conn
            .execute("UPDATE hosts SET os = ?1 WHERE id = ?2", params![os, id])?;
        Ok(())
    }

    pub fn host(&self, id: i64) -> Result<Option<Host>> {
        Ok(self.hosts()?.into_iter().find(|h| h.id == id))
    }

    /// Inserts when `host.id` is 0 and writes the new id back.
    pub fn save_host(&self, host: &mut Host) -> Result<()> {
        let tags = self.seal(&host.tags.join(","));
        let env = self.seal(&join_env(&host.env));
        let (label, address, username, proxy) = (
            self.seal(&host.label),
            self.seal(&host.address),
            self.seal_opt(&host.username),
            self.seal(&host.proxy),
        );
        if host.id == 0 {
            self.conn.execute(
                "INSERT INTO hosts (label, address, port, username, identity_id, jump_host_id,
                                    group_id, tags, color, startup_snippet_id, env, backspace,
                                    scheme, protocol, agent_forwarding, proxy, charset)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
                params![
                    label,
                    address,
                    host.port,
                    username,
                    host.identity_id,
                    host.jump_host_id,
                    host.group_id,
                    tags,
                    host.color,
                    host.startup_snippet_id,
                    env,
                    host.backspace,
                    host.scheme,
                    host.protocol,
                    host.agent_forwarding,
                    proxy,
                    host.charset
                ],
            )?;
            host.id = self.conn.last_insert_rowid();
        } else {
            self.conn.execute(
                "UPDATE hosts SET label = ?1, address = ?2, port = ?3, username = ?4,
                 identity_id = ?5, jump_host_id = ?6, group_id = ?7, tags = ?8, color = ?9,
                 startup_snippet_id = ?10, env = ?11, backspace = ?12, scheme = ?13,
                 protocol = ?14, agent_forwarding = ?15, proxy = ?16, charset = ?17
                 WHERE id = ?18",
                params![
                    label,
                    address,
                    host.port,
                    username,
                    host.identity_id,
                    host.jump_host_id,
                    host.group_id,
                    tags,
                    host.color,
                    host.startup_snippet_id,
                    env,
                    host.backspace,
                    host.scheme,
                    host.protocol,
                    host.agent_forwarding,
                    proxy,
                    host.charset,
                    host.id
                ],
            )?;
        }
        Ok(())
    }

    pub fn delete_host(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM hosts WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// The username and identity a host connects with: its own, else the
    /// nearest group's default, walking up the group tree.
    pub fn effective_login(&self, host: &Host) -> Result<(Option<String>, Option<i64>)> {
        let groups = self.groups()?;
        let mut username = host.username.clone();
        let mut identity = host.identity_id;
        let mut next = host.group_id;
        let mut hops = 0;
        while let Some(group_id) = next {
            let Some(group) = groups.iter().find(|g| g.id == group_id) else {
                break;
            };
            if username.is_none() {
                username = group.default_username.clone();
            }
            if identity.is_none() {
                identity = group.default_identity_id;
            }
            next = group.parent_id;
            hops += 1;
            if hops > groups.len() {
                break; // a cycle; stop rather than spin
            }
        }
        Ok((username, identity))
    }

    // Identities (sealed by the vault)

    pub fn identities(&self) -> Result<Vec<IdentityRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, kind, username, public_key, sealed
             FROM identities",
        )?;
        let rows = stmt.query_map([], |r| {
            let kind: String = r.get(2)?;
            Ok(IdentityRecord {
                id: r.get(0)?,
                name: self.unseal(r.get(1)?),
                kind: IdentityKind::parse(&kind),
                username: self.unseal_opt(r.get(3)?),
                public_key: r.get(4)?,
                sealed: r.get(5)?,
            })
        })?;
        let mut identities: Vec<IdentityRecord> = rows.collect::<rusqlite::Result<_>>()?;
        identities.sort_by_key(|i| i.name.to_lowercase());
        Ok(identities)
    }

    pub fn save_identity(&self, identity: &mut IdentityRecord) -> Result<()> {
        if identity.id == 0 {
            self.conn.execute(
                "INSERT INTO identities (name, kind, username, public_key, sealed)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    self.seal(&identity.name),
                    identity.kind.as_str(),
                    self.seal_opt(&identity.username),
                    identity.public_key,
                    identity.sealed
                ],
            )?;
            identity.id = self.conn.last_insert_rowid();
        } else {
            self.conn.execute(
                "UPDATE identities SET name = ?1, kind = ?2, username = ?3, public_key = ?4,
                 sealed = ?5 WHERE id = ?6",
                params![
                    self.seal(&identity.name),
                    identity.kind.as_str(),
                    self.seal_opt(&identity.username),
                    identity.public_key,
                    identity.sealed,
                    identity.id
                ],
            )?;
        }
        Ok(())
    }

    pub fn delete_identity(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM identities WHERE id = ?1", params![id])?;
        Ok(())
    }

    // Vault meta

    pub fn vault_meta(&self) -> Result<Option<VaultMeta>> {
        Ok(self
            .conn
            .query_row(
                "SELECT salt, check_value FROM vault_meta WHERE id = 1",
                [],
                |r| {
                    Ok(VaultMeta {
                        salt: r.get(0)?,
                        check: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn set_vault_meta(&self, meta: &VaultMeta) -> Result<()> {
        self.conn.execute(
            "INSERT INTO vault_meta (id, salt, check_value) VALUES (1, ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET salt = excluded.salt,
                                           check_value = excluded.check_value",
            params![meta.salt, meta.check],
        )?;
        Ok(())
    }

    // Known hosts

    pub fn known_host(&self, host: &str, port: u16) -> Result<Option<KnownHost>> {
        Ok(self
            .known_rows()?
            .into_iter()
            .map(|(_, k)| k)
            .find(|k| k.host == host && k.port == port))
    }

    pub fn known_hosts(&self) -> Result<Vec<KnownHost>> {
        let mut known: Vec<KnownHost> = self.known_rows()?.into_iter().map(|(_, k)| k).collect();
        known.sort_by(|a, b| a.host.cmp(&b.host).then(a.port.cmp(&b.port)));
        Ok(known)
    }

    /// Every known host with its row id, the host opened.
    fn known_rows(&self) -> Result<Vec<(i64, KnownHost)>> {
        let mut stmt = self.conn.prepare(
            "SELECT rowid, host, port, key_type, fingerprint, first_seen FROM known_hosts",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                KnownHost {
                    host: self.unseal(r.get(1)?),
                    port: r.get(2)?,
                    key_type: r.get(3)?,
                    fingerprint: r.get(4)?,
                    first_seen: r.get(5)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Records or replaces the key a host presented.
    pub fn save_known_host(&self, known: &KnownHost) -> Result<()> {
        self.delete_known_host(&known.host, known.port)?;
        self.conn.execute(
            "INSERT INTO known_hosts (host, port, key_type, fingerprint, first_seen)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                self.seal(&known.host),
                known.port,
                known.key_type,
                known.fingerprint,
                known.first_seen
            ],
        )?;
        Ok(())
    }

    pub fn delete_known_host(&self, host: &str, port: u16) -> Result<()> {
        for (rowid, known) in self.known_rows()? {
            if known.host == host && known.port == port {
                self.conn
                    .execute("DELETE FROM known_hosts WHERE rowid = ?1", params![rowid])?;
            }
        }
        Ok(())
    }
}

impl Store {
    // Port forwarding rules

    pub fn forward_rules(&self) -> Result<Vec<ForwardRule>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, host_id, kind, bind_address, bind_port, target_host, target_port,
                    autostart, label
             FROM forward_rules ORDER BY host_id, bind_port",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ForwardRule {
                id: r.get(0)?,
                host_id: r.get(1)?,
                kind: ForwardKind::parse(&r.get::<_, String>(2)?),
                bind_address: self.unseal(r.get(3)?),
                bind_port: r.get(4)?,
                target_host: self.unseal(r.get(5)?),
                target_port: r.get(6)?,
                autostart: r.get(7)?,
                label: self.unseal(r.get(8)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn forward_rule(&self, id: i64) -> Result<Option<ForwardRule>> {
        Ok(self.forward_rules()?.into_iter().find(|r| r.id == id))
    }

    /// Inserts when `rule.id` is 0 and writes the new id back.
    pub fn save_forward_rule(&self, rule: &mut ForwardRule) -> Result<()> {
        if rule.id == 0 {
            self.conn.execute(
                "INSERT INTO forward_rules (host_id, kind, bind_address, bind_port, target_host,
                                            target_port, autostart, label)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    rule.host_id,
                    rule.kind.as_str(),
                    self.seal(&rule.bind_address),
                    rule.bind_port,
                    self.seal(&rule.target_host),
                    rule.target_port,
                    rule.autostart,
                    self.seal(&rule.label)
                ],
            )?;
            rule.id = self.conn.last_insert_rowid();
        } else {
            self.conn.execute(
                "UPDATE forward_rules SET host_id = ?1, kind = ?2, bind_address = ?3,
                 bind_port = ?4, target_host = ?5, target_port = ?6, autostart = ?7, label = ?8
                 WHERE id = ?9",
                params![
                    rule.host_id,
                    rule.kind.as_str(),
                    self.seal(&rule.bind_address),
                    rule.bind_port,
                    self.seal(&rule.target_host),
                    rule.target_port,
                    rule.autostart,
                    self.seal(&rule.label),
                    rule.id
                ],
            )?;
        }
        Ok(())
    }

    pub fn delete_forward_rule(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM forward_rules WHERE id = ?1", params![id])?;
        Ok(())
    }
}

impl Store {
    // Snippets

    pub fn snippets(&self) -> Result<Vec<Snippet>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, body, tags, package FROM snippets ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Snippet {
                id: r.get(0)?,
                name: r.get(1)?,
                body: r.get(2)?,
                tags: split_tags(&r.get::<_, String>(3)?),
                package: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn snippet(&self, id: i64) -> Result<Option<Snippet>> {
        Ok(self.snippets()?.into_iter().find(|s| s.id == id))
    }

    /// Inserts when `snippet.id` is 0 and writes the new id back.
    pub fn save_snippet(&self, snippet: &mut Snippet) -> Result<()> {
        let tags = snippet.tags.join(",");
        if snippet.id == 0 {
            self.conn.execute(
                "INSERT INTO snippets (name, body, tags, package) VALUES (?1, ?2, ?3, ?4)",
                params![snippet.name, snippet.body, tags, snippet.package],
            )?;
            snippet.id = self.conn.last_insert_rowid();
        } else {
            self.conn.execute(
                "UPDATE snippets SET name = ?1, body = ?2, tags = ?3, package = ?4 WHERE id = ?5",
                params![
                    snippet.name,
                    snippet.body,
                    tags,
                    snippet.package,
                    snippet.id
                ],
            )?;
        }
        Ok(())
    }

    /// Adds the starter snippets the first time; never again after that.
    pub fn seed_default_snippets(&self) -> Result<()> {
        const KEY: &str = "snippets.defaults";
        if self.setting(KEY)?.is_some() {
            return Ok(());
        }
        for (package, name, body) in defaults::DEFAULT_SNIPPETS {
            let mut snippet = Snippet {
                name: name.to_string(),
                body: body.to_string(),
                package: package.to_string(),
                ..Default::default()
            };
            self.save_snippet(&mut snippet)?;
        }
        self.set_setting(KEY, Some("1"))
    }

    pub fn delete_snippet(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM snippets WHERE id = ?1", params![id])?;
        Ok(())
    }

    // Settings: small key/value pairs owned by the app (theme, keybindings).

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// `None` removes the key.
    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?,
            None => self
                .conn
                .execute("DELETE FROM settings WHERE key = ?1", params![key])?,
        };
        Ok(())
    }

    /// Keys starting with `prefix`, with their values.
    pub fn settings_with_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT key, value FROM settings WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key",
        )?;
        let rows = stmt.query_map(params![prefix], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

impl Store {
    // Plugins: what is installed and each plugin's own key/value data.

    /// Whether sealed columns can be read now: the vault is open, or there
    /// is no vault and values are kept plain.
    pub fn can_read_sealed(&self) -> bool {
        self.key.borrow().is_some() || matches!(self.vault_meta(), Ok(None))
    }

    /// Whether plugins from the catalog update on their own (on when
    /// unset).
    pub fn auto_update_plugins(&self) -> bool {
        self.setting(PLUGIN_UPDATE_KEY).ok().flatten().as_deref() != Some("0")
    }

    pub fn set_auto_update_plugins(&self, on: bool) -> Result<()> {
        self.set_setting(PLUGIN_UPDATE_KEY, Some(if on { "1" } else { "0" }))
    }

    pub fn plugins(&self) -> Result<Vec<PluginRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, version, enabled, granted, wasm_hash, author_key FROM plugins ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            let granted: String = r.get(3)?;
            Ok(PluginRecord {
                id: r.get(0)?,
                version: r.get(1)?,
                enabled: r.get(2)?,
                granted: granted
                    .split(',')
                    .filter(|p| !p.is_empty())
                    .map(str::to_owned)
                    .collect(),
                wasm_hash: r.get(4)?,
                author_key: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds the plugin or replaces what is stored for its id.
    pub fn save_plugin(&self, plugin: &PluginRecord) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO plugins (id, version, enabled, granted, wasm_hash, author_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                plugin.id,
                plugin.version,
                plugin.enabled,
                plugin.granted.join(","),
                plugin.wasm_hash,
                plugin.author_key
            ],
        )?;
        Ok(())
    }

    pub fn set_plugin_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE plugins SET enabled = ?2 WHERE id = ?1",
            params![id, enabled],
        )?;
        Ok(())
    }

    /// Forgets the plugin and everything it stored.
    pub fn remove_plugin(&self, id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute("DELETE FROM plugin_kv WHERE plugin_id = ?1", params![id])?;
        tx.execute(
            "DELETE FROM plugin_host_grants WHERE plugin_id = ?1",
            params![id],
        )?;
        tx.execute(
            "DELETE FROM plugin_net_grants WHERE plugin_id = ?1",
            params![id],
        )?;
        // Its hosts and groups stay, as ordinary ones.
        tx.execute("DELETE FROM plugin_hosts WHERE plugin_id = ?1", params![id])?;
        tx.execute(
            "DELETE FROM plugin_groups WHERE plugin_id = ?1",
            params![id],
        )?;
        // Its snippets stay, as the user's own.
        tx.execute(
            "DELETE FROM plugin_snippets WHERE plugin_id = ?1",
            params![id],
        )?;
        tx.execute("DELETE FROM plugins WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// The ids of the snippets the plugin made.
    pub fn plugin_snippets(&self, plugin_id: &str) -> Result<HashSet<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT snippet_id FROM plugin_snippets WHERE plugin_id = ?1")?;
        let rows = stmt.query_map(params![plugin_id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Adds a snippet and remembers that the plugin made it.
    pub fn add_plugin_snippet(&self, plugin_id: &str, snippet: &mut Snippet) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        snippet.id = 0;
        self.save_snippet(snippet)?;
        tx.execute(
            "INSERT INTO plugin_snippets (plugin_id, snippet_id) VALUES (?1, ?2)",
            params![plugin_id, snippet.id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Hosts the plugin may use `capability` on ("Allow always"), such as
    /// "remote.exec" or "terminal.read", by id, ascending.
    pub fn host_grants(&self, plugin_id: &str, capability: &str) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT host_id FROM plugin_host_grants WHERE plugin_id = ?1 AND capability = ?2
             ORDER BY host_id",
        )?;
        let rows = stmt.query_map(params![plugin_id, capability], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn grant_host(&self, plugin_id: &str, host_id: i64, capability: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO plugin_host_grants (plugin_id, host_id, capability)
             VALUES (?1, ?2, ?3)",
            params![plugin_id, host_id, capability],
        )?;
        Ok(())
    }

    pub fn revoke_host(&self, plugin_id: &str, host_id: i64, capability: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM plugin_host_grants
             WHERE plugin_id = ?1 AND host_id = ?2 AND capability = ?3",
            params![plugin_id, host_id, capability],
        )?;
        Ok(())
    }

    /// Servers the user allowed the plugin to reach, by address. The
    /// address is sealed, so it reads as [`LOCKED`] while the vault is.
    pub fn net_grants(&self, plugin_id: &str) -> Result<Vec<NetGrant>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, origin, pin FROM plugin_net_grants WHERE plugin_id = ?1")?;
        let rows = stmt.query_map(params![plugin_id], |r| {
            Ok(NetGrant {
                id: r.get(0)?,
                origin: r.get(1)?,
                pin: r.get(2)?,
            })
        })?;
        let mut grants: Vec<NetGrant> = rows
            .map(|row| {
                row.map(|g| NetGrant {
                    origin: self.unseal(g.origin),
                    ..g
                })
            })
            .collect::<rusqlite::Result<_>>()?;
        grants.sort_by(|a, b| a.origin.cmp(&b.origin));
        Ok(grants)
    }

    /// Allows the plugin to reach `origin` while it keeps the key `pin`,
    /// replacing an earlier pin for it.
    pub fn grant_net(&self, plugin_id: &str, origin: &str, pin: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        // Sealed values differ each time, so the old row is found by
        // reading it back.
        for old in self.net_grants(plugin_id)? {
            if old.origin == origin {
                tx.execute(
                    "DELETE FROM plugin_net_grants WHERE id = ?1",
                    params![old.id],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO plugin_net_grants (plugin_id, origin, pin) VALUES (?1, ?2, ?3)",
            params![plugin_id, self.seal(origin), pin],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn revoke_net(&self, plugin_id: &str, id: i64) -> Result<()> {
        self.conn.execute(
            "DELETE FROM plugin_net_grants WHERE plugin_id = ?1 AND id = ?2",
            params![plugin_id, id],
        )?;
        Ok(())
    }

    /// Makes the plugin's group `group` hold exactly `hosts`: adds hosts for
    /// new keys, updates the label, address, port, username and tags of
    /// hosts it made, and deletes those whose key is gone. Hosts the user
    /// made, or moved out of the group, are never touched, and neither are
    /// the settings a user may change on a synced host (identity, color,
    /// snippet and the rest). New hosts get `jump_host` as their jump host.
    pub fn sync_plugin_hosts(
        &self,
        plugin_id: &str,
        group: &str,
        jump_host: Option<i64>,
        hosts: &[SyncedHost],
    ) -> Result<SyncCounts> {
        if !self.can_read_sealed() {
            anyhow::bail!("the vault is locked");
        }
        let tx = self.conn.unchecked_transaction()?;
        let group_id = match self.plugin_group(plugin_id, group)? {
            Some(id) => id,
            None => {
                let mut new = Group {
                    name: group.to_string(),
                    ..Group::default()
                };
                self.save_group(&mut new)?;
                self.conn.execute(
                    "INSERT INTO plugin_groups (plugin_id, name, group_id) VALUES (?1, ?2, ?3)",
                    params![plugin_id, self.seal(group), new.id],
                )?;
                new.id
            }
        };
        // Rows whose host left the group are no longer the plugin's.
        self.conn.execute(
            "DELETE FROM plugin_hosts WHERE plugin_id = ?1 AND group_id = ?2
             AND host_id NOT IN (SELECT id FROM hosts WHERE group_id = ?2)",
            params![plugin_id, group_id],
        )?;
        let owned: Vec<(i64, String, i64)> = {
            let mut stmt = self.conn.prepare(
                "SELECT rowid, entry_key, host_id FROM plugin_hosts
                 WHERE plugin_id = ?1 AND group_id = ?2",
            )?;
            let rows = stmt.query_map(params![plugin_id, group_id], |r| {
                Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .map(|(rowid, key, host)| (rowid, self.unseal(key), host))
                .collect()
        };
        let all: std::collections::HashMap<i64, Host> =
            self.hosts()?.into_iter().map(|h| (h.id, h)).collect();
        let mut counts = SyncCounts::default();
        for entry in hosts {
            let existing = owned
                .iter()
                .find(|(_, key, _)| *key == entry.key)
                .and_then(|(_, _, host)| all.get(host).cloned());
            match existing {
                Some(mut host) => {
                    let before = host.clone();
                    host.label = entry.label.clone();
                    host.address = entry.address.clone();
                    host.port = entry.port;
                    host.username = entry.username.clone();
                    host.tags = entry.tags.clone();
                    if host != before {
                        self.save_host(&mut host)?;
                        counts.updated += 1;
                    }
                }
                None => {
                    let mut host = Host {
                        label: entry.label.clone(),
                        address: entry.address.clone(),
                        port: entry.port,
                        username: entry.username.clone(),
                        tags: entry.tags.clone(),
                        group_id: Some(group_id),
                        jump_host_id: jump_host,
                        ..Host::default()
                    };
                    self.save_host(&mut host)?;
                    self.conn.execute(
                        "INSERT INTO plugin_hosts (plugin_id, group_id, entry_key, host_id)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![plugin_id, group_id, self.seal(&entry.key), host.id],
                    )?;
                    counts.added += 1;
                }
            }
        }
        for (rowid, key, host) in &owned {
            if !hosts.iter().any(|e| e.key == *key) {
                self.delete_host(*host)?;
                self.conn
                    .execute("DELETE FROM plugin_hosts WHERE rowid = ?1", params![rowid])?;
                counts.removed += 1;
            }
        }
        tx.commit()?;
        Ok(counts)
    }

    /// The group the plugin made under `name`, if it still exists.
    fn plugin_group(&self, plugin_id: &str, name: &str) -> Result<Option<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name, group_id FROM plugin_groups WHERE plugin_id = ?1")?;
        let rows = stmt.query_map(params![plugin_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (sealed, group_id) = row?;
            if self.unseal(sealed) == name {
                return Ok(Some(group_id));
            }
        }
        Ok(None)
    }

    /// The plugin's stored keys and values, opened.
    pub fn plugin_kv(&self, id: &str) -> Result<Vec<(String, String)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT key, value FROM plugin_kv WHERE plugin_id = ?1 ORDER BY key")?;
        let rows = stmt.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let rows: Vec<(String, String)> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(rows
            .into_iter()
            .map(|(key, value)| (key, self.unseal(value)))
            .collect())
    }

    /// `None` removes the key.
    pub fn set_plugin_kv(&self, id: &str, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.conn.execute(
                "INSERT INTO plugin_kv (plugin_id, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(plugin_id, key) DO UPDATE SET value = excluded.value",
                params![id, key, self.seal(value)],
            )?,
            None => self.conn.execute(
                "DELETE FROM plugin_kv WHERE plugin_id = ?1 AND key = ?2",
                params![id, key],
            )?,
        };
        Ok(())
    }
}

impl Store {
    // History: one row per session or connection attempt, newest kept.

    /// How many history rows are kept.
    const HISTORY_LIMIT: i64 = 500;

    pub fn add_history(&self, entry: &HistoryEntry) -> Result<()> {
        self.conn.execute(
            "INSERT INTO history (at, kind, host_id, label, target, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                entry.at,
                entry.kind,
                entry.host_id,
                self.seal(&entry.label),
                self.seal(&entry.target),
                self.seal_opt(&entry.error)
            ],
        )?;
        self.conn.execute(
            "DELETE FROM history WHERE id NOT IN
             (SELECT id FROM history ORDER BY id DESC LIMIT ?1)",
            params![Self::HISTORY_LIMIT],
        )?;
        Ok(())
    }

    /// Newest first.
    pub fn history(&self) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, at, kind, host_id, label, target, error FROM history ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: r.get(2)?,
                host_id: r.get(3)?,
                label: self.unseal(r.get(4)?),
                target: self.unseal(r.get(5)?),
                error: self.unseal_opt(r.get(6)?),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
        Ok(())
    }
}

/// `NAME=value` per line.
fn split_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.to_string()))
        .filter(|(k, _)| !k.is_empty())
        .collect()
}

fn join_env(env: &[(String, String)]) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn split_tags(tags: &str) -> Vec<String> {
    tags.split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// `HEXA_DATA_DIR` overrides the folder, for trying things without
/// touching the real data.
fn default_path() -> Result<PathBuf> {
    Ok(data_dir()?.join("hexa.db"))
}

/// The folder Hexa keeps its data in: `HEXA_DATA_DIR` when set, otherwise
/// `Hexa` in the user's data directory.
pub fn data_dir() -> Result<PathBuf> {
    match std::env::var_os("HEXA_DATA_DIR") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => Ok(dirs::data_dir()
            .context("no data directory for this user")?
            .join("Hexa")),
    }
}

/// The app was called Lintas before: on the first start as Hexa, copy its
/// database over so nothing is lost. The old folder is left as it was.
fn adopt_legacy_data(path: &Path) {
    if std::env::var_os("HEXA_DATA_DIR").is_some() || path.exists() {
        return;
    }
    let Some(old_dir) = dirs::data_dir().map(|d| d.join("Lintas")) else {
        return;
    };
    if !old_dir.join("lintas.db").exists() {
        return;
    }
    let Some(new_dir) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(new_dir).is_err() {
        return;
    }
    for suffix in ["", "-wal", "-shm"] {
        let from = old_dir.join(format!("lintas.db{suffix}"));
        if from.exists() {
            let _ = std::fs::copy(&from, new_dir.join(format!("hexa.db{suffix}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str) -> PluginRecord {
        PluginRecord {
            id: id.into(),
            version: "1.0.0".into(),
            enabled: true,
            granted: vec!["commands".into(), "decorations".into()],
            wasm_hash: "abc".into(),
            author_key: Some("key=".into()),
        }
    }

    #[test]
    fn plugin_records_round_trip() {
        let store = Store::open_in_memory().unwrap();
        store.save_plugin(&record("a")).unwrap();
        assert_eq!(store.plugins().unwrap(), vec![record("a")]);

        store.set_plugin_enabled("a", false).unwrap();
        assert!(!store.plugins().unwrap()[0].enabled);

        store.set_plugin_kv("a", "k", Some("v")).unwrap();
        store.remove_plugin("a").unwrap();
        assert!(store.plugins().unwrap().is_empty());
        assert!(store.plugin_kv("a").unwrap().is_empty());
    }

    #[test]
    fn host_grants_round_trip_and_removed_with_plugin() {
        let store = Store::open_in_memory().unwrap();
        store.save_plugin(&record("a")).unwrap();
        store.grant_host("a", 7, "remote.exec").unwrap();
        store.grant_host("a", 3, "remote.exec").unwrap();
        store.grant_host("a", 7, "remote.exec").unwrap();
        assert_eq!(store.host_grants("a", "remote.exec").unwrap(), vec![3, 7]);
        store.revoke_host("a", 3, "remote.exec").unwrap();
        assert_eq!(store.host_grants("a", "remote.exec").unwrap(), vec![7]);
        store.remove_plugin("a").unwrap();
        assert!(store.host_grants("a", "remote.exec").unwrap().is_empty());
    }

    #[test]
    fn net_grants_pin_a_key_per_server_and_go_with_the_plugin() {
        let store = Store::open_in_memory().unwrap();
        store.set_field_key([5; 32]).unwrap();
        store.save_plugin(&record("a")).unwrap();
        store
            .grant_net("a", "192.168.1.10:8006", "sha256//old=")
            .unwrap();
        store.grant_net("a", "pve.lan:443", "sha256//b=").unwrap();
        // Allowing a server again replaces its pin.
        store
            .grant_net("a", "192.168.1.10:8006", "sha256//new=")
            .unwrap();
        let grants = store.net_grants("a").unwrap();
        let pairs: Vec<(&str, &str)> = grants
            .iter()
            .map(|g| (g.origin.as_str(), g.pin.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("192.168.1.10:8006", "sha256//new="),
                ("pve.lan:443", "sha256//b=")
            ]
        );
        assert!(store.net_grants("b").unwrap().is_empty());
        // The server's address is sealed.
        let raw: String = store
            .conn
            .query_row(
                "SELECT origin FROM plugin_net_grants WHERE pin = 'sha256//b='",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(raw, "pve.lan:443");
        store.revoke_net("a", grants[1].id).unwrap();
        assert_eq!(store.net_grants("a").unwrap().len(), 1);
        store.remove_plugin("a").unwrap();
        assert!(store.net_grants("a").unwrap().is_empty());
    }

    #[test]
    fn grants_are_per_capability() {
        let store = Store::open_in_memory().unwrap();
        store.grant_host("a", 5, "remote.exec").unwrap();
        assert!(store.host_grants("a", "terminal.read").unwrap().is_empty());
        store.grant_host("a", 5, "terminal.read").unwrap();
        store.revoke_host("a", 5, "remote.exec").unwrap();
        assert!(store.host_grants("a", "remote.exec").unwrap().is_empty());
        assert_eq!(store.host_grants("a", "terminal.read").unwrap(), vec![5]);
    }

    #[test]
    fn migration_keeps_existing_grants() {
        let conn = Connection::open_in_memory().unwrap();
        let old = MIGRATIONS
            .iter()
            .position(|m| m.contains("CREATE TABLE plugin_host_grants"))
            .unwrap();
        for (ix, sql) in MIGRATIONS.iter().enumerate().take(old + 1) {
            conn.execute_batch(&format!(
                "BEGIN; {sql}; PRAGMA user_version = {}; COMMIT;",
                ix + 1
            ))
            .unwrap();
        }
        conn.execute(
            "INSERT INTO plugin_host_grants (plugin_id, host_id) VALUES ('a', 9)",
            [],
        )
        .unwrap();
        let store = Store::init(conn).unwrap();
        assert_eq!(store.host_grants("a", "remote.exec").unwrap(), vec![9]);
        assert!(store.host_grants("a", "terminal.read").unwrap().is_empty());
    }

    fn synced(key: &str, address: &str) -> SyncedHost {
        SyncedHost {
            key: key.into(),
            label: format!("vm-{key}"),
            address: address.into(),
            port: 22,
            username: None,
            tags: vec!["proxmox".into()],
        }
    }

    fn group_hosts(store: &Store, group: &str) -> Vec<Host> {
        let group = store
            .groups()
            .unwrap()
            .into_iter()
            .find(|g| g.name == group)
            .unwrap();
        let mut hosts: Vec<Host> = store
            .hosts()
            .unwrap()
            .into_iter()
            .filter(|h| h.group_id == Some(group.id))
            .collect();
        hosts.sort_by(|a, b| a.label.cmp(&b.label));
        hosts
    }

    #[test]
    fn sync_adds_updates_removes() {
        let store = Store::open_in_memory().unwrap();
        let mut node = Host {
            label: "pve".into(),
            address: "10.0.0.2".into(),
            ..Host::default()
        };
        store.save_host(&mut node).unwrap();
        let three = [
            synced("1", "10.0.1.1"),
            synced("2", "10.0.1.2"),
            synced("3", "10.0.1.3"),
        ];
        let counts = store
            .sync_plugin_hosts("px", "Proxmox: pve", Some(node.id), &three)
            .unwrap();
        assert_eq!(
            counts,
            SyncCounts {
                added: 3,
                updated: 0,
                removed: 0
            }
        );
        let hosts = group_hosts(&store, "Proxmox: pve");
        assert_eq!(hosts.len(), 3);
        assert!(hosts.iter().all(|h| h.jump_host_id == Some(node.id)));
        assert_eq!(hosts[0].tags, vec!["proxmox".to_string()]);

        let two = [synced("1", "10.0.1.1"), synced("2", "10.0.9.9")];
        let counts = store
            .sync_plugin_hosts("px", "Proxmox: pve", Some(node.id), &two)
            .unwrap();
        assert_eq!(
            counts,
            SyncCounts {
                added: 0,
                updated: 1,
                removed: 1
            }
        );
        let hosts = group_hosts(&store, "Proxmox: pve");
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[1].address, "10.0.9.9");
    }

    #[test]
    fn sync_keeps_user_edits() {
        let store = Store::open_in_memory().unwrap();
        store
            .sync_plugin_hosts("px", "Lab", None, &[synced("1", "10.0.1.1")])
            .unwrap();
        let mut identity = IdentityRecord {
            id: 0,
            name: "me".into(),
            kind: IdentityKind::Password,
            username: None,
            public_key: None,
            sealed: Vec::new(),
        };
        store.save_identity(&mut identity).unwrap();
        let mut snippet = Snippet {
            name: "hi".into(),
            body: "echo hi".into(),
            ..Snippet::default()
        };
        store.save_snippet(&mut snippet).unwrap();
        let mut host = group_hosts(&store, "Lab").remove(0);
        host.identity_id = Some(identity.id);
        host.color = "red".into();
        host.startup_snippet_id = Some(snippet.id);
        store.save_host(&mut host).unwrap();
        let mut renamed = synced("1", "10.0.1.1");
        renamed.label = "renamed".into();
        let counts = store
            .sync_plugin_hosts("px", "Lab", None, &[renamed])
            .unwrap();
        assert_eq!(counts.updated, 1);
        let host = group_hosts(&store, "Lab").remove(0);
        assert_eq!(host.label, "renamed");
        assert_eq!(host.identity_id, Some(identity.id));
        assert_eq!(host.color, "red");
        assert_eq!(host.startup_snippet_id, Some(snippet.id));
    }

    #[test]
    fn unchanged_sync_counts_nothing() {
        let store = Store::open_in_memory().unwrap();
        let one = [synced("1", "10.0.1.1")];
        store.sync_plugin_hosts("px", "Lab", None, &one).unwrap();
        let counts = store.sync_plugin_hosts("px", "Lab", None, &one).unwrap();
        assert_eq!(counts, SyncCounts::default());
    }

    #[test]
    fn sync_removes_only_own_hosts() {
        let store = Store::open_in_memory().unwrap();
        store
            .sync_plugin_hosts(
                "px",
                "Lab",
                None,
                &[synced("1", "10.0.1.1"), synced("2", "10.0.1.2")],
            )
            .unwrap();
        let group = group_hosts(&store, "Lab")[0].group_id;
        let mut manual = Host {
            label: "manual".into(),
            address: "10.0.2.1".into(),
            group_id: group,
            ..Host::default()
        };
        store.save_host(&mut manual).unwrap();
        // The user moves one synced host out of the group: no longer owned.
        let mut moved = group_hosts(&store, "Lab")
            .into_iter()
            .find(|h| h.label == "vm-2")
            .unwrap();
        moved.group_id = None;
        store.save_host(&mut moved).unwrap();

        let counts = store.sync_plugin_hosts("px", "Lab", None, &[]).unwrap();
        assert_eq!(
            counts,
            SyncCounts {
                added: 0,
                updated: 0,
                removed: 1
            }
        );
        let labels: Vec<String> = store
            .hosts()
            .unwrap()
            .into_iter()
            .map(|h| h.label)
            .collect();
        assert!(labels.contains(&"manual".to_string()), "{labels:?}");
        assert!(labels.contains(&"vm-2".to_string()), "{labels:?}");
        assert!(!labels.contains(&"vm-1".to_string()), "{labels:?}");
    }

    #[test]
    fn sync_needs_unlocked_vault() {
        let store = Store::open_in_memory().unwrap();
        store
            .set_vault_meta(&VaultMeta {
                salt: vec![1],
                check: vec![2],
            })
            .unwrap();
        let err = store
            .sync_plugin_hosts("px", "Lab", None, &[synced("1", "10.0.1.1")])
            .unwrap_err();
        assert!(err.to_string().contains("the vault is locked"), "{err}");
        assert!(store.hosts().unwrap().is_empty());
        assert!(store.groups().unwrap().is_empty());
    }

    #[test]
    fn sync_names_are_sealed_and_plugin_removal_keeps_hosts() {
        let store = Store::open_in_memory().unwrap();
        store.set_field_key([7; 32]).unwrap();
        store.save_plugin(&record("px")).unwrap();
        store
            .sync_plugin_hosts("px", "Lab", None, &[synced("pve1/qemu/101", "10.0.1.1")])
            .unwrap();
        let raw: String = store
            .conn
            .query_row("SELECT entry_key FROM plugin_hosts", [], |r| r.get(0))
            .unwrap();
        assert!(raw.starts_with("enc1:"), "{raw}");
        let raw: String = store
            .conn
            .query_row("SELECT name FROM plugin_groups", [], |r| r.get(0))
            .unwrap();
        assert!(raw.starts_with("enc1:"), "{raw}");
        // Matching still works through the seal.
        let counts = store
            .sync_plugin_hosts("px", "Lab", None, &[synced("pve1/qemu/101", "10.0.1.1")])
            .unwrap();
        assert_eq!(counts, SyncCounts::default());

        store.remove_plugin("px").unwrap();
        let rows: i64 = store
            .conn
            .query_row("SELECT count(*) FROM plugin_hosts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0);
        assert_eq!(store.hosts().unwrap().len(), 1);
        assert_eq!(store.groups().unwrap().len(), 1);
    }

    #[test]
    fn plugin_kv_is_sealed_with_vault_key() {
        let store = Store::open_in_memory().unwrap();
        store.set_field_key([7; 32]).unwrap();
        store.set_plugin_kv("a", "k", Some("v")).unwrap();
        let raw: String = store
            .conn
            .query_row("SELECT value FROM plugin_kv", [], |r| r.get(0))
            .unwrap();
        assert!(raw.starts_with("enc1:"), "{raw}");
        assert_eq!(
            store.plugin_kv("a").unwrap(),
            vec![("k".to_string(), "v".to_string())]
        );
        store.set_plugin_kv("a", "k", None).unwrap();
        assert!(store.plugin_kv("a").unwrap().is_empty());
    }

    #[test]
    fn can_read_sealed_follows_vault() {
        let store = Store::open_in_memory().unwrap();
        assert!(store.can_read_sealed());
        store
            .set_vault_meta(&VaultMeta {
                salt: vec![1],
                check: vec![2],
            })
            .unwrap();
        assert!(!store.can_read_sealed());
        store.set_field_key([7; 32]).unwrap();
        assert!(store.can_read_sealed());
    }

    #[test]
    fn host_details_are_sealed_once_the_key_is_given() {
        let store = Store::open_in_memory().unwrap();
        let mut host = Host {
            label: "Oracle 24GB".into(),
            address: "10.1.2.3".into(),
            username: Some("root".into()),
            ..Host::default()
        };
        store.save_host(&mut host).unwrap();
        let known = KnownHost {
            host: "10.1.2.3".into(),
            port: 22,
            key_type: "ed25519".into(),
            fingerprint: "SHA256:x".into(),
            first_seen: 1,
        };
        store.save_known_host(&known).unwrap();

        store.set_field_key([5; 32]).unwrap();
        let raw: (String, String, String) = store
            .conn
            .query_row("SELECT label, address, username FROM hosts", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        for column in [&raw.0, &raw.1, &raw.2] {
            assert!(column.starts_with("enc1:"), "{column}");
        }
        let raw_known: String = store
            .conn
            .query_row("SELECT host FROM known_hosts", [], |r| r.get(0))
            .unwrap();
        assert!(!raw_known.contains("10.1.2.3"));

        let read = store.host(host.id).unwrap().unwrap();
        assert_eq!(
            (
                read.label.as_str(),
                read.address.as_str(),
                read.username.as_deref()
            ),
            ("Oracle 24GB", "10.1.2.3", Some("root"))
        );
        assert_eq!(
            store
                .known_host("10.1.2.3", 22)
                .unwrap()
                .unwrap()
                .fingerprint,
            "SHA256:x"
        );
        store
            .save_known_host(&KnownHost {
                fingerprint: "SHA256:y".into(),
                ..known
            })
            .unwrap();
        assert_eq!(store.known_hosts().unwrap().len(), 1);
        store.delete_known_host("10.1.2.3", 22).unwrap();
        assert!(store.known_hosts().unwrap().is_empty());

        // Without the key the values stay hidden.
        *store.key.borrow_mut() = None;
        assert_eq!(store.host(host.id).unwrap().unwrap().address, LOCKED);
    }

    #[test]
    fn a_snapshot_restores_over_the_live_file() {
        let path = scratch_path("test");
        let store = Store::open(&path).unwrap();
        store.set_setting("x", Some("1")).unwrap();
        let snapshot = store.snapshot().unwrap();
        store.set_setting("x", Some("2")).unwrap();
        store.restore_from(&snapshot).unwrap();
        assert_eq!(store.setting("x").unwrap().as_deref(), Some("1"));
        assert!(store.restore_from(b"not a database").is_err());
        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    fn host(label: &str) -> Host {
        Host {
            label: label.into(),
            address: "10.0.0.1".into(),
            port: 22,
            ..Default::default()
        }
    }

    #[test]
    fn history_is_newest_first_and_clears() {
        let store = Store::open_in_memory().unwrap();
        store
            .add_history(&HistoryEntry::now(
                "ssh",
                Some(3),
                "prod",
                "root@prod",
                None,
            ))
            .unwrap();
        store
            .add_history(&HistoryEntry::now(
                "ssh",
                Some(0),
                "x",
                "a@x",
                Some("refused".into()),
            ))
            .unwrap();
        let rows = store.history().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label, "x");
        assert_eq!(rows[0].host_id, None);
        assert_eq!(rows[0].error.as_deref(), Some("refused"));
        assert_eq!(rows[1].host_id, Some(3));
        store.clear_history().unwrap();
        assert!(store.history().unwrap().is_empty());
    }

    #[test]
    fn host_round_trip_and_update() {
        let store = Store::open_in_memory().unwrap();
        let mut h = host("prod-api");
        h.tags = vec!["prod".into(), "api".into()];
        store.save_host(&mut h).unwrap();
        assert_ne!(h.id, 0);

        h.port = 2222;
        store.save_host(&mut h).unwrap();
        let hosts = store.hosts().unwrap();
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].port, 2222);
        assert_eq!(hosts[0].tags, vec!["prod", "api"]);

        store.delete_host(h.id).unwrap();
        assert!(store.hosts().unwrap().is_empty());
    }

    #[test]
    fn host_inherits_login_from_nearest_group() {
        let store = Store::open_in_memory().unwrap();
        let mut parent = Group {
            name: "prod".into(),
            default_username: Some("deploy".into()),
            ..Default::default()
        };
        store.save_group(&mut parent).unwrap();
        let mut child = Group {
            name: "api".into(),
            parent_id: Some(parent.id),
            ..Default::default()
        };
        store.save_group(&mut child).unwrap();

        let mut h = host("api-1");
        h.group_id = Some(child.id);
        assert_eq!(
            store.effective_login(&h).unwrap(),
            (Some("deploy".into()), None)
        );

        h.username = Some("root".into());
        assert_eq!(
            store.effective_login(&h).unwrap().0.as_deref(),
            Some("root")
        );
    }

    #[test]
    fn deleting_a_group_keeps_its_hosts() {
        let store = Store::open_in_memory().unwrap();
        let mut g = Group {
            name: "staging".into(),
            ..Default::default()
        };
        store.save_group(&mut g).unwrap();
        let mut h = host("stg-1");
        h.group_id = Some(g.id);
        store.save_host(&mut h).unwrap();

        store.delete_group(g.id).unwrap();
        let hosts = store.hosts().unwrap();
        assert_eq!(hosts.len(), 1);
        assert_eq!(hosts[0].group_id, None);
    }

    #[test]
    fn known_host_is_replaced_not_duplicated() {
        let store = Store::open_in_memory().unwrap();
        let mut k = KnownHost {
            host: "10.0.1.12".into(),
            port: 22,
            key_type: "ssh-ed25519".into(),
            fingerprint: "SHA256:aaa".into(),
            first_seen: 1,
        };
        store.save_known_host(&k).unwrap();
        k.fingerprint = "SHA256:bbb".into();
        store.save_known_host(&k).unwrap();
        let all = store.known_hosts().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].fingerprint, "SHA256:bbb");
    }

    #[test]
    fn forward_rules_round_trip_and_follow_their_host() {
        let store = Store::open_in_memory().unwrap();
        let mut h = host("db");
        store.save_host(&mut h).unwrap();
        let mut rule = ForwardRule {
            host_id: h.id,
            kind: ForwardKind::Local,
            bind_address: "127.0.0.1".into(),
            bind_port: 5433,
            target_host: "localhost".into(),
            target_port: 5432,
            autostart: true,
            ..Default::default()
        };
        store.save_forward_rule(&mut rule).unwrap();
        assert_ne!(rule.id, 0);
        rule.kind = ForwardKind::Dynamic;
        rule.bind_port = 1080;
        store.save_forward_rule(&mut rule).unwrap();
        assert_eq!(store.forward_rules().unwrap(), vec![rule.clone()]);

        store.delete_host(h.id).unwrap();
        assert!(
            store.forward_rules().unwrap().is_empty(),
            "rules go with the host"
        );
    }

    #[test]
    fn snippets_and_settings_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let mut snippet = Snippet {
            name: "Disk".into(),
            body: "df -h {{path}}".into(),
            tags: vec!["ops".into()],
            ..Default::default()
        };
        store.save_snippet(&mut snippet).unwrap();
        snippet.body = "du -sh {{path}}".into();
        store.save_snippet(&mut snippet).unwrap();
        assert_eq!(store.snippets().unwrap(), vec![snippet.clone()]);
        store.delete_snippet(snippet.id).unwrap();
        assert!(store.snippets().unwrap().is_empty());

        // Starter snippets arrive once, in packages, and stay deleted.
        store.seed_default_snippets().unwrap();
        let seeded = store.snippets().unwrap();
        assert!(seeded.len() > 10);
        assert!(seeded.iter().all(|s| !s.package.is_empty()));
        for s in &seeded {
            store.delete_snippet(s.id).unwrap();
        }
        store.seed_default_snippets().unwrap();
        assert!(store.snippets().unwrap().is_empty());

        store
            .set_setting("keys.hexa::OpenSftp", Some("ctrl-alt-s"))
            .unwrap();
        store
            .set_setting("keys.hexa::OpenSftp", Some("ctrl-shift-f"))
            .unwrap();
        store.set_setting("theme", Some("light")).unwrap();
        assert_eq!(
            store.settings_with_prefix("keys.").unwrap(),
            vec![(
                "keys.hexa::OpenSftp".to_string(),
                "ctrl-shift-f".to_string()
            )]
        );
        store.set_setting("theme", None).unwrap();
        assert_eq!(store.setting("theme").unwrap(), None);
    }

    #[test]
    fn plugin_snippets_belong_to_the_plugin_until_removed() {
        let store = Store::open_in_memory().unwrap();
        let mut snippet = Snippet {
            id: 0,
            name: "up".into(),
            body: "uptime".into(),
            tags: Vec::new(),
            package: "Test".into(),
        };
        store.add_plugin_snippet("dev.test", &mut snippet).unwrap();
        assert!(
            store
                .plugin_snippets("dev.test")
                .unwrap()
                .contains(&snippet.id)
        );
        assert!(store.plugin_snippets("dev.other").unwrap().is_empty());
        // The plugin goes; what it saved is the user's now.
        store.remove_plugin("dev.test").unwrap();
        assert!(store.plugin_snippets("dev.test").unwrap().is_empty());
        assert_eq!(store.snippets().unwrap().len(), 1);
        // A deleted snippet takes its row along.
        store.add_plugin_snippet("dev.test", &mut snippet).unwrap();
        store.delete_snippet(snippet.id).unwrap();
        assert!(store.plugin_snippets("dev.test").unwrap().is_empty());
    }

    #[test]
    fn migrations_are_idempotent_on_reopen() {
        let dir = std::env::temp_dir().join(format!("hexa-store-{}", std::process::id()));
        let path = dir.join("t.db");
        {
            let store = Store::open(&path).unwrap();
            store.save_host(&mut host("a")).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.hosts().unwrap().len(), 1);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }
}
