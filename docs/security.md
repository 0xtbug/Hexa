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

Plugins are WebAssembly components run in wasmtime, each in its own sandbox with a 64 MB memory cap and time limits per call. They have no file system, network, environment, or vault access; they can only call the interfaces in `crates/plugins/wit/hexa-plugin.wit`, and Hexa checks each call against the permissions the user approved when installing. Hexa can't verify who made a plugin and says so in the install dialog.

Each plugin's stored data is kept in the `plugin_kv` table and sealed with the vault key like the host details above. While the vault is locked, plugins can't read or write it.

## Backup

A backup file holds the whole database plus the vault key, sealed with a backup password (Argon2id, then XChaCha20-Poly1305). With that password, a backup can be restored on another computer.

## Known hosts

Host keys are recorded on first connect. If a key changes, Hexa stops and asks before continuing.
