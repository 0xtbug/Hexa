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

Plugins are WebAssembly components run in wasmtime, each in its own sandbox with a 64 MB memory cap and time limits per call. They have no file system, network, environment, or vault access of their own; they can only call the interfaces in `crates/plugin/runtime/wit/`, and Hexa checks each call against the permissions the user approved when installing. Hexa can't verify who made a plugin and says so in the install dialog.

`remote.exec` is high-risk: a plugin with it can run any command on a server. The install dialog shows it in red, and that alone runs nothing: the first command on each server opens a dialog (allow always, allow once, deny), and only SSH sessions qualify. "Allow always" is stored per plugin, saved host and capability in `plugin_host_grants` (a plugin id, a host id and a permission name, which name no server, so nothing there is sealed), is listed on the Plugins page with a Revoke button, and is deleted with the plugin. Quick connections have no saved host, so they only get "allow once". Every command a plugin runs is written to its log with the session's label. Plugins never see credentials, and `sessions` gives only an id, a kind, the saved host's id and the tab's label, which for a quick connection is what you typed to connect.

`local.stats` shows this PC's CPU, memory, disk and network totals; it never reaches files or processes.

`terminal.read` is high-risk too: a plugin with it sees everything a session prints, secrets included. It works on every kind of session, and is approved per server like `remote.exec`, with its own answer: the grant table keeps a capability column (`remote.exec` or `terminal.read`), so allowing commands on a server doesn't allow reading its terminal. Revoking it, or closing the session, stops the output at once, unsent text included. Local shells and serial ports have no saved host, so `terminal.read` and `terminal.write` are asked for each session with "allow once" only, never stored; the dialog warns in red that a local shell runs commands on this PC with your rights, outside the plugin's sandbox. `terminal.password` stays limited to SSH and Telnet.

`terminal.password` lets a plugin ask Hexa to type a session's saved login password; the password never reaches the plugin. Hexa only does it for a session the plugin watches, that logged in with a saved vault password identity (not one typed on the connection page), with the vault unlocked, and when the line under the cursor is a password prompt (it ends with `:` and mentions "password") that, if it names a user ("password for budi:"), names the one the session logged in as; ssh's `user@host's password:` prompt is always refused, so a nested ssh login never gets it. The window holding the session answers even when it isn't the active one. The password is held in `Zeroizing` memory until it is written to the session. The check has limits: after a nested `ssh` to another server as a user with the same name, that server's sudo prompt gets this session's password, and a program can print a line that looks like a prompt. The install dialog marks the permission high-risk for these reasons.

`appearance` lets a plugin set the window background and add color schemes from files it ships. It can't make the window less than 50 % solid, can't replace a scheme that already exists (so it can't restyle the one the user picked), and a scheme only carries colors. It is a normal-risk permission.

`terminal.write` lets a plugin type anything into a session (SSH, Telnet, serial or a local shell), so it can run any command the logged-in user can. It is high-risk and approved per server like `terminal.read`, with its own answer (`terminal.write` in the grant table's capability column), and revoking it applies at once.

`hosts.read` gives the saved hosts' ids, labels, addresses, ports, usernames, group names and tags, never passwords, keys or identities. It fails while the vault is locked, since those columns are sealed.

`sftp.read` and `sftp.write` are high-risk: a plugin with them can read, or change, every file the logged-in user can, private keys included. Each is approved per server like `terminal.read`, with its own answer, and works on SSH sessions only. A plugin can't delete a folder that holds anything. Every call is written to the plugin's log with its path, never the contents.

`forwards` is high-risk because a running forward opens a way into the network behind a server. Starting and stopping a saved rule is approved per server; a new rule is shown in a dialog each time, saved only on Allow, and never starts on its own. `forwards.list` names internal hosts and ports without asking per server, and fails while the vault is locked.

`snippets.read` hands over every snippet, which may hold secrets the user typed into one. `snippets.write` only reaches snippets the plugin made, recorded in `plugin_snippets` (a plugin id and a snippet id). `host-selected` needs `hosts.read` and gives an id only.

`network` is high-risk: it can send anything the plugin knows, such as terminal output it read, to a server. Requests only go to the hosts named in `plugin.toml`, which the install dialog shows; Hexa checks each URL before it runs: `https://` only, no user name or password in it, a listed host (`*.example.com` matches subdomains, not the name itself), and redirects are not followed, so a listed server can't send the plugin elsewhere. They run with the system `curl` under `-q` (no `.curlrc`) and `--proto =https`, at most 4 at a time, 30 s each, 1 MB of body each way, and each is written to the plugin's log.

With `network-ask`, a plugin may also reach servers the user approves one at a time, such as a Proxmox node on the LAN; the install dialog says so. Hexa first reads the server's certificate (curl with `-k`, nothing else is sent), shows its SHA-256 fingerprint, and on Allow stores the plugin, the server's `host:port` (sealed with the vault key, in `plugin_net_grants`) and a pin of its public key. Every request to that server then runs with `--pinnedpubkey`, which curl enforces even though `-k` lets a self-signed certificate through, so a server that changes its key, or something in between pretending to be it, is refused. This is trust on first use, like SSH's `known_hosts`: the first answer is only as good as the user's check of the fingerprint. Deny lasts until the plugin restarts; approved servers are listed on the Plugins page with Revoke and removed with the plugin.

`files` gives a plugin `plugin-data/<id>` in Hexa's data folder, plain files capped at 8 MB each and 64 MB in all, deleted with the plugin. Paths are checked before use: relative, `/`-separated, no `..`, `\` or `:`. Anything else on disk goes through Hexa's open and save dialogs: the user picks the file, and the plugin only gets its name and contents (or only its name, for a save).

`secrets.request` is high-risk: on the user's Allow, the plugin gets a saved host's login name and password, and can keep it or send it anywhere `network` allows. Each request shows a dialog with the plugin's name, the host's label and the plugin's stated reason; nothing is remembered, so every request asks again. Only password identities are handed out; private keys never leave the vault. The password is held in `Zeroizing` memory on Hexa's side until it is copied into the plugin's sandbox.

`hosts.write` lets a plugin keep a group of hosts with `hosts.sync`. It can only add, change and delete hosts in groups it made, recorded in `plugin_groups` and `plugin_hosts`; the group's name and each entry's key name servers, so `plugin_groups.name` and `plugin_hosts.entry_key` are sealed like the host details above, and a sync fails while the vault is locked. It never sets credentials: the user picks the identity on the group.

Plugins in the [Hexa-plugins](https://github.com/0xtbug/Hexa-plugins) catalog are built and tested from source on every pull request, in a workflow with no secrets and read-only access; releases are built from the tagged source by the release workflow, not uploaded by hand.

The catalog is signed. The release workflow adds each package to `index.json` (its size, its SHA-256 and its `plugin.wasm`'s SHA-256) and signs the file with an Ed25519 key kept only as the `HEXA_CATALOG_KEY` secret of the Hexa-plugins repository; the public key is compiled into Hexa (`CATALOG_KEY` in `plugin-runtime`). Hexa verifies the signature with `verify_strict` before parsing the index, refuses a package whose size or hash differs, and reads the cached copy in `catalog/` only after checking it again, so a file swapped on disk or on GitHub isn't trusted. Pull-request builds never see the key. Downloads go through the system `curl` on `https` only, but the hash, not the transport, is what makes a package trusted. **Verified** means the installed `plugin.wasm` is the one the catalog built; it says nothing about plugins installed from a file that the catalog doesn't list, which install with a warning. Anyone holding the secret key could publish any plugin as verified, and a release workflow run under a compromised maintainer account would sign what it built: the key and the account are the trust root. An older release can't replace a newer one in the index.

A plugin from outside the catalog can carry an author signature: `cargo hexa pack --key <file>` adds `plugin.sig`, an Ed25519 signature over the plugin id, its version and the SHA-256 of every other file in the package, made with a key from `cargo hexa keygen`. Hexa checks it before the permission dialog and refuses a package whose signature doesn't cover exactly its files. The first signed install records the key (`author_key` in `plugins`) and shows its fingerprint; from then on an update must be signed with that same key, and anything else, unsigned or signed by another key, is refused until the user removes the plugin. This is trust on first use, like SSH host keys: it doesn't say who the author is, only that updates come from whoever made the version the user chose to install. An unsigned plugin may start signing in a later version. A lost author key means users remove and reinstall.

Each plugin's stored data is kept in the `plugin_kv` table and sealed with the vault key like the host details above. While the vault is locked, plugins can't read or write it.

## Backup

A backup file holds the whole database plus the vault key, sealed with a backup password (Argon2id, then XChaCha20-Poly1305). With that password, a backup can be restored on another computer.

## Known hosts

Host keys are recorded on first connect. If a key changes, Hexa stops and asks before continuing.
