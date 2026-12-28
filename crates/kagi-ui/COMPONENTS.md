# Component notes

How the larger components work inside, and the traps in them. Read the one you are about to change; the rules every component follows are in [CLAUDE.md](CLAUDE.md). Paths are relative to `src/`.

- [Controls](#controls): Toggle and ToggleGroup, Select, NumberInput, TextInput, InputGroup, Pagination, Spinner, LookPicker and ThemePicker, Field and Form
- [Navigation and layout](#navigation-and-layout): CommandPalette, Sidebar, TabBar, ResizablePanelGroup, ScrollArea, VirtualList and VariableList
- [Table](#table): NULL, Cell editing, Sorting and filtering, Remote rows, Grid mode, Column order, Hidden columns, Fitting columns, Loading
- [Tree](#tree): Model, Columns, Drag and drop, Sticky scroll, Renaming
- [Editors](#editors): Editor, Running SQL, RichTextEditor
- [Data views](#data-views): ValueView, DiffView, RowDiffView, Console, Console: line selection, Console: tab completion, QueryHistory, FilterBuilder, ExportPanel, ImportPanel
- [Pictures](#pictures): Charts, ChartPicture, ShapeView, ShapeMap, Erd, SVG, PDF and quoting helpers
- [Shared machinery](#shared-machinery): Drag and drop

## Controls

### Toggle and ToggleGroup

- `Toggle`/`ToggleGroup` (`components/toggle.rs`) are stateless and controlled; the group takes values like `Select` (`value`/`on_change` single, `values`/`on_values_change` multiple).
- Joined (outline) items share borders by dropping their leading side, not by negative margins: a negative margin inside a `flex_wrap` row shrinks the parent's measured width and siblings overlap.

### Select

- `Select` is single-value (`value`/`on_change`) or multi-select (`values`/`on_values_change`, toggles and stays open). `accepts_typed` adds the search's text as a last option, so a list still loading (`on_open`) or not whole never keeps the user from a value.

### NumberInput

- `NumberInput` (`NumberInputEvent`) owns a `TextInput` and renders it in an `InputGroup`.
- Up/Down reach it because a single-line input's `Up`/`Down`/`SelectUp`/`SelectDown` handlers `cx.propagate()`; PageUp/PageDown bind under `NumberInput`.
- Builders have no `cx`, so they set `pending_sync` and the first render pushes size, text and the edit filter to the inner input.
- The filter (`TextInput::set_filter`, crate-private, checked before an edit is applied or recorded) is `reachable`: it rejects text that no number within min/max and the precision starts with, while allowing unfinished text below min (`1` on the way to `15`).

### TextInput

- `TextInput` (single-line, masked, or multi-line via `.multi_line(rows)`) is split into `input/mod.rs` (state, editing, `EntityInputHandler`/IME), `input/element.rs` (shaping, scrolling, painting), `input/layout.rs` (shaped lines, offset <-> position mapping, mask mapping), `input/history.rs` (undo/redo) and `input/text.rs` (pure grapheme, word, line and UTF-16 helpers).
- Offsets outside `layout.rs` are always content offsets, never shaped (masked) ones.

### InputGroup

- `InputGroup` (`components/input_group.rs`) is stateless and wraps a caller's `Entity<TextInput>`: it reads the input's size and disabled state and calls `set_embedded` (plain, no disabled chrome of its own) before the input renders.
- It draws the border itself; muted segment backgrounds round their outer corners by hand (content masks are rectangular), and attached buttons overlap it by 1px and square their inner corners with `Button::attached`.
- Its mouse-down focuses the input and calls `prevent_default()`, or a focusable ancestor would take focus back.

### Pagination

- `Pagination` is controlled (`page` from 1, `on_change`); its row comes from the pure `page_items`, which always yields the same number of slots so buttons don't shift.
- Page buttons use `Button::min_square` (crate-private) and "Next" uses `Button::icon_end`.

### Spinner

- `Spinner` (`components/spinner.rs`) is the one rotating loader: `button::spinner(size)` is a thin wrapper kept for `Button`, `Tree` and `Toast`, and without a color it takes the surrounding text color (so it works on a primary button).

### LookPicker and ThemePicker

- `LookPicker` (`components/look_picker.rs`) is stateless and controlled: each `LookItem` is a small window drawn in the `ThemeColors` it is given (two sets split it in halves, `or`) and a `ControlStyle`.
- `ThemePicker` opens a searchable list beside a sample of the highlighted theme; its trigger and rows show a theme as the same `Preview::chip`.

### Field and Form

- `Field` and `Form` (`components/form.rs`, rules in `form/validate.rs`) are stateless layout: the app keeps the values and decides when an error shows (usually on `InputEvent::Blur`, then live while the field has one, and for every field on submit), and `Rule::first_error` turns rules into the message.
- An error draws a destructive outline as an absolutely positioned bordered `div` over the control, because controls own their border and have no invalid state; plain divs let clicks through, so the control still works.
- `Form::label_width` rewrites each `Field` to the beside layout, so fields must go in with `.field(..)` (anything else uses `.child(..)`).
- `Form::rows` (or `Field::row`) lays fields out as preference rows: label over description on the left, the control at the right end with its reset icon before it, so controls line up, the rows in `Xl` cards (`colors.card`) with dividers between them: a `FormGroup` (`Form::group`) is a card under its muted title with an optional note under it, and fields added in a row outside a group share an untitled card; anything added with `.child(..)` stands outside the cards.
- `Field::reset(id, on_reset)` adds a ghost undo icon ("Reset to default") right after the control; the app passes it only while the value differs from its default, and the control then takes its own width instead of the row's.
- `Form::matching(query)` keeps the fields holding every word of it, and whole what a title holds them for (a group, the form), for a search over preferences.

## Navigation and layout

### CommandPalette

- `CommandPalette` (`CommandPaletteEvent`) is stateful too; `CommandPalette::open` shows it in a flush `Dialog`.
- It and `Select` both filter their own list (labels, descriptions, keywords or group names); there is no hook for ranking from outside.
- Both group entries under headings (`.group(..)`), keeping a group's matches together.
- Palette commands can open a page of `.subcommands(..)` or ask for text with `.argument(placeholder)` (emits `Submit { id, argument }`); `path` indexes the pages entered, so anything that replaces `commands` or reopens must clear it.
- Escape/Backspace bind to `Back`/`BackIfEmpty`, which `cx.propagate()` when there's no page to leave so the dialog's Escape and the input's Backspace still work.
- `.placeholder(..)` names what a palette that lists something else searches (columns); `sync_placeholder` falls back to it on the first page.

### Sidebar

- `Sidebar` (`components/sidebar.rs`) is stateless: open groups/items live in a keyed `SidebarState`; rows are flattened first so the key handlers can walk them.

### TabBar

- `TabBar` (`components/tab_bar.rs`) is stateless and controlled (its active tab's top edge is a 2px `primary` line while its pane contains focus): it only emits `TabBarEvent`s; the rules (pinned first, one preview replaced by the next, neighbor activates on close, moves stay within their section) live in the GPUI-free `TabList` (`tab_bar/list.rs`).
- Keyed `TabBarState` holds the scroll handle, hovered tab, per-tab focus handles and the tab a right-click targeted (one `ContextMenu` wraps the whole bar; `on_open` copies the hovered tab).
- Separators and the bottom line are absolute 1px lines (a GPUI border has one color), each owned by one tab so none doubles.
- The root tracks its own focus handle (`TabBarState.pane`, not a tab stop), so a click on content that can't take focus still puts focus inside the bar and the shortcuts reach it.
- Tab mouse-down calls `prevent_default()` unless the strip already has focus, so clicking a tab leaves focus in the content; if focus was outside the bar it moves to the root first.
- `TabBar::beside` marks a second tab shown in a split of the content and `offers_beside` adds Show Beside (`TabBarEvent::Beside`), which `TabList` ignores, as what a split shows is the caller's.
- Two key contexts: `TabBar` on the strip (arrows, Delete) and `TabPane` on the root around `.content(..)` (Ctrl+Tab, ⌘1-9, ⌘W); all handlers sit on the root.

### ResizablePanelGroup

- `ResizablePanelGroup` (`components/resizable.rs`) is stateless: panel sizes are percentages in a keyed `GroupState`, so they survive window resizes, but not the group going undrawn (a hidden pane): `initial_sizes` gives back what `on_resize` reported, while a double-click still resets to the panels' `default_size`.
- Each divider is the panel's own `border_r_1`/`border_b_1`, so it never covers content; the grab handles are absolutely positioned after all panels (painted last, so they win hit-testing on both sides of the line).
- A drag moves space only between the two panels next to the handle.
- `DragMoveEvent::bounds` gives the group's size, so nothing is measured.
- Put a `Table` in a panel with `.borderless(true)`.

### ScrollArea

- `ScrollArea` (`components/scroll_area.rs`) is stateless: a viewport div (`contain_scroll`) plus a `canvas` painted after it, so the `ScrollHandle`'s bounds and scroll room are the current frame's.
- The canvas lays out the thumbs, inserts `BlockMouseExceptScroll` hitboxes for the tracks (the wheel still reaches the content), and registers per-frame mouse listeners for dragging; drag and hover state live in a keyed `ScrollAreaState`.
- A track hides the area hitbox under it, so hover checks go through `hover()`.

### VirtualList and VariableList

- `VirtualList` wraps GPUI's `uniform_list` (same-height rows); `VariableList` wraps GPUI's `list`, with its `ListState` held by the caller as `VariableListState`; `Table` renders its body with it, inside a wrapper (with the header) that `Table::on_wheel` scrolls sideways, whose minimum width is the columns' fixed/minimum widths.

## Table

### NULL

- NULL is a cell whose text is `NULL_CELL` (`"\u{0}"`: NUL never occurs in database text), not a separate type, so rows stay `Vec<Vec<SharedString>>`.
- Everything that reads a cell's text for a person goes through `null_text` (the word `NULL`: filter matching, copy, `fit_column`), `plain_value` draws it muted and italic (and turns line breaks into `⏎`), and `compare_cells` sorts it first; code that must keep the value (fills, `cell_value`, `CellContext::value`) sees `NULL_CELL` itself.
- A text editor opens a NULL cell empty and `commit` treats an empty commit as unchanged, so opening and leaving never turns NULL into "" (the app sets NULL with `set_cell(.., NULL_CELL, ..)`).
- Where NULLs sort is `SortKeys`' second field (`NullsOrder`): `Smallest` leaves it to `compare_cells` and the direction, while `First` and `Last` decide a NULL-against-value comparison before the direction is applied, so they hold in both directions (ties between two NULLs still fall through to the next key).
- `Column::nullable` only changes what `clear_range` writes.

### Cell editing

- `Table` cell editing lives in `table/edit.rs`.
- The table never changes its own rows: a commit emits `TableEvent::CellEdited` and the caller applies it with `set_cell` or calls `reject_edit` (which reopens the editor on `last_commit`).
- While an editor is open the root drops its `Table` key context; the editor sits in a `TableCellEditor` context (Tab/Shift-Tab/Escape) and the text input's own Enter (`InputEvent::Submit`) commits.
- A text editor is a fresh `TextInput` per edit, so a stale `Blur` from the previous one is ignored.
- The right-click menu (`table/menu.rs`) reuses `menu_panel`/`render_layer` with a `PopupState` the table owns; its builder runs during the table's render, so `TableMenuTarget` carries the clicked row's cells (reading the table there panics).
- GPUI's `on_click` also fires for right clicks, so row and header clicks check `standard_click()`, and `open_menu` calls `prevent_default()` so the table's focus-on-mouse-down doesn't take focus back from the menu.
- A custom editor's wrapper takes focus first, then `focus_editor_control` (deferred from render, so it runs after the frame that draws the editor) moves focus to its first control with `focus_next`.
- From code: `go_to_column` puts the cell cursor on a shown column, scrolled into view (`place_cursor`, shared with the arrow keys), `select_row` selects a row by its data index as a click would (`false` when filtered out).
- Link columns (`table/link.rs`) can be marked guesses with `set_guessed_links`: a half-opaque arrow with the caller's tooltip, followed like any link.

### Sorting and filtering

- Table sorting and filtering live in `table/query.rs` (GPUI-free): `SortKeys` (a click replaces the keys or flips the only one; Shift-click adds, flips, then drops a key) and `RowFilter` (one any-column text plus one per column, ASCII compared without allocating), and `arrange` turns rows, filter and keys into `order` (filtered rows are simply absent from `order`, so `display_ix` of a hidden row is `None` and `selected_rows`/`selected_row` leave hidden rows out while the selection set keeps them).
- `rearrange` is the one place that rebuilds `order`: `replace_rows`, cell writes, sort and filter changes all call it, and ties keep the data order.
- The filter row (`table/filter.rs`) is a second header-like row built with `with_frozen`, so it lines up with frozen and sized columns; its `TextInput`s need a window, so `ensure_filter_inputs` makes them on the first render, and `set_text` on them emits nothing (only the user's typing reaches `apply_column_filter`).
- Copying selected rows shares `range::join_rows` (the quoting) with the cell-range copy, which `copy_range` falls back from.

### Remote rows

- Table remote rows (`table/source.rs`, cache in `table/remote.rs`, GPUI-free): `remote_rows(total)` swaps `rows` for a `PageCache` and makes `order` an `Order::Identity(total)` (`table/order.rs`; `order` is an `Order`, not a `Vec`, so a million rows cost no index: use `get`/`position`/`range`, never index it).
- Every read of a row's cells goes through `row_cells`/`cell_value` (never `self.rows`), and `rearrange` skips filtering and sorting in remote mode.
- `request_rows` runs from the row list's render closure with the visible range, so a frame emits `NeedRows` (adjacent missing pages merged, prefetching one page each side) and the cache marks them asked so later frames stay quiet; the first frame can emit before anyone subscribed, so tests invalidate once after subscribing.
- Every question carries the cache's `epoch`, which bumps on `set_row_count`/`invalidate_rows`, and `provide`/`fail` ignore other epochs, so a late answer for an old result is dropped.
- An answer is stored per page only when it covers the page whole (or to the end of the result), a partly covered page is forgotten and asked again, and a failed page waits for `retry_rows`.
- `selected_rows` walks the selection set (not every row) when the order is the identity, and Select-all propagates.
- Placeholders (`pending_cell`) are static bars, not `Skeleton`s, so a screenful of loading cells doesn't keep the window redrawing.

### Grid mode

- Table grid mode (`table/grid.rs`, GPUI-free rules in `table/range.rs`) is opt-in: `cell_ranges(true)` makes the cell cursor work in every column and drops the row highlight.
- A range is `range_anchor` (data row, column) to the cursor (`active`, `active_column`); `range_rect` turns it into display coordinates, cached per frame in `painted_range` so rows don't search for the anchor.
- Anything that moves the cursor through `select_display` clears the anchor, so range moves go through `move_range_end`.
- Cells take the mouse-down (`press_cell`, `drag_over_cell`), so the row's click skips selection in grid mode.
- Fill, paste and clear emit `CellsEdited` (display rows mapped to data rows, non-editable columns and unchanged cells dropped), never touching rows.
- Frozen columns need fixed widths (`layout_width`/`cell_width`): `with_frozen` leaves a spacer in the flow and paints the first columns in an absolute block at `left(pin_offset)` after the others, on the theme background, because GPUI has no sticky positioning; the row's hover color reaches the block through a `table-row` group.

### Column order

- Table column order (`table/columns.rs`, `table/reorder.rs`) lives in `ColumnVisibility` (`order`, `position`, `shown`, `rank`), so moving a column never touches data indexes.
- A range's `Rect` columns are *places in the display order* (`position`), not column indexes, and `within(low, high)` turns two places into the visible columns between them in display order; code that compares columns numerically (`ix < column`, `Rect::contains(.., column)`) must go through `position` or `before` instead, and `TableRange::columns` is a list for the same reason.
- Frozen columns are data columns `0..frozen` and stay first (`move_column` clamps), which is what keeps the old `take_while(column < frozen)` valid.
- The header drag is `drag_source` on the header cell plus a `drop_zone` per header (halves of its width pick before or after), with the landing place worked out by the pure `drop_place`; `column_drop` holds the indicator and the drop recomputes from it.

### Hidden columns

- Hidden table columns (`table/hide.rs`, rules in `table/columns.rs`, GPUI-free) keep their data index everywhere: public indexes, events, `sorts` and the filters stay in data-column space, and only the places that draw or walk columns go through `visibility` (`shown()` for rendering, `step`/`nearest` for the cell cursor and Tab, `within` for the columns of a range).
- Range operations work on the visible columns only: `rank_rect` turns a range into one counted among them, so `fill_sources` and `paste_rect` run unchanged and `unrank` maps the results back, while copy and clear walk `within(rect.left..=rect.right)`; the outline's sides (`range_edges`) are the first and last visible column of the range, and frozen columns are the visible ones among the first `frozen` data columns.
- Hiding clears that column's filter (rows must never be hidden by something that can't be seen), closes an editor or range anchored in it and moves the cursor to the nearest visible column.

### Fitting columns

- `Table::fit_column` (double-click a header's resize handle) and `fit_columns` (the button in the row numbers' header corner, `table/fit.rs`: every shown column, capped at `components::FIT_CHARS` characters (shared with the row diff's columns) so one long text column can't push the rest away, shaping only the longest distinct values (`widest_candidates`); its icon `fit-columns.svg` is drawn in Lucide's style, as Lucide has none) measure plain text for every row with the text system (theme font, table text size), but custom-rendered cells only from the rows painted in the last frame (`rendered_widths`, cleared each render and refilled by a canvas around each custom cell).

### Loading

- `Table::loading` draws an `occlude`d overlay as the last child of the table root, which is `relative` for it: under the header, a `TableSkeleton` (`components/table_skeleton.rs`: rows of bars laid out by the columns' widths, pulsing together, still with reduced motion) on `background` hides the old rows; keys still reach the table, only the mouse is blocked.
- An app shows a `TableSkeleton` alone before its grid exists.

## Tree

### Model

- `Tree` (`components/tree.rs`, `TreeEvent`) is stateful.
- Its selected row is `primary` at `theme::PICKED` opacity while the tree contains focus and `element_selected` otherwise (where the keys go shows); `TreeItem::skip_filter` keeps an item from matching the filter.
- The GPUI-free rules live in `tree/model.rs`: items are flattened depth-first into a `Forest` arena (a node's `item.children` is always empty there; structure is `parent`/`children`, so reverse passes see children first), `rows` gives the visible rows (under a filter, nodes holding a match are forced open and a matching node's other children follow the expanded set), and checks are stored as checked *leaves* only (parents' `CheckState` is derived; unloaded lazy items count as leaves).
- Expansion, selection, cursor and checks are kept by item id, so ids must be unique across the tree.
- `set_children` rebuilds the arena through `into_items`.
- Type-ahead reads `cx.background_executor().now()` so tests can advance the clock.
- The chevron and checkbox call `stop_propagation` in their click handlers so the row's click doesn't also select.

### Columns

- Tree columns (`tree/columns.rs`): `Tree::columns` is the tree-table form, not a second component.
- The first `TreeColumn` is the tree (its box carries the row's indent, so the row itself has no left padding) and column `n` shows `TreeItem::cells[n - 1]`; the header and every row build their boxes with `TreeColumn::cell`, so they line up at any depth.
- Flexible columns use `flex_1` (equal shares), fixed ones `w`; there is no sideways scroll, cells clip.
- The list wrapper is `flex_1`, not `size_full`, to leave room for the header.

### Drag and drop

- Tree drag and drop uses `dnd.rs`'s drag sources with `TreeDrag { tree, id, label }` (the tree's entity id keeps drags from another tree out): any row starts the drag (the chevron and checkbox only handle clicks, so mouse-down still reaches the row), every row is a target, `moves::zone` turns the pointer into before, into or after, `Tree::allowed` rejects a drop on the item's own subtree (via `Forest::subtree`) or into an unloaded lazy folder so no indicator shows for it, and `move_item` rebuilds the forest through nested `TreeItem`s (`moves::move_item`, which also refuses a move that would not change the tree).
- Expansion, selection and checks are by id so they survive.

### Sticky scroll

- Tree sticky scroll: `render_list` wraps the `VirtualList` in a `relative` box and lays the ancestors of the top row (`model::sticky`, from the row depths; the top row comes from the list's scroll offset, `VirtualListScrollHandle::offset_y`) over it in an `occlude`d column, rendered with `render_row` so clicks and checks work.
- The list scrolls during paint, after the pinned rows were chosen, so a zero-size canvas compares the top row with `sticky_top` and schedules a render with `window.on_next_frame` when it changed.
- Known gap: a keyboard cursor moved up into the pinned rows is hidden beneath them.

### Renaming

- Tree renaming swaps the row's label for an embedded `TextInput` (`set_embedded`, selected whole) held in `Tree::renaming`; the input's `Submit` and `Blur` keep the name, and `Escape` is caught by a key handler on the wrapper around the input (the text input doesn't use it).
- While it is open the root's key context becomes `TreeRenaming`, so none of the tree's bindings (arrows, Home/End, F2, Escape) fire from the box, and `on_key_down` skips type-ahead.
- The label edit is in place on the node (`finish_rename`), not a rebuild of the forest.

## Editors

### Editor

- `Editor` (`components/editor/`) is stateful (`EditorEvent`).
- The GPUI-free core lives in `doc.rs` (text via `buffer.rs`, tree via `syntax.rs`, the primary selection plus `others` for multiple cursors, undo transactions, anchors, folds, auto-pairs, auto-indent, comments).
- Anything that must follow edits (marks, jumps, folds, diagnostics, menu positions) is a `Doc` anchor, never a raw offset.
- `display.rs` maps rows to display lines (soft wrap by columns, closed folds); the element paints display lines and every up/down or hit test goes through it.
- `actions.rs` holds the keyboard actions (plain editing runs per cursor via `Doc::each_cursor`); `lsp.rs` holds the language-server hooks and their popups (the editor never talks to a server itself), `lsp_actions.rs` the rest (signature help, rename box, code action menu, `request_format`, `apply_edits`); `hooks.rs` the app hooks that aren't LSP (`syntax_context`, built on `Syntax::context`; `set_highlights`, kept in `Doc` as sorted plain ranges shifted by every edit rather than anchors, since semantic tokens can number thousands, and painted over the tree-sitter spans with `syntax::overlay`; `reindent_edits`, which runs `vim::reindent` on a scratch `Doc` and returns the indentation changes as `TextEdit`s); the completion and code action menus share the `menu` key context and its actions.
- Popups are placed during render from the *previous* paint's `last_layout` (via `popup_origin`, which records what it used); scrolling to the cursor happens in paint, so the element re-checks with `popups_moved` and schedules a render with `window.on_next_frame` (a `cx.notify()` during paint is dropped).
- The rename box renders outside the `Editor` key context, like the bars below; `find.rs` the find/replace bar and `lines.rs` the line commands and go-to-line bar.
- Both bars render above the editor inside its border but outside its `Editor` key context, so the editor's key actions don't fire while their inputs have focus.
- `Syntax` runs in background mode in the view: a reparse over its 4 ms budget becomes a `ParseJob` (spawned from `prepare`), and edits made meanwhile are replayed onto the job's tree and `vim/` (the Vim engine: `parse.rs` turns pending keys into commands, `mod.rs` runs them, plus motions, text objects, registers, search, `:` commands, surround).
- Key mappings live in `vim/maps.rs`: `Vim::feed` records macros from typed keys, then a typeahead buffer resolves mappings before `Vim::dispatch` runs the engine (which records `.`; `.` replays through `dispatch`, macros and `:normal` through `feed_keys`, so both remap); a prefix of a longer mapping waits until the view's `MAP_TIMEOUT` task calls `map_timeout`.
- The `Editor` holds the mappings in `vim_maps` while Vim is off.
- With several cursors, `Vim::each_cursor` runs a command (actions where `Action::per_cursor`), insert-mode keys and typed text once per cursor, primary last, swapping in each cursor's `CursorState` (insert session with an anchored start, replace history, goal column, own unnamed register via `Registers::per_cursor`/`local`); nested calls run once.
- Engine tests in `vim/tests.rs` use `|` for the cursor (`Session::multi` for several) and Vim key notation (`<Esc>`, `<C-d>`); add one per behavior.
- Grammars are one Cargo feature each (`lang-rust` ... `lang-all`, gated in `language.rs`); a language without its feature edits as plain text.
- Highlight captures map to `theme.syntax` (`SyntaxColors`), never raw colors.
- In Vim mode the key context gains `vim`: plain editing bindings are under `Editor && !vim`, only Escape/Tab/Shift-Tab (and Cmd shortcuts on macOS) are bound in both, and a `key_down` listener feeds every other key to the engine, except typed chars in insert mode, which come through the input handler so IME works.

### Running SQL

- Running SQL from the `Editor` (`editor/run.rs`, scanner in `editor/sql.rs`, snippet rules in `editor/snippets.rs`, both GPUI-free): the scanner is not a parser, it only knows what hides a `;` (single, double and backtick quotes with doubled-quote escapes, backslash escapes in single quotes, `--`, `#` and nested `/* */` comments, `$tag$ ... $tag$` bodies; a `$1` placeholder is not a quote), and statement ranges leave out the `;` and surrounding whitespace and comments.
- A blank line ends a statement too (so none needs a `;`), except inside `(…)`, `[…]`, `{…}` or a `BEGIN`/`CASE` … `END` block (whole words, counted per statement), and only once the statement has text, so the scan always moves on.
- `statement_at` picks the statement the cursor is in or right after (its `;` included), the next one from a blank line, the last after the end.
- `RunRequested` carries the text so the app doesn't need to read the document.
- Tab expands a snippet only with a single empty selection and no extra cursors, otherwise it indents; expansion is one undo step.

### RichTextEditor

- `RichTextEditor` (`components/rich_text/`, `RichTextEvent`) is stateful.
- The GPUI-free model is `doc.rs`: a `RichDocument` is a non-empty list of `Block`s (kind, list `indent`, text, `Span`s covering the text exactly, kept merged by `normalize`; code blocks and dividers are plain), positions are `Pos { block, offset }`, and every operation (`insert_text`, `delete`, `split`, `join_backward`, `toggle_mark`, `insert_fragment`...) returns the new caret.
- Undo stores whole-document snapshots (`History`, typing coalesced until the caret moves).
- `markdown.rs` is the import/export; export escapes whatever would read back as markup, so `from_markdown(to_markdown(d)) == d` (tested).
- `editing.rs` holds the actions and the Markdown shortcuts (run after each typed character); `view.rs` renders each block as a `StyledText` and a `canvas` placed *before* it that paints the selection and caret from the text's `TextLayout` (prepaint of the text has already run by paint) and records it in `rows`; hit testing, Home/End on wrapped lines and Up/Down read those last-paint layouts.
- The IME handler works in offsets into `plain_text()` (blocks joined by `\n`).
- Toolbar controls take focus when clicked, so their handlers focus the editor again.
- Clipboard copies carry Markdown in the metadata behind `CLIPBOARD_TAG`.
- Code is in the mono font, and `code_language` colors code blocks as the editor would (`editor/code_colors.rs`), parsed again only when a block's text changes. A fence's own language is not kept.
- `bare` drops the frame, the padding and the box of code, for read-only text inside something else (an answer in a chat).
- `Block::start` keeps the number a list starts at; only its first item's counts.

## Data views

### ValueView

- `ValueView` (`components/value_view.rs`, GPUI-free parts in `value_view/{detect,json,bytes}.rs`) is stateful and decodes once in `rebuild` (on `set_value`/`set_kind`/`set_pretty`), never per frame: text becomes `Line`s with `json::tokens` colors painted through `StyledText::with_highlights` (so wrapping works), bytes stay an `Rc<[u8]>` drawn as hex rows by a `VirtualList`; wrapped text uses a `VariableList`, unwrapped a `VirtualList`.
- The `Editor` has no read-only mode, which is why the viewer doesn't embed one.
- Pretty JSON folds: `json::blocks` pairs each line `pretty` ends with `{` or `[` with the line its closer starts (by depth), `rows` lists the lines outside folded blocks (both the wrapped and unwrapped lists count `rows`, `render_line` maps a row to its line), and every text line starts past a chevron margin (`LINE_HEIGHT` wide), folding or not, so kinds line up; blocks pair on whole lines and map to rows where long lines split (opening on a line's last row, closing on the closer's first); a fold splices only its block's rows (`visible`), so the list keeps its scroll; `pretty_json` (its `json::pretty`) is exported for apps that show JSON elsewhere (an editor); a split line is coloured as one (its whole line's tokens cut to each row), so a long string stays a string; JSON shown as written folds nothing.
- Its text, a dump's hex and `JsonText`'s lines (an app's cards share one selection, `set_texts`, inside its `area`) are selected through `value_view/select.rs`'s `TextSelection` (ends as line and byte, so folding and scrolling keep them; new lines drop it, but `replace_value` finds it again by the lines around, `moved`; a drag held outside scrolls on a timer; `area` takes the mouse and `edit::Copy`/`SelectAll`, `line` paints the marked part and records its layout for hit testing), a long line's rows joined again when copied (`Line::continues`).

### DiffView

- `DiffView` (`components/diff_view.rs`) is stateful; everything it decides is GPUI-free in `diff_view/`: `myers.rs` (Myers O(ND) with the common prefix and suffix trimmed first; a middle that needs more than 1,500 edits becomes one deletion plus one insertion, which bounds the `trace` memory at about 1,500² numbers), `rows.rs` (the edit script as `Row::Same`/`Row::Changed`: split pairs a block's deleted and added lines through a `Pairing` closure, unified lists deleted then added; `items` hides unchanged rows beyond `context` as `Item::Fold`, keyed by the fold's first row in `expanded`, and leaves stretches under four rows open), `pairing.rs` (a block's lines matched by word similarity with a small DP, falling back to position past 40,000 line pairs) and `inline.rs` (word-level marks inside a pair, skipped when over 60% of a line changed).
- Folds, current change and rows are rebuilt together by `rebuild` (a layout or whitespace change drops opened folds); rows render through a `VirtualList` of equal-height rows, lines are cut at the pane's edge, and `StyledText::with_highlights` paints the word marks.
- `ignore_whitespace` diffs normalized line keys but shows the original lines.

### RowDiffView

- `RowDiffView` (`components/row_diff.rs`, comparison in `row_diff/compare.rs`, GPUI-free) is stateful.
- `compare` matches rows with a `HashMap` from the key cells (joined with `\u{1}`) to a queue of old rows, so duplicate keys pair first with first; the result lists the new set's rows in order with removed rows placed after the matched row that preceded them in the old set (`after` buckets, `first` for those before any match), so unsorted sets still read sensibly.
- Columns are matched by name into `ColumnInfo` (old and new position); only shared columns decide `Same` vs `Changed`, and `cell` gives a cell's (old, new) text with `None` for the side that lacks the row or column.
- `keyed` is false when no key was given or a key column is missing from either set (rows then match by position).
- `load` lists only changed rows unless `show_unchanged`, `starts` marks blocks of consecutive changed rows (what Alt+Down steps through), and column widths are measured once in characters (monospace, bounded at 40).
- The grid is its own `VirtualList` rows inside an `overflow_x_scroll` container, like `Table`'s, and cells are drawn by the shared `value_view::cell_text` (NULL muted italic, line breaks as `⏎`), which `Table` uses too.
- NextChange/PreviousChange are `DiffView`'s actions, bound again under the `RowDiffView` key context.

### Console

- `Console` (`components/console.rs`, `ConsoleEvent`) is stateful.
- `console/log.rs` is GPUI-free: an entry is split at line breaks into `Row`s (one `VariableList` item each, so rows are single-line and never wrap), kept under a row capacity; `visible` holds the sequence numbers of rows passing the level/text filter, so a push or a trim adjusts the list with `splice` (`Pushed { added, removed }`) and only a filter change resets it.
- A text filter keeps whole entries (any row matching), so a multi-line error doesn't lose its continuation.
- Following the end is GPUI's `FollowMode::Tail` through `VariableListState::follow_tail`/`pause_tail` (it resumes when the user scrolls back to the bottom); `reset` forgets it, so `resync` reapplies it.
- Links are byte ranges into the text (`LogLine::link` drops ones off a character boundary or overlapping) and are cut and rebased per row.
- The time and level columns are padded strings (the font is monospace), so continuation rows align with spaces.
- Up/Down reach the console from the command line through the input's own `input::Up`/`Down` actions (single-line inputs `cx.propagate()` them); the console propagates them again when there is no history, and Escape when the line is empty.
- `set_text` on an input emits nothing, so only the user's typing (`InputEvent::Change`) ends history browsing.

### Console: line selection

- Console line selection (`console/select.rs`) is by *entry* number, `(anchor, head)` in `Console::lines`, because entries only grow along the rows: `Log::first_visible_from` is a binary search over the visible rows, so the selected rows are those with an entry between the two ends, whatever the filter hides, and moving the head to `neighbor_entry` skips hidden entries.
- The log area has its own key context (`ConsoleLog`) and focus handle (a tab stop), so ⌘C/⌘A/Up/Down/Escape act on lines only when a row was clicked and the input's own copy and history keys keep working while it has focus.
- The copied text is built by `row_line`, not read back from the screen: time and level only on the entry's first row, the rest indented past the level column.

### Console: tab completion

- Console tab completion (`console/complete.rs`, GPUI-free): the app's completer returns whole input texts, the first Tab extends to their common prefix (a lone candidate is the whole answer) and later Tabs step through them, and the run is continued only while the input still holds the text it last put there, so any edit starts over (`set_text` emits nothing, so the console's own writes don't reset it).
- The `Complete` actions are bound under the `Console` key context and `cx.propagate()` when there is nothing to do, so `Root`'s focus traversal still gets Tab; a test window without `Root` inserts the tab character instead.

### QueryHistory

- `QueryHistory` (`components/query_history.rs`, rules in `query_history/model.rs`, GPUI-free) is stateful and owns its search `TextInput`.
- `lines` flattens the filtered entries into `Line::Heading`/`Line::Entry(index)` (newest first, equal times by larger id) for one `VirtualList` of equal-height rows, so a heading takes a full row; the selection is the entry *id*, and up/down walk the lines skipping headings (`neighbour`).
- "Today" is relative to the `now` the app gives (`set_now`), so a long-running app refreshes it.
- The star's click handler calls `stop_propagation` so it doesn't also select the row; removing the selected entry moves the selection to the next one down (else up).

### FilterBuilder

- `FilterBuilder` (`components/filter_builder.rs`, rules in `filter_builder/model.rs`, GPUI-free) is stateful.
- Nodes have ids the model hands out and never reuses; the view keeps a `Boxes` pair of `TextInput`s per condition in a map by id, made lazily in `render` (inputs need a window), dropped when the id leaves the tree (`ids()`), and their subscriptions live in the same struct so they go together.
- Typing writes through `set_value`/`set_upper`; `set_text` is used only by `push_condition`, which sets the model first so the echo changes nothing.
- `flat(true)` lays one level out as a filter bar: each row is led by "Where" or its `FilterCondition::join` (AND / OR to the row before, AND binding tighter, as in SQL; ignored in a tree) and has − and +; the first row ends with Clear (which applies and leaves one empty row) and Apply.
- `push_condition`, `set_join`, `remove` and `focus_first_value` let the app fill and focus it.
- `FilterKind::Spatial` offers text operators and `FilterOp::InArea` (a box as `west south, east north`), its default still Contains.
- All edits go through `FilterBuilder::edit(cx, |model| changed)`, which emits `Change` only when the model reports a change.
- `pruned()` is what an app filters with; `describe()` is for display and tests, not an SQL writer (quoting and dialects are the app's).

### ExportPanel

- `ExportPanel` (`components/export.rs`, encoders in `export/encode.rs`, GPUI-free) only collects choices and shows progress; the app runs the export and calls `set_progress`/`finish`/`cancelled`/`fail`.
- `RowEncoder::row` returns a piece of text that may be empty (SQL batches rows until `rows_per_insert`), so write only non-empty pieces, and call `finish` for the tail (the closing `]` of a JSON array, the last partial batch); a cancelled run skips it.
- Cells are `NULL_CELL` for NULL; a value is written bare as a number only if it fits the JSON number grammar (`is_number`: no leading zeros, `+`, trailing dot, or `NaN`), otherwise as a string.
- The delimiter box takes `\t` or `tab` for a tab (`parse_delimiter`).
- `ExportPanel::geo_json(true)` adds `ExportFormat::GeoJson`: a `FeatureCollection`, a feature per row, the first `CellKind::Geometry` column's text (a GeoJSON geometry the app wrote) as its geometry, the rest as properties.
- `ExportFormat::Markdown` streams a table (pipes and backslashes escaped, line breaks as `<br>`, NULL empty); `ExportFormat::Svg` keeps up to `SVG_MAX_ROWS` rows to size its columns and writes the whole picture in `finish` (`encode/svg.rs`: `ExportOptions::svg`, an `Arc<SvgLook>` of CSS colours and a monospace font the panel fills from the theme, cells cut at 40 characters, numbers to the right, a last line counting the rows left out).
- `svg_look(cx)` is that look from the theme (`SvgLook::of(colors)`; its default the light theme's).

### ImportPanel

- `ImportPanel` (`components/import.rs`; `import/{parse,json,map}.rs` are GPUI-free) reads text it is given (`set_source`), never files; rows the app read itself from a format it doesn't know come in as `ImportData` with `set_data(data, format)`, shown as they are with the format named and no format controls.
- `read` yields an `ImportData` whose rows all have exactly `columns.len()` cells (short CSV rows padded with `NULL_CELL`, long ones cut, both counted in `ragged`); JSON columns are the keys in order of first appearance, `null` is NULL, other values become their text (numbers as written, nested values compact JSON).
- The CSV record splitter keeps quoted line breaks, skips blank lines (but not a quoted empty value) and reports an unclosed quote with its line.
- `auto_map` runs an exact-name pass before the loose one so `Name` doesn't steal `name`'s column; `assign` clears any other source holding the target, which is why the UI can't map two sources to one column.
- A change of format, delimiter, header or NULL text re-reads the text and re-maps from scratch.

## Pictures

### Charts

- Charts (`components/chart/`) are stateless: `LineChart`, `AreaChart`, `BarChart` and `ComposedChart` share `Cartesian` (`cartesian.rs`; each series has a `Mark`, bar or line, and lines in a composed chart run through band centers), `PieChart` lives in `pie.rs` (its `PieSlice` doubles as `RadialBar`), `RadialChart` in `radial.rs`, and all share `Common` options (`common_builders!(path.to.common)`), the legend and tooltip (divs over a `canvas`) and a keyed `ChartState` (hovered category, pointer, picked series, reveal start).
- Ring sectors (pie, radial) come from `paint::ring_sector`.
- Keyboard: `chart_state` gives every chart a tab-stop focus handle; `frame` tracks it under the `Chart` key context (arrows/Home/End/Escape, unused keys `cx.propagate()`), and each painter calls `set_anchors` with a tooltip point per item, so the keyboard reuses `hover` and the tooltip.
- The dotted/lines fills can't be clipped to a path in GPUI, so they're built per column from `curve::y_at` on the top and bottom lines.
- The math is GPUI-free: `scale.rs` (nice ticks, stacking, number format) and `curve.rs` (d3's curves flattened to polylines, and dashing with a phase, because `PathBuilder` has no dash offset).
- Series colors default to the `chart_1`..`chart_5` tokens.
- The tooltip is `deferred` so neighbors don't cover it; the reveal and marching dashes use `request_animation_frame` and stop with reduced motion; pie hit-testing uses the final angles, not the animated ones.
- Circles in charts (dots, pies) are shapes, not corner radii.

### ChartPicture

- `ChartPicture` (`chart/picture.rs`) writes a line, bar or pie chart as SVG for saving or copying it: built on the UI thread (the theme's chart colours and `svg_look`), written anywhere (`svg`, `png` through `svg_to_png`), a fixed 800×450 with the canvas's `Scale::nice` ticks and `format_number`; the canvas charts have no export of their own.

### ShapeView

- `ShapeView` (`components/shape_view.rs`) is stateless: `ShapeViewPart` points, lines and polygons in their own units (x east, y north), drawn with one scale for both axes, centred and north up, on no map (offline), over the chart painters (`chart::paint`); a polygon is one fill path with its holes turned to wind against the outer ring (data needn't), so holes stay empty under either fill rule; non-finite positions are dropped.
- `Fit` holds the mapping, tested without a window.

### ShapeMap

- `ShapeMap` (`components/shape_map/`) is stateful: `ShapeFeature`s (a caller's id and `ShapeViewPart`s, a row's shape) on one view, fitted at first, panned by dragging or scrolling, zoomed by pinch, Cmd/Ctrl+scroll or its corner's buttons (zoom, Fit, Zoom to the selection), within `ZOOM_RANGE` of the fit; a press that doesn't move emits `ShapeMapEvent::Picked` (the feature under it by `hit.rs`: a dot over a line over an area, holes left out; Shift or Cmd/Ctrl to extend), the caller answers with `set_selected`, drawn last in `chart(1)` and bolder.
- It paints with `ShapeView`'s `paint_part`, `Fit` and `Extent`.
- `set_area_tool(Some(tooltip))` adds a `Toggle` that arms the next drag to draw a box instead of panning (a rubber band in `ring`, crosshair cursor), emitted as `ShapeMapEvent::Area { min, max }` in the shapes' units, then disarmed.
- `set_geographic(true)` takes the features as longitude and latitude, drawn in Web Mercator with y kept in degrees (`globe.rs`: `project`/`unproject`, the world a 360-wide square). Boxes and picks are still in degrees, and zooming out reaches the whole world.
- **Land** (`set_outlines(MapOutlines)`, `outlines.rs`): polygons and border lines, projected once and shared. It is cut into a 6×6 grid of pieces, each one fill path and one path of edges, so only the pieces in view are drawn. GPUI's cost is per edge of a path on every paint, so points closer than `MIN_STEP` are dropped and the lines are `chart::paint::ribbons`: two edges a point, where `PathBuilder::stroke` makes about seven.
- `Land` keeps its points for one scale, size and set of colours, and moves them as it paints a pan. A zoom, a resize or a long pan draws the last ones stretched (`Placement`) while a `Build` runs on the background executor and `Land::built` takes its points. The first are made in the paint, so the land shows at once.
- Stretched lines are stroked again at their own width, so coasts don't thicken.
- **Tiles** (`set_tiles(Some(MapTiles))`): the caller's async fetch of a `Tile`, awaited on the UI thread without holding a thread, so the caller does the work on its own. `TILES_AT_ONCE` run at a time, nearest the middle first; a failure is asked again after `TILE_RETRY`, and up to `TILES_KEPT` are kept.
- `MapTiles`' equality is its fetch's identity: setting the same source again keeps its tiles, and a tile from a replaced source is dropped.
- Tiles arriving within `TILE_BATCH` repaint once. They are drawn a pixel over their neighbours, so no seams show, and dimmed on a dark theme.
- **One `Scene` per render** (`scene.rs`) is drawn by both the window and the saved picture, so the two can't differ.
- **Picture** (`picture.rs`): `picture(cx)` takes a `MapPicture`, which is `Send`, so its `svg()` and `png(scale)` run off the UI thread. The toolbar's Save as image emits `ShapeMapEvent::SaveImage`, and the app writes the file.
- **Print layout** (`layout.rs`): `MapPicture::layout(&MapLayout)` lays the view on a page with a title, north arrow, legend and credits, and a scale bar for geographic features. The `MapPage` is written by `svg()`, `png(dpi)` or `pdf()`. The toolbar emits `ShapeMapEvent::SaveLayout`.
- The map never goes online itself.

### Erd

- `Erd` (`components/erd.rs`, `ErdEvent`) is stateful.
- Geometry is GPUI-free in `erd/layout.rs`: table sizes come from character counts (the theme font is monospace, advance 0.6em), so rows line up with relation anchors without measuring; `auto_layout` is a longest-path layering capped at n rounds (cycles end); `route` flattens a cubic into a polyline so `chart::paint::stroke`/`stroke_dashed` draw it; `marker` gives the crow's-foot segments.
- Everything is painted in one background `canvas` (`erd/scene.rs`), not divs: dot grid, relations, labels, then the tables in view at `pan + world * zoom` (their 1px border doesn't scale, which `view_rect` accounts for).
- Keep primitive counts low, since each costs an insert in GPUI's scene bounds tree: each table is painted inside its own `paint_layer` (one insert per table), and many small rects (grid dots, low-detail bars, minimap) are quads in one layer.
- A built `Path` can't be moved, and GPUI works through every edge of it on each paint: a `scene::Batch` keeps its lines as points and builds the path as it paints, its lines as `ribbons`. Rects and 1px dots are quads, never paths.
- Dashed and flowing lines stay solid from the table edge to past the marker (`split_ends`), so the dashes don't run through it.
- Text is shaped once at `FONT` and its glyphs are placed scaled with `paint_glyph` (monospace), so zooming doesn't re-shape.
- Below `DETAIL_ZOOM`, tables draw bars instead of text and icons, and relations draw no markers.
- Plain relations are batched into a few shapes in `LinkCache`, built without the pan over a region wider than the view; panning moves them, a zoom in progress scales them (within 80%–125%), and the lit relations are drawn over them each frame.
- The minimap's rects are cached in `MiniCache`.
- `layout_gen` bumps whenever routes change and keys both caches.
- The canvas inserts a hitbox per table in view and registers window mouse listeners for hover (`hover_at`), presses and right-clicks, picking the last hovered hitbox (topmost); while a drag runs it also registers window-wide mouse move/up listeners (like `ScrollArea`).
- The first fit runs from that canvas through `cx.defer` (frame callbacks never fire in the headless snapshot).
- Table presses `stop_propagation` (the canvas's listeners run before the root's, which registers its own before painting children) and focus the diagram themselves, so the background doesn't start a pan; so does the zoom-controls bar.
- Routes are made in world units by `layout::route` (per `ErdLineStyle`; step styles and blocked curves use `orthogonal`, a bend-penalized search over the lines through the stub ends and the tables' inflated edges, limited to tables within `REACH`) and cached in `RouteCache`; after a move only links touching a moved table or `affected` by its old/new rect are rerouted.
- `zoomed_route` maps them to the screen without the pan (`+1` for the border, ends nudged onto it).
- A press on a table picks the column under it with `column_at`; `lit_link` decides highlights from `focuses`: the selected column/table (`select_focus`, pinned by a click) plus the hovered table and the column row under the pointer (`hover_focus`, tracked with `column_at` on mouse move and mouse down; the title means the whole table).
- Both stay lit together.
- GPUI reports no hover after keyboard input until the mouse moves.
- `set_loading(true)` renders a separate placeholder tree (pulsing cards, no handlers or key context); turning it off, and the first `set_tables` of a diagram that opened empty, set `fit_pending`, and nothing is drawn until that fit runs.
- `export.rs` writes the SVG from the same geometry (icons inlined from the bundled SVGs) and rasterizes it with `resvg` (already a GPUI dependency) using the bundled fonts (`assets::FONTS`).

### SVG, PDF and quoting helpers

- `components/quoting.rs` holds the SQL identifier quoting (`Quoting`, the row diff's and the SQL export's) and `json_string` (the export's and the import's), so neither depends on the other; `components/svg.rs` holds what every SVG shares (the ERD's, exported rows', the map's): `escape`, `css`, `paint` (a fill or stroke attribute), `path_data`, and `svg_to_png(svg, scale)`, rendering to a PNG with the bundled fonts (read once), GPUI-free, so off the UI thread.
- `components/drawing/` is a picture as marks (`Drawing`: `Mark::Rect`, `Path` of `Subpath`s, `Dot`, `Text` with `Anchor` and `Weight`, `Image`, `Group` moved and clipped), written as SVG (`svg.rs`, and a PNG from it) or a one-page vector PDF (`pdf.rs` over `pdf-writer`: flipped once so marks keep top-left coordinates, the JetBrains Mono faces used embedded whole as `Identity-H` CID fonts with a `ToUnicode` map, images decoded and embedded with an alpha soft mask, opacity through graphics states); `text_width` measures text as both lay it out.
- The map's picture and print layout draw through it.

## Shared machinery

### Drag and drop

- Lists that drag share `components/dnd.rs`: `DragSourceExt::drag_source(payload, label)` starts a drag (the payload names its owner, a list's id or an entity id, so lists never take each other's rows) and shows a `DragGhost`; `DropZoneExt::drop_zone::<T>(accept, over, drop)` makes an element a target (the payload must be `Clone`; `over` only runs for the element the pointer is inside, since GPUI sends `on_drag_move` to every element); `drop_line` is the 2 px indicator; `zone`/`halves` (pure, in `dnd/place.rs`, along any axis) turn the pointer into `DropPlace` Before/Into/After, the exact middle counting as before.
- Indicators draw only while `cx.has_active_drag()`.
- Drop handlers that need the view capture `cx.entity()` and `update` it, since the helper takes plain closures.
- `TabBar` still has its own tab drag.
