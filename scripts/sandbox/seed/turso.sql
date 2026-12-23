-- The sandbox's sample notes app for a libSQL server (Turso's).
CREATE TABLE authors (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    email TEXT NOT NULL UNIQUE,
    joined TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE notes (
    id INTEGER PRIMARY KEY,
    author_id INTEGER NOT NULL REFERENCES authors (id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    body TEXT,
    pinned INTEGER NOT NULL DEFAULT 0,
    cover BLOB
);
CREATE INDEX notes_by_author ON notes (author_id);
INSERT INTO authors (id, name, email) VALUES
    (1, 'Sari', 'sari@example.com'),
    (2, 'Kenji', 'kenji@example.com'),
    (3, 'Amélie', 'amelie@example.com');
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300)
INSERT INTO notes (author_id, title, body, pinned)
SELECT i % 3 + 1, 'Note ' || i, 'Written on day ' || i || ' of the year.', i % 17 = 0 FROM n;
CREATE VIEW pinned_notes AS
SELECT notes.id, authors.name, notes.title FROM notes JOIN authors ON authors.id = notes.author_id
WHERE pinned;
