# CLAUDE.md

Guidance for working in `crates/kagi-ui`. The [root CLAUDE.md](../../CLAUDE.md) covers the app; [COMPONENTS.md](COMPONENTS.md) explains how each larger component works inside. Read a component's notes there before you change it, and keep them true.

## What this is

`kagi-ui` (imported as `ui`) is Kagi's [GPUI](https://www.gpui.rs) component library: theme, assets, components and overlays in one crate. It holds no Kagi or database types, so any GPUI app could use it.

The visual reference is shadcn/ui's **Lyra** style: compact controls, 1px borders, square corners by default. "Lyra" names the look only, never a crate or a type.

GPUI comes from crates.io, pinned to one version in the root `Cargo.toml` (`gpui` and `gpui_platform`: bump both together, as GPUI has no stable API). To look something up, read its source under `~/.cargo/registry/src/*/gpui-<version>`, and the examples in [its repository](https://github.com/zed-industries/gpui). In a `KeyBinding::new`, write the platform's command key as `secondary!("s")`: `secondary-s` panics there.

## Commands

Run from the repository root:

```sh
make check            # format check, clippy, tests
make test T=overlay   # a subset
make snapshot         # render the app's scenes offscreen; look at the PNGs, light and dark
```

## Theme

- **Colors** come from `cx.theme().colors` only, never literals. Every pair keeps the contrast its test checks.
- **Levels and states** have their own slots: `chrome`, `panel`, `element_hover`, `element_active`, `element_selected`, `border_variant`. Use them over `muted` and `accent`. `ghost_hover` is hover on a see-through control; `RowStateExt::row_state` draws a list row's states.
- **User-picked marks** (a red production database) are `cx.theme().labels.get(LabelColor::Red)`: one hue per name in both modes.
- **Terminal themes** (`theme/terminal.rs`) derive every slot from a background, foreground, selection and 16 ANSI colors. Their table, `theme/terminal_themes.rs`, is written by `scripts/terminal_themes.py`: never edit it by hand. `theme/chrome_themes.rs` holds the themes that author their surfaces themselves.
- **Corners** come from the radius scale only: `.radius(Radius::Md, cx)`, or `.rounded(theme.radius(step))` where there is no `cx`. `Sm` small parts, `Md` controls, `Lg` containers, `Xl` cards, `Full` pills and circles.
- **Sizes** come from `theme::Size` (`control_height`, `padding_x`, `text_size`, `icon_size`, `gap`). They follow `Theme::set_ui_scale`, so never cache a pixel value across frames. A fixed width that holds text is in rems (`Rems(3.25)`, not `px(52.)`), so it grows with the text.
- **Buttons** can be held to one size by the app with `Theme::set_button_size`, the library's own included.
- **Fonts:** components that lay text out by columns (Editor, Table, ValueView, Console, DiffView, RowDiffView, Erd) draw in `mono_font_family` whatever the UI font is. `StyledExt::font_mono` puts any element in it.
- **Style:** Raised or Console (`theme.style()`) is read by the components, never by a view.

## Components

There are two kinds:

- **Stateless** (`#[derive(IntoElement)]` + `RenderOnce`, builder API): Button, Badge, Checkbox, Switch, Tabs, Select. Selection is controlled: the caller owns the value and gets the new one through `on_change(&T, &mut Window, &mut App)`. Per-instance UI state (focus handles, an open popup) lives in `window.use_keyed_state(id, ...)`.
- **Stateful** (`Entity<T>` with `Render`, `Focusable` and `EventEmitter<Event>`): `TextInput`, `Table`, `Editor`, `Tree`. Create them with `cx.new(...)` and subscribe to their events.

Rules for both:

- **Ids are unique among siblings.** A component that gives its children index ids (`.id(ix)`) puts its own `id` on its root, or two instances in one parent collide and one silently stops receiving clicks.
- **The caller's data is the caller's.** A table, tree or panel emits what the user asked for; the app applies it.
- **Logic is GPUI-free.** Rules live in their own module with plain unit tests (`table/range.rs`, `tree/model.rs`); the view stays thin.
- **Shared vocabulary** is in `styled.rs`: `Sizable`, `Disableable`, `Selectable`, `StyledExt`, `FocusRingExt`, `ScrollContainExt`.
- **Focusable controls always carry a 1px border**, transparent when idle, so focus never shifts the layout.
- **Every scroll container uses `contain_scroll`** (or `styled::contain_wheel`), as GPUI sends a wheel event to every scroller under the pointer. One that scrolls both ways keeps a swipe to one axis with `styled::SwipeAxis`.

## Keyboard and actions

- A component with keys declares `actions!`, binds them under its own key context in a `pub(crate) fn init`, and is wired into `components::init`. `ui::init(cx)` runs before any window opens.
- Undo, Redo, Cut, Copy, Paste and Select All are the shared actions of `ui::edit`, so an app's Edit menu reaches whichever component has focus. A new editable component uses them.
- Actions an app may rebind are exported (`RunStatement`, `InputSubmit`). A hint reads its keys from the keymap with `keys_label`, never from a constant.
- Actions dispatch only along the focus path. Put `on_action` on the element that has `track_focus`, not on its children.
- `Root` handles Tab and Shift-Tab under its own key context, cycling within the top dialog while one is open.

## Overlays

- `ui::Root` must be each window's root view. It hosts dialogs and sheets (`WindowExt::open_dialog`, `open_sheet`; one layer stack, so either close call closes the top one) and toasts (`push_toast`, `update_toast`, `dismiss_toast`).
- DropdownMenu, Select and ContextMenu share `PopupState`: anchored to the trigger's recorded bounds, or to the cursor (`PopupState::open_at`), focused on open, dismissed by Escape or a click outside, focus given back on close. A trigger implements `PopupTrigger`.
- A bounds-recording `canvas` needs `.inset_0()`, or it sits at its static position.
- `overflow_hidden` clips hit-testing too, so a grab handle must sit inside its cell.
- Don't `stop_propagation` on the mouse-down of an element with `on_drag`: the drag needs it.

## Tests

- Use `#[gpui::test]` interaction tests: `cx.add_window_view`, `simulate_keystrokes`, `simulate_click`, with `debug_selector` and `debug_bounds` to find elements.
- GPUI turns Enter and Space into a click on key *up*, and `simulate_keystrokes` only sends key down: send a `KeyUpEvent` too (`tap` in the toggle tests).
- Focus and blur events only go out in an active window: call `window.activate_window()` in tests that rely on `InputEvent::Blur`.
- `set_text` on an input emits nothing; only the user's typing does.

## Adding a component

1. Create `src/components/<name>.rs`, export it from `components/mod.rs`, and register its `init` if it binds keys.
2. Add interaction tests, and unit tests for its rules.
3. Use it in the app, and look at it there with `make snapshot`, in both themes and both styles.
4. If something about it would surprise the next person, say so in [COMPONENTS.md](COMPONENTS.md).
