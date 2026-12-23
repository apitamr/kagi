-- The sandbox's sample analytics for Apache Doris: products in a
-- unique-key table (edited like any table), page views in a duplicate-key
-- one and daily totals in an aggregate one (both read only).
CREATE DATABASE IF NOT EXISTS shop;
USE shop;
CREATE TABLE IF NOT EXISTS products (
    id INT NOT NULL,
    name VARCHAR(100) NOT NULL,
    price DECIMAL(10, 2) NOT NULL,
    tags ARRAY<STRING>
) UNIQUE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 1
PROPERTIES ('replication_num' = '1');
CREATE TABLE IF NOT EXISTS page_views (
    at DATETIME NOT NULL,
    path VARCHAR(50),
    city VARCHAR(50),
    ms INT
) DUPLICATE KEY(at) DISTRIBUTED BY HASH(at) BUCKETS 1
PROPERTIES ('replication_num' = '1');
CREATE TABLE IF NOT EXISTS daily_views (
    day DATE NOT NULL,
    path VARCHAR(50) NOT NULL,
    views BIGINT SUM DEFAULT '0'
) AGGREGATE KEY(day, path) DISTRIBUTED BY HASH(day) BUCKETS 1
PROPERTIES ('replication_num' = '1');
INSERT INTO products VALUES
    (1, 'Kopi Gayo 250g', 89000.00, ['coffee', 'aceh']),
    (2, 'Teh Melati', 25000.50, ['tea']),
    (3, 'Corgi mug', 120000.00, []);
INSERT INTO page_views
SELECT
    DATE_SUB(NOW(), INTERVAL number MINUTE),
    ELEMENT_AT(['/', '/products', '/cart', '/checkout'], number % 4 + 1),
    ELEMENT_AT(['Jakarta', 'Bandung', 'Tokyo', 'Lyon'], number % 4 + 1),
    number % 900 + 50
FROM numbers("number" = "5000");
INSERT INTO daily_views SELECT DATE(at), path, 1 FROM page_views;
