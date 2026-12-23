-- The sandbox's sample events for ClickHouse.
CREATE DATABASE IF NOT EXISTS shop;
CREATE TABLE shop.page_views (
    at DateTime,
    path String,
    city LowCardinality(String),
    ms UInt32
) ENGINE = MergeTree ORDER BY at;
INSERT INTO shop.page_views
SELECT
    now() - number * 60,
    ['/', '/products', '/cart', '/checkout'][number % 4 + 1],
    ['Jakarta', 'Bandung', 'Tokyo', 'Lyon'][number % 4 + 1],
    rand() % 900 + 50
FROM numbers(10000);
