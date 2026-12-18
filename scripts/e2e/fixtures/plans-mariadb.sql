DROP DATABASE IF EXISTS shop; CREATE DATABASE shop; USE shop;
CREATE TABLE customers(id int PRIMARY KEY, name varchar(80) NOT NULL, city varchar(40), created date);
CREATE TABLE orders(id int PRIMARY KEY, customer_id int, status varchar(10), total decimal(10,2), created datetime, KEY ix_orders_customer(customer_id), FOREIGN KEY (customer_id) REFERENCES customers(id));
CREATE TABLE order_lines(order_id int, line int, product varchar(40), qty int, price decimal(10,2), PRIMARY KEY(order_id,line));
INSERT INTO customers SELECT seq, CONCAT('cust ',seq), ELT(1+seq%4,'Madrid','CDMX','Lima','Bogotá'), DATE_ADD('2020-01-01', INTERVAL seq%1500 DAY) FROM seq_1_to_20000;
INSERT INTO orders SELECT seq, 1+seq%20000, ELT(1+seq%3,'new','paid','shipped'), (seq%997)*1.5, DATE_ADD('2024-01-01', INTERVAL seq%700 DAY) FROM seq_1_to_100000;
INSERT INTO order_lines SELECT s.seq, l.seq, CONCAT('prod ',(s.seq*l.seq)%300), 1+l.seq, 9.99 FROM seq_1_to_100000 s, seq_1_to_3 l;
CREATE VIEW v_big AS SELECT c.city, count(*) n FROM orders o JOIN customers c ON c.id=o.customer_id GROUP BY c.city;
ANALYZE TABLE customers, orders, order_lines;
