# Table structure

Change columns, indexes and keys, and see the `ALTER` statements before they run.

Open a table and switch from **Data** to **Structure**.

## Change it

1. Edit a column's name, type, default or whether it can be NULL, right in its row.
2. Use **Add column**, **Add index** or **Add foreign key**, or select rows and drop them.
3. Use **Primary key** to choose the key's columns.
4. Press **Apply**. Kagi shows the statements first.

The question says whether the statements run in one transaction, as they do on PostgreSQL: if one fails, none is kept. MySQL and MariaDB keep each statement as it runs, so the ones before a failure stay.

What can be changed depends on the database. SQLite can't add a foreign key to a table in place, for example, and Kagi says so instead of trying.

## See or edit a definition

**Show definition** in the sidebar's menu opens the statement behind a table, view or function.

## Compare two schemas

Choose **Compare schemas** with `Cmd+P` (`Ctrl+P`), then pick a source and a target from any open connections. Kagi lists what differs and gives you the SQL that brings the target in line, to look over and run yourself.

Pick a table to compare its rows in the same way.

## Who's connected

**Server activity** in the connection's menu lists what the server is running, where the server can say. From there you can cancel a query or end a session. **Users & roles** lists who may sign in.
