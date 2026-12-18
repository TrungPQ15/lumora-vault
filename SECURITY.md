# Security policy

## Reporting a vulnerability

Please report security issues privately through
[GitHub security advisories](https://github.com/TrungPQ15/lumora-vault/security/advisories/new)
rather than in a public issue. You will get an answer within a week.

## Scope and assumptions

- Lumora Vault is a single-user application for one computer. The HTTP server
  has no sign-in and listens on `127.0.0.1` by default; exposing it to a network
  gives everyone on that network access to the documents in the vault.
- The server refuses requests whose `Host` header is not a loopback name and
  accepts JSON bodies only, to protect it from web pages open in a browser.
- Documents, vectors and conversations are stored unencrypted in the data
  folder. Protect it with your operating system's disk encryption.
