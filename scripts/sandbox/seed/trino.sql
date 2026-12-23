-- Trino's shop, in its memory catalog: the sample shop without keys (no
-- connector of Trino's has them), and a row of each common type.
CREATE SCHEMA IF NOT EXISTS memory.shop;
CREATE TABLE memory.shop.customers (
    id INTEGER NOT NULL,
    name VARCHAR(100) NOT NULL,
    email VARCHAR(200),
    city VARCHAR(100)
);
CREATE TABLE memory.shop.products (
    id INTEGER NOT NULL,
    name VARCHAR(100) NOT NULL,
    price DECIMAL(10, 2) NOT NULL
);
CREATE TABLE memory.shop.orders (
    id INTEGER NOT NULL,
    customer_id INTEGER NOT NULL,
    product_id INTEGER NOT NULL,
    quantity INTEGER NOT NULL,
    note VARCHAR(200)
);
INSERT INTO memory.shop.customers VALUES
    (1, 'Ayu Lestari', 'ayu@example.com', 'Jakarta'),
    (2, 'Budi Santoso', 'budi@example.com', 'Bandung'),
    (3, 'Chloé Martin', NULL, 'Lyon'),
    (4, '山田 太郎', 'taro@example.jp', 'Tokyo'),
    (5, 'Dewi Kartika', 'dewi@example.com', NULL);
INSERT INTO memory.shop.products VALUES
    (1, 'Kopi Gayo 250g', 89000.00),
    (2, 'Teh Melati', 25000.50),
    (3, 'Corgi mug', 120000.00);
INSERT INTO memory.shop.orders VALUES
    (1, 1, 1, 2, NULL),
    (2, 1, 3, 1, 'gift wrap'),
    (3, 2, 2, 5, NULL),
    (4, 4, 3, 1, 'お願いします'),
    (5, 5, 1, 1, NULL);
CREATE TABLE memory.shop.kinds AS
SELECT
    true AS flag,
    TINYINT '7' AS tiny,
    BIGINT '9007199254740993' AS big,
    REAL '1.5' AS real_value,
    DOUBLE '2.25' AS double_value,
    DECIMAL '12345678901234567890.12' AS money,
    'text' AS text_value,
    X'00FF' AS bytes,
    DATE '2026-11-03' AS day,
    TIMESTAMP '2026-11-03 10:20:30.123' AS moment,
    ARRAY[1, 2] AS list,
    MAP(ARRAY['a'], ARRAY[1]) AS dict,
    CAST(ROW(1, 'x') AS ROW(n INTEGER, s VARCHAR)) AS pair,
    JSON '{"a": [1, 2]}' AS doc,
    UUID '12151fd2-7586-11e9-8f9e-2a86e4085a59' AS id,
    CAST(NULL AS VARCHAR) AS nothing;
