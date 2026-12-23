# Browse and edit data

Open a table, narrow it down, and change its rows like a spreadsheet's.

Double-click a table in the sidebar. On Windows and Linux, `Cmd` is `Ctrl`.

## Find rows

- `Cmd+F` opens the filter: pick a column, a condition and a value. The server does the filtering, over the whole table.
- `Cmd+Alt+F` searches only the page you see.
- Click a column's header to sort by it.
- `Cmd+J` jumps to a column by name.
- `Cmd+R` reads the rows again.

The strip over the rows shows the SQL the page is read with. Change it and press **Run** to see your own query in its place.

## Follow a link

A foreign key's cell has an arrow that opens the row it points to. `Cmd+[` brings you back, and `Cmd+]` goes forward again; on Windows and Linux use `Alt+Left` and `Alt+Right`.

A fainter arrow is a guess, from a name such as `user_id`, where the database declares no key.

## Change rows

1. Type in a cell, paste into it, or select several and fill them down with `Cmd+D`.
2. Double-click the empty space under the rows to add one, or use **Delete rows** to mark some to go.
3. Press **Review** to see each row before and after, or the exact statements.
4. Press **Apply**, or `Cmd+S`.

Nothing reaches the database before that. `Cmd+Z` undoes a change that waits; Discard drops them all.

Applying is one transaction where the database has them: either every change is saved or none is. A few can't promise that, such as Elasticsearch, CrateDB and object storage. There Kagi says which changes went through and keeps the rest waiting.

A table needs a primary key for its rows to be edited. [Table structure](structure.md) shows how to add one.

## See a whole value

- `Cmd+Alt+V` opens the cell's value beside the rows. JSON folds.
- `Cmd+Alt+R` shows the selected row down the side, as fields or JSON.
- **Table | JSON** under the rows shows the page as JSON, which you can edit too.

## Copy

`Cmd+C` copies the selected cells. Right-click and choose **Copy as** for CSV, JSON, Markdown, SQL `INSERT`s, a `WHERE … IN (…)` list or an image.

## Files in a bucket

A bucket of S3, R2 or MinIO opens as folders and files. Double-click a file to preview it, and use the toolbar to upload, download, make a folder or delete.

## Shapes on a map

A table with spatial columns has **Grid | Map | Split** under its rows. The land and borders are built in. Streets come from OpenStreetMap, only if you turn on **Settings › Data › Street map**.
