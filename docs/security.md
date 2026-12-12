# Security

## Vault

Passwords and private keys are sealed one by one with XChaCha20-Poly1305, using a random 256-bit vault key.

The vault key is stored on the device, sealed to your user account, so only the same account on the same computer can open it. There is no master password.

| System | Protected by |
|---|---|
| Windows | DPAPI |
| macOS | The login Keychain |
| Linux | The Secret Service (GNOME Keyring, KWallet) |

On macOS and Linux, the keychain holds a random key that seals the vault key in the database. If that keychain entry is deleted, the vault can no longer be opened on that device; restore from a backup instead.

## Host details

Columns that name or point to a server are encrypted with the vault key too:

- Hosts: name, address, username, tags, environment variables, proxy.
- Groups: name and default username.
- Identities: name and username.
- Known hosts, port forwarding addresses, and connection history.

Sealed values are stored as `enc1:` followed by the hex of the nonce and ciphertext. Port, OS, and display settings stay readable because they don't reveal the server.

If the vault can't be opened, those columns show as 🔒.

## Plugins

Plugins are WebAssembly components run in wasmtime, each in its own sandbox with a 64 MB memory cap and time limits per call. They have no file system, network, environment, or vault access; they can only call the interfaces in `crates/plugin-runtime/wit/`, and Hexa checks each call against the permissions the user approved when installing. Hexa can't verify who made a plugin and says so in the install dialog.

`remote.exec` is high-risk: a plugin with it can run any command on a server. The install dialog shows it in red, and that alone runs nothing: the first command on each server opens a dialog (allow always, allow once, deny), and only SSH sessions qualify. "Allow always" is stored per plugin, saved host and capability in `plugin_host_grants` (a plugin id, a host id and a permission name, which name no server, so nothing there is sealed), is listed on the Plugins page with a Revoke button, and is deleted with the plugin. Quick connections have no saved host, so they only get "allow once". Every command a plugin runs is written to its log with the session's label. Plugins never see credentials, and `sessions` gives only an id, a kind, the saved host's id and the tab's label, which for a quick connection is what you typed to connect.

`local.stats` shows this PC's CPU, memory, disk and network totals; it never reaches files or processes.

`terminal.read` is high-risk too: a plugin with it sees everything a session prints, secrets included. It works only on SSH and Telnet sessions, and is approved per server like `remote.exec`, with its own answer: the grant table keeps a capability column (`remote.exec` or `terminal.read`), so allowing commands on a server doesn't allow reading its terminal. Revoking it, or closing the session, stops the output at once, unsent text included.

`terminal.password` lets a plugin ask Hexa to type a session's saved login password; the password never reaches the plugin. Hexa only does it for a session the plugin watches, that logged in with a saved vault password identity (not one typed on the connection page), with the vault unlocked, and when the line under the cursor is a password prompt (it ends with `:` and mentions "password") that, if it names a user ("password for budi:"), names the one the session logged in as; ssh's `user@host's password:` prompt is always refused, so a nested ssh login never gets it. The window holding the session answers even when it isn't the active one. The password is held in `Zeroizing` memory until it is written to the session. The check has limits: after a nested `ssh` to another server as a user with the same name, that server's sudo prompt gets this session's password, and a program can print a line that looks like a prompt. The install dialog marks the permission high-risk for these reasons.

`appearance` lets a plugin set the window background and add color schemes from files it ships. It can't make the window less than 50 % solid, can't replace a scheme that already exists (so it can't restyle the one the user picked), and a scheme only carries colors. It is a normal-risk permission.

`hosts.write` lets a plugin keep a group of hosts with `hosts.sync`. It can only add, change and delete hosts in groups it made, recorded in `plugin_groups` and `plugin_hosts`; the group's name and each entry's key name servers, so `plugin_groups.name` and `plugin_hosts.entry_key` are sealed like the host details above, and a sync fails while the vault is locked. It never sets credentials: the user picks the identity on the group.

Plugins in the [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins) catalog are built and tested from source on every pull request, in a workflow with no secrets and read-only access; releases are built from the tagged source by the release workflow, not uploaded by hand.

Each plugin's stored data is kept in the `plugin_kv` table and sealed with the vault key like the host details above. While the vault is locked, plugins can't read or write it.

## Backup

A backup file holds the whole database plus the vault key, sealed with a backup password (Argon2id, then XChaCha20-Poly1305). With that password, a backup can be restored on another computer.

## Known hosts

Host keys are recorded on first connect. If a key changes, Hexa stops and asks before continuing.
