# Servers the user approves, for `network`

## Intent

Proxmox Import's API mode (hosts that refresh on their own) needs HTTPS to
a server only the user knows: usually a LAN address such as
`192.168.1.10:8006` with a self-signed certificate. 0.5's `network` only
reaches host names listed in the manifest, with a certificate a CA vouches
for.

## Decided (by the user)

A host the user supplies, approved in a Hexa dialog that shows the
server's certificate fingerprint; the server's public key is then pinned,
like `known_hosts`, and a changed key fails. Revocable on the Plugins
page. No WIT change.

## Approaches

- **User host + pinned key (picked):** works with self-signed
  certificates, one dialog per server, and a later key change is caught.
- Refresh over SSH only: no network change, but needs an open session.
- Valid certificates only: simplest, but most Proxmox installs fail.

## Design (my calls)

- Manifest: `network-ask = true`, with the `network` permission. The
  `network` list may then be empty. Listed hosts behave as before.
- With `network-ask`, a URL whose host isn't listed is accepted by the
  sandbox if the host is a name, an IPv4 address or a bracketed IPv6
  address, with any port; the request carries its origin (`host:port`,
  port 443 by default) for Hexa to approve.
- Hexa first fetches the server's certificate (curl `-k -w %{certs}`),
  takes the leaf's public key (SHA-256 of the SubjectPublicKeyInfo, curl's
  `sha256//` pin) and the certificate's SHA-256 fingerprint, and asks:
  allow or deny. Requests to that origin wait for the answer (they count
  toward the 4 in flight).
- Allow stores (plugin, origin, pin) in a new table `plugin_net_grants`
  (origin sealed); every request to the origin then runs with `-k
  --pinnedpubkey`. A changed key fails with a message saying to remove the
  server on the Plugins page and allow it again.
- Deny fails the waiting requests and later ones until the plugin
  restarts. With the vault locked, requests to approved-by-user servers
  fail ("the vault is locked"), since the grants are sealed.
- The Plugins page lists the servers under "Reaches" with Revoke; removing
  the plugin removes them.
