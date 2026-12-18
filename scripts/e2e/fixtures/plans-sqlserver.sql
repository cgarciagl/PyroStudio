IF DB_ID('shop') IS NULL CREATE DATABASE shop;
GO
USE shop;
GO
DROP VIEW IF EXISTS dbo.v_big; DROP TABLE IF EXISTS dbo.order_lines, dbo.orders, dbo.customers;
CREATE TABLE dbo.customers(id int PRIMARY KEY, name nvarchar(80) NOT NULL, city nvarchar(40), created date);
CREATE TABLE dbo.orders(id int PRIMARY KEY, customer_id int REFERENCES dbo.customers(id), status varchar(10), total decimal(10,2), created datetime2);
CREATE TABLE dbo.order_lines(order_id int, line int, product nvarchar(40), qty int, price decimal(10,2), PRIMARY KEY(order_id,line));
CREATE INDEX ix_orders_customer ON dbo.orders(customer_id);
GO
WITH n AS (SELECT TOP (100000) ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) g FROM sys.all_objects a CROSS JOIN sys.all_objects b)
SELECT g INTO #n FROM n;
INSERT INTO dbo.customers SELECT g, CONCAT(N'cust ',g), CHOOSE(1+g%4,N'Madrid',N'CDMX',N'Lima',N'Bogotá'), DATEADD(day,g%1500,'2020-01-01') FROM #n WHERE g<=20000;
INSERT INTO dbo.orders SELECT g, 1+g%20000, CHOOSE(1+g%3,'new','paid','shipped'), (g%997)*1.5, DATEADD(day,g%700,'2024-01-01') FROM #n;
INSERT INTO dbo.order_lines SELECT g, l.l, CONCAT(N'prod ',(g*l.l)%300), 1+l.l, 9.99 FROM #n CROSS JOIN (VALUES(1),(2),(3)) l(l);
GO
CREATE VIEW dbo.v_big AS SELECT c.city, count(*) n FROM dbo.orders o JOIN dbo.customers c ON c.id=o.customer_id GROUP BY c.city;
GO
UPDATE STATISTICS dbo.customers; UPDATE STATISTICS dbo.orders; UPDATE STATISTICS dbo.order_lines;
