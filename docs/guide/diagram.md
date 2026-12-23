# Schema diagram

See the tables of a schema and how they connect, on one canvas.

Press `Cmd+Shift+D`, or `Ctrl+Shift+D` on Windows and Linux. The diagram is drawn from the database's own foreign keys.

## Move around

- Drag the canvas to pan and pinch to zoom. **Fit** brings every table into view.
- Drag a table to where it reads best.
- **Arrange** lays everything out again, and forgets where you dragged things.

## Change the look

| Button | What it does |
| --- | --- |
| Minimap | Shows a map of the whole diagram in the corner |
| Flow | Animates each relation toward the table it references |

The shape of the lines is in **Settings › Data**, under Diagram.

## Save it

**PNG** saves a picture, and **SVG** a drawing that stays sharp at any size.

If a schema declares no foreign keys, its tables stand apart: a diagram has nothing to connect them with.
