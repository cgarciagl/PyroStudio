-- SQLite fixture for plans-e2e.mjs: sqlite3 e2e-shop.sqlite < scripts/e2e/fixtures/plans-sqlite.sql
DROP VIEW IF EXISTS v_big; DROP TABLE IF EXISTS order_lines; DROP TABLE IF EXISTS orders; DROP TABLE IF EXISTS customers;
CREATE TABLE customers(id INTEGER PRIMARY KEY, name TEXT, city TEXT);
CREATE TABLE orders(id INTEGER PRIMARY KEY, customer_id INT REFERENCES customers(id), status TEXT, total REAL, created TEXT);
CREATE INDEX ix_orders_customer ON orders(customer_id);
CREATE TABLE order_lines(id INTEGER PRIMARY KEY, order_id INT, product TEXT, qty INT);
WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 5000)
INSERT INTO customers SELECT x, 'cust ' || x, CASE x % 4 WHEN 0 THEN 'Madrid' WHEN 1 THEN 'CDMX' WHEN 2 THEN 'Lima' ELSE 'Bogotá' END FROM n;
WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 20000)
INSERT INTO orders SELECT x, 1 + x % 5000, CASE x % 3 WHEN 0 THEN 'new' WHEN 1 THEN 'paid' ELSE 'shipped' END, (x % 997) * 1.5, date('2024-01-01', '+' || (x % 700) || ' days') FROM n;
WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 40000)
INSERT INTO order_lines SELECT x, 1 + x % 20000, 'prod ' || (x % 300), 1 + x % 9 FROM n;
CREATE VIEW v_big AS SELECT o.*, c.name FROM orders o JOIN customers c ON c.id = o.customer_id;
ANALYZE;
