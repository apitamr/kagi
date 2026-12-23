-- The sandbox's sample shop, in SQL every relational engine here takes.
CREATE TABLE customers (
    id INT PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    email VARCHAR(200),
    city VARCHAR(100)
);
CREATE TABLE products (
    id INT PRIMARY KEY,
    name VARCHAR(100) NOT NULL,
    price DECIMAL(10, 2) NOT NULL
);
CREATE TABLE orders (
    id INT PRIMARY KEY,
    customer_id INT NOT NULL REFERENCES customers (id),
    product_id INT NOT NULL REFERENCES products (id),
    quantity INT NOT NULL,
    note VARCHAR(200)
);
INSERT INTO customers VALUES
    (1, 'Ayu Lestari', 'ayu@example.com', 'Jakarta'),
    (2, 'Budi Santoso', 'budi@example.com', 'Bandung'),
    (3, 'Chloé Martin', NULL, 'Lyon'),
    (4, '山田 太郎', 'taro@example.jp', 'Tokyo'),
    (5, 'Dewi Kartika', 'dewi@example.com', NULL);
INSERT INTO products VALUES
    (1, 'Kopi Gayo 250g', 89000.00),
    (2, 'Teh Melati', 25000.50),
    (3, 'Corgi mug', 120000.00);
INSERT INTO orders VALUES
    (1, 1, 1, 2, NULL),
    (2, 1, 3, 1, 'gift wrap'),
    (3, 2, 2, 5, NULL),
    (4, 4, 3, 1, 'お願いします'),
    (5, 5, 1, 1, NULL);
