# Contributing to Kagi

Thanks for helping. Bug reports, ideas and pull requests are all welcome.

## Reporting a bug or asking for a feature

Open an issue. For a bug, say what you did, what you expected and what happened, with Kagi's version (Settings › About), your system and the database engine and version. A screenshot helps for anything you can see. For a security problem, don't open an issue: see [SECURITY.md](SECURITY.md).

## Working on the code

You need the latest stable Rust. On Linux, install the system libraries first with `sudo scripts/linux/deps.sh`.

```sh
make dev DEMO=1   # run the app with sample connections
make check        # format check, clippy (pedantic, warnings as errors) and every test
make sandbox      # a server of every engine with sample data, in Docker
```

Read [CLAUDE.md](CLAUDE.md) before a change: it is short, holds the rules the code follows, and points to the page for what you are changing ([architecture](docs/architecture.md), [drivers](docs/drivers.md), [components](crates/kagi-ui/CLAUDE.md)).

A few rules matter most:

- **Logic in `kagi-core`.** It never depends on GPUI. Rules and parsing live there or in GPUI-free modules, with plain unit tests; GPUI code stays thin.
- **Never block the UI thread.** Driver calls go through a `LiveSession` on the background executor.
- **No panics on outside data.** No `unwrap`, `expect` or indexing on what a server, a file or the user gives; errors are `kagi_core::Error`.
- **Tests with the change.** Unit tests for core and drivers, `#[gpui::test]` interaction tests for views. A server driver's integration tests are `#[ignore]`d and run against the sandbox; [docs/drivers.md](docs/drivers.md#integration-tests) says how.
- **Look at visual changes.** `make snapshot` renders the app offscreen to `target/snapshots`, light and dark. A compile is not proof.

## Pull requests

- Keep a pull request to one change, and run `make check` before you open it. CI runs it too, on Linux.
- Write the commit subject as a conventional commit: `feat(drivers): add …`, `fix(app): …`, `docs: …`.
- Add a line to `CHANGELOG.md` under `## Unreleased` for anything a user would notice, one line per entry. [CLAUDE.md](CLAUDE.md#finishing-a-change) says which section it goes in.
- When a change finishes a [ROADMAP.md](ROADMAP.md) item, take it out.

## License

Kagi is licensed under either of the [Apache License, Version 2.0](LICENSE-APACHE) or the [MIT license](LICENSE-MIT), at your option. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in Kagi, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
