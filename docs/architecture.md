# Architecture

How the app is put together, for someone about to change it. The rules to follow are in [CLAUDE.md](../CLAUDE.md), the engines in [drivers.md](drivers.md), and the components in [crates/kagi-ui/COMPONENTS.md](../crates/kagi-ui/COMPONENTS.md).

- [Crates](#crates)
- [Sessions](#sessions)
- [Window and navigation](#window-and-navigation)
- [Connections](#connections)
- [Browsing and editing](#browsing-and-editing)
- [The query editor](#the-query-editor)
- [The assistant](#the-assistant)
- [Structure and schemas](#structure-and-schemas)
- [Maps and spatial data](#maps-and-spatial-data)
- [Import, export and copy](#import-export-and-copy)
- [Dumps and backups](#dumps-and-backups)
- [Settings, shortcuts and warnings](#settings-shortcuts-and-warnings)
- [What is kept on disk](#what-is-kept-on-disk)

## Crates

| Crate | Holds | Never |
| --- | --- | --- |
| `kagi-core` | The domain model, the `Driver` and `Session` traits, every rule and parser | Depends on `gpui` or `ui` |
| `kagi-drivers` | One module per engine, behind cargo features | Depends on `gpui` or `ui` |
| `kagi-ui` (`ui`) | The component library | Knows Kagi's or a database's types |
| `kagi` | The app: windows, views, state, platform code | Holds logic that could be tested without GPUI |

Modules sit in folders by topic. A new file goes into the folder it fits, never loose beside `lib.rs` or `main.rs`.

- **`kagi-core/src`**: `connections/`, `catalog/` (schema, DDL, roles, diagram), `sql/` (browsing, completion, lint, plans, safety), `data/` (results, edits, charts, import and export), `geo/`, `dumps/`, `assistant/`, `app/` (settings, keymap, history, updates). Callers use the flat `kagi_core::Name` that `lib.rs` re-exports.
- **`kagi-drivers/src`**: a folder per engine, plus `net/`, `shared/` and `programs/`.
- **`kagi/src`**: `windows/`, `state/`, `platform/` (keychain, fonts, HTTP, updater), `dev/` (demo, snapshots) and `views/`. In `views/workspace/`: `tabs/` (a module per kind of tab), `panes/` (grid, chart, map, JSON, side panels) and `io/` (copy, import, export, dump, transfers).

## Sessions

Drivers block, so nothing calls one on the UI thread.

- A `session::LiveSession` holds the driver's session behind a mutex (`state/session/held.rs`), shared by every tab. Its calls run on the background executor and return a `Task`.
- **Closing is dropping.** The last clone often goes on the UI thread, so `Held` hands the driver's session to a thread of its own: a TLS client can wait half a minute for a dead server.
- **Stop** goes through `Session::canceller`, taken before the lock. Tabs share the session, so a cancel names its `RunId` and never stops another tab's call.
- **Transactions** are followed by `kagi_core::Transaction` from what runs, or from the driver where it knows (`Session::in_transaction`). In `CommitMode::Manual`, `LiveSession` opens one before a change. While one is open, a save runs under a savepoint. An open transaction counts as unsaved work, so closing and quitting ask.

## Window and navigation

There is one window: `windows/workspace_window.rs` and `views/shell/`. Views emit events (`ShellEvent`) and the window decides. Views never open windows or reach into each other.

**Pages** (`shell/pages.rs`) show beside the sidebar in place of a session: Home, the connection form, a connection on its way or why it failed, and Settings. A form left with something typed waits on Home.

**Sidebar** (`shell/sidebar.rs`): every saved connection by group. A connected one opens to its databases, schemas and objects. Another database of the same server is a session of its own, keyed by `shell::nav::WorkspaceKey`.

**Tabs.** Each session has a `Workspace` (`views/workspace/`), which owns its tabs and draws the front one. The strip shows the front connection's tabs only, so two connections' tabs never mix. The kinds of tab (`tab::TabView`):

| Tab | Module |
| --- | --- |
| Query | `tabs/query_tab/` |
| Table | `tabs/table_tab/` |
| Diagram | `tabs/diagram_tab.rs` |
| Compare schemas | `tabs/compare_tab/` |
| History | `tabs/history_tab.rs` |
| Activity | `tabs/activity_tab.rs` |

**Splits.** Two tabs of a session (`workspace/split.rs`), or two connections (`shell/sides.rs`), can sit side by side; both use `kagi_core::TabSplit`. The active tab is always the pane with focus, so whatever reads the front tab acts on that pane. Anything that changes the tabs goes through `Workspace::note_front_tab`.

**Command palette.** The shell owns it. The front workspace adds its entries through `Workspace::palette_commands` and runs them in `run_palette_command` (`workspace/palette.rs`).

**Keys pressed in the sidebar** that nothing there takes go on to the front tab (`Shell::forward_to_tab`).

## Connections

- **Profiles.** `kagi_core::Profiles` writes every change to its `ProfileStore` before showing it. Passwords go to a `SecretStore` and are handed to `Driver::connect` on their own, never stored in a profile. On macOS all of them share one keychain entry, so the system asks once.
- **The form.** Parsing and validation are `kagi_core::ProfileDraft`; what each engine's form asks for is `kagi_core::EngineForm`. A new field or engine is declared there. `views/connection_form/` only draws.
- **Connecting** always goes through `kagi_drivers::connect`. Each connect has an attempt id, and an answer the shell no longer awaits is dropped.
- **SSH tunnels** (`programs/ssh.rs`) run the system's `ssh` in `BatchMode`, so it never prompts. The session stops it when dropped.
- **TLS** is `ConnectionProfile::tls`, with modes named as libpq's `sslmode`.
- **Unix sockets:** a host that is an absolute path is the server's socket, where `Engine::takes_socket`.
- **Importing connections** (`connection_import/`): TablePlus, DBeaver, a list of URLs, or Kagi's own export, told apart by content.

## Browsing and editing

**Reading a table.** A table tab reads a page at a time through `Session::browse` and `count`; the database sorts and filters. `kagi_core::BrowseRequest` builds the SQL: values as parameters, columns qualified by their table, the primary key last in `ORDER BY` so pages are stable. The grid only reports sorts and never reorders rows itself.

**Pending edits.** `kagi_core::Changeset` holds cell edits and added and deleted rows against the loaded result. While any are pending, reloading, paging, sorting and filtering are refused. `Session::apply` writes them all in one transaction.

**What can be edited:**

- A table page with a primary key (`EditTarget::for_result`).
- A query's result, when `kagi_core::editable_target` finds a plain `SELECT` of one table's own columns with the primary key among them. Otherwise the bottom bar says why not. A name that could mean two schemas stays read-only rather than guessed.
- Bytes that are valid text are shown and edited as text, and bound back as bytes. Other bytes are a hex preview, read-only.

**JSON view** (`panes/json_pane.rs`). Over an editable table, Apply turns the edited array into the grid's pending changes, matched by primary key, with values compared by their raw text. MongoDB's documents instead save at once, through `Session::apply_documents`.

**Foreign keys.** Key columns are links that open the matching rows. Keys never declared are guessed from names (`kagi_core::guessed_keys`: `user_id` to `users`) and marked as guesses.

**Charts.** `kagi_core::chart_plan` decides whether a result can be charted, and how.

**Files.** Where an engine lists files (`Engine::lists_files`), a table tab is drawn as a file browser: `panes/files_look.rs` draws, `table_tab/place.rs` holds the path, `table_tab/preview.rs` the preview.

## The query editor

- **Completion** comes from `sql/completion/`: keywords and hand-written functions first, then the server's own (`Catalog::functions`). After `JOIN` it offers whole joins, from the declared and guessed keys.
- **Checks as you type** (`kagi_core::check_sql`): one statement at a time, parsed with `sqlparser`. Syntax errors show only for statements it reads alike across engines, and unknown names are warnings. It runs in the background after a pause, against a snapshot of the catalog.
- **Safe mode and warnings** read the same scan of the statement (`sql/safety.rs`, `sql/destructive.rs`). A new engine's commands must be taught there too, or it runs changes unasked.
- **Files:** a query tab can be a `.sql` file (`query_tab/file.rs`), and is unsaved when its text differs from the file.

## The assistant

- **What is sent** is written in `kagi_core`'s `assistant/prompt.rs`, with the newest of the chat before it asked of the same service (`recent_chat`): the engine, the schema's names and types, the front query and the statement that failed, with the first line of its error (`FailedRun`) without the values and the connection's own names it holds (`without_values`). `AssistantSettings::room` says how much fits. Rows and the connection's name, address and user must never reach it.
- **The service** is any that takes OpenAI's chat completions (`platform/assistant.rs`). Its key is filed per origin (`AssistantSettings::key_entry`), so it never goes to another host, and in the connections' own `SecretStore`: a second store would write over the one keychain entry macOS has. A dropped receiver ends the request (`http::stoppable_agent`), however silent the service.
- **The pane** (`workspace/panes/assistant_pane.rs`) belongs to its session's `Workspace`, which tells it what a question is about and opens the queries it writes, never running them.

## Structure and schemas

- `Session::structure` returns a `kagi_core::TableStructure`. Edits collect in a `StructureDraft`, become `StructureChange`s, and `alter_statements` writes each engine's SQL, or says why it can't.
- **Comparing schemas** (`kagi_core::compare_schemas`) writes a sync script the same way. It is copied, never run, as the tab's session isn't the target's.
- **Comparing rows** reads up to `MAX_ROWS` of each side, and refuses past that rather than cutting.
- **The diagram** is ui's `Erd` over `kagi_core::diagram`.

## Maps and spatial data

- A result with a spatial column offers Map beside Grid (`panes/map_pane.rs`).
- `geo/reproject/` turns known systems into longitude and latitude (Web Mercator, UTM, several national grids). Shapes in a system it doesn't know are drawn without a map under them.
- The land and borders are bundled (`crates/kagi/assets/basemap/`, written by `scripts/basemap.py`). OpenStreetMap's tiles are fetched only with `MapSettings::street_map` on, by threads of their own, and kept for a week.
- **Tests never go online:** they get a source with no tiles.

## Import, export and copy

- **Export** (`io/export.rs`) writes in the background with ui's `RowEncoder`, a page at a time for a whole table, letting go of the session between pages. A cancelled or failed export deletes its file.
- **Import** (`io/import.rs`) turns rows into inserts through `Session::apply`: all or nothing. Unmapped columns take their defaults. CSV, JSON, GeoJSON, Shapefile, GeoPackage, KML and KMZ are read, all in `kagi-core`.
- **Copy as** (`io/copy_as.rs`) offers every `kagi_core::CopyFormat`, and an image.
- **Files are written whole or not at all**, through `kagi_core::PartFile` and `replace_file`.

## Dumps and backups

- `kagi_core::tool_run` plans what each engine runs; `kagi_drivers::run_tool` runs it, streams its lines and removes a half-written dump. A password is passed in the environment or a private config file, never as an argument.
- Where an engine's tools can't read it, Kagi writes the dump itself through a session (`programs/written_dump.rs`).
- **Scheduled backups** (`dumps/backup.rs`, `state/backups.rs`) run while Kagi is open. They belong to this machine, not to the profile.

## Settings, shortcuts and warnings

- **Settings** are `kagi_core::Settings`, held in a GPUI global. Change them with `app_settings::change`, and observe the global to follow them. A new preference gets a row in `views/settings/`, wrapped in `fields::resettable`.
- **Shortcuts.** Every command is a `keymap::Shortcut` listed by its module's `shortcuts()`, with default keys written `secondary-` (Cmd on macOS, Ctrl elsewhere). Hints read `keymap::hint(id, cx)`.
- **Warnings and yes/no questions** are the system's alert (`windows/confirm.rs`). Each warning has a switch in `Settings::confirm`. In-app dialogs are for what takes input.
- **Two styles**, Raised and Console, are drawn by the components. A view never asks which is on.

## What is kept on disk

All in the app's data folder (`~/Library/Application Support/kagi` on macOS):

| What | Where |
| --- | --- |
| Connections, without passwords | `connections.toml` |
| Preferences | `settings.toml` |
| Connections open at the last quit, the version that ran | `session.toml` |
| Backup schedules and their log | `backups.toml` |
| Query history, per connection | `history/` |
| Open tabs, per connection | `tabs/` |
| The chats with the assistant, per connection | `chats/` |
| Passwords, the AI service's key | The system's keychain |

**An unreadable file is never overwritten.** The session runs in memory and a toast says why. Demo mode (`make dev DEMO=1`) keeps everything in memory.
