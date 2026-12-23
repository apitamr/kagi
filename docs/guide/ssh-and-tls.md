# SSH and TLS

Reach a server through another one, and choose how the connection is encrypted.

## Through an SSH server

Turn on SSH in the connection's form and fill in the SSH server. The host above it is then the database's address **as that server sees it**, which is often `localhost`.

| Field | What goes in it |
| --- | --- |
| SSH server | Its address, or a `Host` from your `~/.ssh/config` |
| User | Who to sign in as |
| Key file | Your private key |
| Jump hosts | Servers to go through on the way, such as `ops@edge:22`, separated by commas |

Anything you leave blank comes from your SSH agent and `~/.ssh/config`: Kagi runs your system's own `ssh`.

- **Keys only.** Kagi can't answer a password prompt. If your key has a passphrase, add the key to your agent first with `ssh-add`.
- **New servers are accepted once.** After that, a server whose key changed is refused, as `ssh` does.

If a tunnel fails, try the same in a terminal. `ssh your-server` has to sign in without asking anything.

## A SQLite file on a server

Turn on SSH in a SQLite connection to open a file where it lives. The server's own `sqlite3` does the reading, so nothing is copied. It has to be version 3.31 or newer.

## TLS

| Mode | Encrypted | Certificate checked |
| --- | --- | --- |
| Disable | No | No |
| Prefer | When the server offers it | No |
| Require | Always | No |
| Verify CA | Always | It comes from an authority you trust |
| Verify full | Always | That, and it names the host |

A new connection starts at **Prefer**. Use **Verify full** for a server across the internet: without it, Kagi can't be sure it reached the server you named.

If your server has its own certificate authority, give its file as the CA. A client certificate and key are PEM files; the key is PKCS#8.
