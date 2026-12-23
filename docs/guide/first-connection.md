# First connection

Connect to a database, look around, and run a query.

This guide writes shortcuts as a Mac has them. On Windows and Linux, `Cmd` is `Ctrl`; the few that differ are on the [shortcuts](shortcuts.md) page.

## Connect

1. Press `Cmd+N`, or **+** beside the sidebar's search and **New connection…**.
2. Type a database's name and pick it, or paste a connection URL such as `postgres://ada@db.example.com:5432/shop`.
3. Fill in the host, user and password. The password goes to [your system's keychain](passwords.md), not into a file.
4. Press **Test connection**, then **Save & Connect**.

If the server can only be reached through another one, turn on SSH beside the host: see [SSH and TLS](ssh-and-tls.md). A database in a file, such as SQLite or DuckDB, only needs its path.

While it connects, Kagi shows each step and how long it took. If one fails, it says why, with **Try again** and **Edit connection**.

## Mark production

Give a connection a color to tell it apart: its whole section of the sidebar is marked with it. A red connection asks before anything that changes data.

You can set this yourself under **Safe mode** in the connection's form, or from the lock beside its name in the title bar:

| Safe mode | What happens |
| --- | --- |
| Off | Statements, edits and imports run as they are |
| Ask before changes | Anything that changes data or the schema runs once you agree. Reading never asks |
| Ask, then Touch ID | The same, and then Touch ID or your password. Windows Hello on Windows; not on Linux |
| Read-only | Anything that changes data or the schema is refused |

## Look around

- The sidebar lists every connection with its schemas, tables, views and functions. Search it with `Cmd+Shift+F`.
- Double-click a table to [browse and edit it](browse-and-edit.md).
- Press `Cmd+T` for a new [query](query.md).
- Press `Cmd+P` to find any table, saved query or command by name.
- `Cmd+Shift+H` goes to Home, with your connections, recent queries and anything you left unfinished.

## Two at once

`Cmd+\` splits the view, so a query sits beside a table. `Cmd+Alt+B` puts two connections side by side, each with its own tabs.
