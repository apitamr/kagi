# CLAUDE.md

The rules for working in this repository, for people and for coding agents. Detail lives next to it, so read the page for what you are changing:

| Changing | Read |
| --- | --- |
| The app: windows, tabs, editing, settings | [docs/architecture.md](docs/architecture.md) |
| An engine | [docs/drivers.md](docs/drivers.md) |
| A UI component | [crates/kagi-ui/CLAUDE.md](crates/kagi-ui/CLAUDE.md), [COMPONENTS.md](crates/kagi-ui/COMPONENTS.md) |
| Packages, the updater, a release | [docs/releasing.md](docs/releasing.md) |
| The website | [www/README.md](www/README.md) |
| What the user does or presses | Its page in [docs/guide](docs/guide), which the website shows |

Kagi is a fast, lightweight database client in Rust and [GPUI](https://www.gpui.rs), for SQL and NoSQL databases, object storage and message brokers.

## Commands

`make` lists them all.

```sh
make dev            # run in debug mode (DEMO=1 for sample connections, NO_DUCKDB=1 for a faster build)
make check          # format check, clippy (pedantic, warnings are errors), tests: run before calling anything done
make test T=core    # a subset of the tests
make snapshot       # render the app offscreen to target/snapshots, light and dark (SCENES="table query" STYLE=console)
make sandbox        # a server of every engine with sample data, in Docker
make dev-cert       # once per Mac, so the keychain keeps "Always Allow" across rebuilds
```

## Layout

```
crates/kagi-core      domain model, the Driver and Session traits, every rule and parser; no GPUI
crates/kagi-drivers   a module per engine, each behind a cargo feature
crates/kagi-ui        the component library, imported as `ui`; no Kagi or database types
crates/kagi           the app: windows, views, state, platform code
docs/                 how it works
brand/                the app icon and the engines' logos (generated)
packaging/, scripts/  packages, sandbox, asset scripts
www/                  the landing page
```

A new file goes into the topic folder it fits, never loose beside `lib.rs` or `main.rs`.

## Architecture rules

- **Logic lives in `kagi-core`** or another GPUI-free module, with plain unit tests. GPUI code stays thin.
- **Never block the UI thread.** Driver calls go through a `LiveSession`, which runs them in the background. Connect with `kagi_drivers::connect`, never a driver directly.
- **Views emit events; the window decides.** A view never opens a window or reaches into another.
- **Quote SQL through `Dialect::quote`**, and pass values as parameters.
- **Passwords never go into a `ConnectionProfile`, a log or an error message.** A profile holds a `SecretRef` to the system's keychain.
- **Never overwrite a file that couldn't be read.** Run in memory and say why.
- **Components come from `crates/kagi-ui`.** If one is missing or wrong, fix it there; never fork it into the app. Search its `components/` before writing anything.
- **Every command is a `keymap::Shortcut`**, never a `KeyBinding` in an `init`. Write keys with `secondary-`, never `cmd-`, and show them with `keymap::hint`.
- **Every preference gets a row in Settings**, and every new warning a switch in `Settings::confirm`.
- **Yes/no questions are the system's alert** (`windows/confirm.rs`). Dialogs are for what takes input.
- **Never leave a button that silently does nothing.**

## Look and feel

- **Compact.** Controls are `.small()`, buttons `theme::BUTTON_SIZE`. Sizes come from `theme::Size`, never ad hoc. Bars line up across the window, contents inset by `px_2`.
- **Colors come from the theme** (`cx.theme().colors`). No hex values in Rust.
- **Square what fills a pane, round what floats or is pressed.** Editors, grids, trees and bars are flush, with 1px dividers. Controls are `Radius::Md`, menus and dialogs `Lg`, cards `Xl`, small parts `Sm`, pills `Full`. Never a pixel radius.
- **Two styles, Raised and Console.** The components read which is on; a view never does. Check a visual change in both.
- **Data is monospace** (`font_mono`): whatever the user typed or the database holds. Words follow the UI's font. Never bundle another font.
- **Toolbar buttons** with a label are `.outline()`, the one main action filled, icon-only ones `.ghost()`.
- **Logos are drawn with `ui::SvgImage`**, never `img()` of an SVG, which is jagged on a 1x monitor.

## Code rules

- `unsafe` is forbidden. Every public item has a doc comment: what and why, not how.
- No `unwrap`, `expect` or indexing on outside data (servers, files, the user). Errors are `kagi_core::Error`.
- Prefer typed ids and enums over strings and bools.
- Comments explain a constraint the code can't show. They never restate it.
- Keep files small; split into submodules.
- No dead or commented-out code, and no TODO without an owner.
- Virtualize anything that can grow large.
- Element ids are unique among siblings.

## Tests

- `kagi-core` and drivers: plain `#[test]`, with the edge cases (empty, unicode, huge, boundaries). Tests that need a server are `#[ignore]`d: see [docs/drivers.md](docs/drivers.md#integration-tests).
- Views: `#[gpui::test]` interaction tests. `crates/kagi-ui/CLAUDE.md` lists GPUI's quirks. Answer the system's alerts with `simulate_prompt_answer`.
- Visual changes: run `make snapshot` and look at the PNGs. A compile is not proof. A new view gets a scene in `crates/kagi/src/dev/snapshot/`.

## Finishing a change

1. Run `make check`, then the `code-review` and `simplify` skills if you are Claude Code.
2. Add what a user would notice to `CHANGELOG.md`, under `## Unreleased`, in the first section that fits: `### Breaking changes` (something stops working until the user acts, or a default shortcut moved), then `### macOS`, `### Windows`, `### Linux` or `### Windows and Linux` for what only they have, else `### New`, `### Changed` or `### Fixed`. In the file: breaking, new, changed, fixed, then platforms. One line per entry, never wrapped: release pages keep line breaks, and the website parses the file.
3. Take a finished item out of `ROADMAP.md`.
4. If the change made a line in these docs untrue, fix it. Add a rule here only if future code must follow it and the code can't show it.

**Commits** are one line, a conventional-commit subject: `feat(core): add catalog model`. No body, no `Co-Authored-By` trailer, no attribution line.
