# Query

Write a statement, run it, and work with the rows it returns.

Press `Cmd+T` for a query tab. On Windows and Linux, `Cmd` is `Ctrl`.

## Run

| Keys | What runs |
| --- | --- |
| `Cmd+Enter` | The statement at the cursor, or the selection |
| `Cmd+Alt+Enter` | Every statement in the tab, in turn |
| `Cmd+Shift+Enter` | Explain: the statement's plan, as a tree |
| `Cmd+.` | Stops the running query |

When a script fails, Kagi stops there or runs the rest: **Settings › Data › When a script fails**.

A tab shows at most 1,000 rows, and the bar under it says when a result is cut. Change the number in **Settings › Data › Query rows**.

## Complete and check

Suggestions come from your schema as you type: tables, columns, the server's own functions, and whole joins after `JOIN`, along the foreign keys. `Ctrl+Space` asks for them.

Syntax errors are underlined in red, and tables or columns the schema doesn't have in yellow. The check runs on your computer, without asking the server.

MongoDB, Redis, Elasticsearch and the message brokers have suggestions for their own commands.

## Parameters

Write `:name` or `$1` in a statement and Kagi asks for the value before it runs. A number, `NULL`, `true` or `false` is used as it is, and anything else as text. Put a value in single quotes to make it text.

## Snippets

Type a trigger, then `Tab`:

| Trigger | Becomes |
| --- | --- |
| `sel` | Select rows |
| `cnt` | Count rows |
| `join` | A join |
| `cte` | A common table expression |
| `ins`, `upd`, `del` | Insert, update, delete |
| `ups` | Insert or update, where the database has it |
| `ct` | Create a table |

Write your own in **Settings › Snippets**. `$0` marks where the cursor goes.

## Results

- **Edit** the rows of a query that reads one table with its primary key, as in [a table](browse-and-edit.md). When a result can't be edited, the bar under it says why.
- **Find** in them with `Cmd+F`.
- **Chart** them: **Grid | Chart** under the rows, then bar, line, pie or number. A chart draws the first 500 rows.
- **JSON** shows them as one array.
- **Export** them with `Cmd+Shift+E`.

## Keep

- `Cmd+Alt+S` saves a query by name; find it again with `Cmd+P`.
- `Cmd+S` saves the tab to a `.sql` file, and `Cmd+O` opens one.
- `Cmd+Y` opens the history: what you ran on this connection, when, and how long it took. It keeps the last 1,000 besides your favourites. On Windows and Linux the keys are `Ctrl+Shift+H`.

## Transactions

Each statement commits as it runs, unless you begin a transaction. To make every change wait, set **Commit** to manual in the connection's form: then `Cmd+Alt+Y` commits and `Cmd+Alt+Z` rolls back.

Kagi asks before an `UPDATE` or `DELETE` with no `WHERE`, and before a `DROP` or `TRUNCATE`. **Settings › Warnings** has a switch for each.
