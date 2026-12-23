# Backup and restore

Dump a database to a file, put it back, or have it backed up on a schedule.

## Dump and restore

Press `Cmd+P` (`Ctrl+P`) and choose **Dump the database to a file** or **Restore the database from a file**. Kagi shows the tool's output as it runs, and removes a half-written dump if you stop it.

Restoring asks first. If you stop a restore, what already ran stays in the database.

| Database | What the dump is | Needs |
| --- | --- | --- |
| PostgreSQL, Supabase, Neon, TimescaleDB | A `.dump` that `pg_restore` reads. Plain `.sql` can be restored too | `pg_dump`, `pg_restore`, `psql` |
| MySQL, MariaDB, TiDB, SingleStore, Doris | A `.sql` file | `mysqldump`, `mysql` |
| MongoDB | An `.archive.gz` | MongoDB's database tools |
| CockroachDB, Turso | A `.sql` file that Kagi writes itself | Nothing |
| DuckDB | A folder of Parquet files | Nothing |
| SQLite | A copy of the file: open it as a connection to use it | Nothing |

The other databases have no dump in Kagi: use their own tools.

## Get the tools

| System | PostgreSQL | MySQL and MariaDB |
| --- | --- | --- |
| macOS, with Homebrew | `brew install libpq` | `brew install mysql-client` |
| Debian and Ubuntu | `sudo apt install postgresql-client` | `sudo apt install default-mysql-client` |
| Arch | `sudo pacman -S postgresql` | `sudo pacman -S mariadb-clients` |

Use a `pg_dump` at least as new as the server: an older one refuses to run.

For MongoDB, Kagi offers to download the tools from mongodb.org, about 80 MB, and checks their signature. **Settings › General** shows the version and removes them.

The Flatpak can't run these tools: use another package for dumps.

## Back up on a schedule

1. Choose **Backups…** in the connection's menu.
2. Pick how often (every few hours, daily or weekly), the folder, and how many to keep.
3. Press **Save**. **Back up now** runs one at once.

Backups run only while Kagi is open. One that came due while it was closed runs when Kagi starts. Older backups of the same connection are removed past the number you keep, and other files in the folder are left alone.

Any database that can be dumped can be scheduled, except DuckDB.

A backup you've never restored is only a hope. Restore one into an empty database now and then.
