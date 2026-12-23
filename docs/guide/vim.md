# Vim mode

Vim's keys wherever you edit SQL or JSON.

Turn it on in **Settings › Editor › Vim mode**. It has normal, insert, replace, visual, visual line and visual block modes.

## What works

| Kind | Keys |
| --- | --- |
| Operators | `d` `c` `y` `>` `<` `gu` `gU` `g~` `gc`, with counts and motions |
| Text objects | `iw` `ip` `i(` `i{` `i[` `i"` `it` and their `a` forms |
| Surround | `ys` `yss` `cs` `ds`, and `S` in visual mode |
| Registers | `"a` to `"z`, `"0` to `"9`, `"_`, and `"+` for the system's clipboard |
| Macros | `q` to record, `@` to play |
| Marks and jumps | `ma`, `'a`, `Ctrl+O`, `Ctrl+I` |
| Search | `/` `?` `n` `N` `*` `#` |
| Repeat and undo | `.` `u` `Ctrl+R` |

Search patterns are Vim's, with `\v` for the plainer kind. Case counts only once you type a capital.

## Commands

| Command | What it does |
| --- | --- |
| `:s/old/new/g`, `:%s` | Replace |
| `:g/pattern/`, `:v/pattern/` | Run a command on the lines that match, or don't |
| `:sort`, `:d`, `:y`, `:m`, `:t`, `:j` | Sort, delete, yank, move, copy and join lines |
| `:normal` | Play normal mode keys |
| `:w`, `:q`, `:wq` | Save, close, or both |
| `:set nu`, `rnu`, `wrap`, `tw`, `ts`, `hls` | Change an option |
| `:nnoremap` and its family | Map keys. Space is the leader |

Options and mappings you type last as long as the editor does. Kagi doesn't read your `.vimrc`.

## Escape with suggestions open

`Escape` closes the suggestions and goes to normal mode at once. `Ctrl+E` only closes them, and you stay in insert mode.
