# Import and export

Bring rows in from a file, or write them out to one.

## Import into a table

1. Open the table and press **Import** in its toolbar.
2. Pick the file.
3. Check which of its columns goes into which of the table's, then import.

| File | What comes in |
| --- | --- |
| CSV | A row for each line |
| JSON | An array of objects, or one object on each line |
| GeoJSON | A row for each feature, its shape in the spatial column |
| Shapefile | A `.shp` with its `.dbf` beside it, or a `.zip` holding both |
| GeoPackage | The layer named like the table, or the first |
| KML, KMZ | The placemarks |

The table has to exist first. The rows go in together: if one is refused, nothing is imported.

A read-only connection refuses an import, and one that asks before changes asks here too: see [safe mode](first-connection.md#mark-production).

## Export rows

Press `Cmd+Shift+E` (`Ctrl+Shift+E`) in a table or over a query's results. Choose what to write: this page, the selected rows, or every row that matches the filters.

| Format | Good for |
| --- | --- |
| CSV | Anything that reads tables |
| Excel | A workbook, with numbers as numbers and `007` kept as text |
| JSON | An array, or one object on each line |
| SQL inserts | Running somewhere else |
| Markdown | Notes and pull requests |
| SVG | A picture of the grid, up to 1,000 rows |
| GeoJSON | Rows with shapes |

A whole table is read a page at a time while the file is written, so it doesn't have to fit in memory.

To copy a whole database instead, see [backup and restore](backup-restore.md).
