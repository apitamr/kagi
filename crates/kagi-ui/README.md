# kagi-ui

Kagi's component library for [GPUI](https://www.gpui.rs), Zed's GPU-accelerated UI framework. The app imports it as `ui`.

The look follows shadcn/ui's **Lyra** style: monospace type (bundled JetBrains Mono), compact controls and 1px borders. Corner rounding is one theme setting (`Theme::set_radius`), which Kagi sets to `Md`.

It holds what Kagi uses: the data grid (`Table`), the code editor (`Editor`), the tree, tabs and tab bar, charts, the ERD, the query plan, the value, diff and row diff views, the shape view and map, the filter builder, the import and export panels, the query history, the console, the command palette, forms, dialogs, toasts and the controls around them. It knows nothing of databases or of Kagi's own types: data comes in as rows, text and traits the app implements.

## Using it

At startup the app does three things:

1. Registers the bundled assets with `.with_assets(ui::Assets)` (or `ui::Assets::chain(AppAssets)`), which icons and fonts load from.
2. Calls `ui::init(cx)` before opening a window. It installs the theme, fonts and keybindings.
3. Uses `ui::Root` as each window's root view. It hosts dialogs, sheets and toasts, owns Tab navigation and applies the theme font.

The `Editor`'s grammars are cargo features, one per language (`lang-sql`, `lang-json`, ...).

## Development

From the repository root: `make check` runs the format check, clippy and every test, and `make test T=overlay` a subset. Tests are headless GPUI interaction tests: they type into inputs, click triggers and send keystrokes through the real keybindings. A visual change is checked in the app with `make snapshot`.

Architecture rules and conventions are in [CLAUDE.md](CLAUDE.md), and notes on each larger component in [COMPONENTS.md](COMPONENTS.md).

## Licenses

- MIT OR Apache-2.0, as all of Kagi: [LICENSE-MIT](../../LICENSE-MIT), [LICENSE-APACHE](../../LICENSE-APACHE).
- JetBrains Mono is licensed under the [SIL Open Font License 1.1](assets/fonts/OFL.txt).
- Icons come from [Lucide](https://lucide.dev) and are [ISC licensed](assets/icons/LICENSE).
