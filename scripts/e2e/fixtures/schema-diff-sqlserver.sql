USE shop;
GO
DROP VIEW IF EXISTS pyro_da.v_big; DROP VIEW IF EXISTS pyro_db.v_big;
DROP TABLE IF EXISTS pyro_da.orders, pyro_da.customers, pyro_da.notes;
DROP TABLE IF EXISTS pyro_db.orders, pyro_db.customers, pyro_db.old_stuff, pyro_db.notes;
DROP SCHEMA IF EXISTS pyro_da; DROP SCHEMA IF EXISTS pyro_db;
GO
CREATE SCHEMA pyro_da;
GO
CREATE SCHEMA pyro_db;
GO
CREATE TABLE pyro_da.customers (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(120) NOT NULL DEFAULT N'sin nombre', email nvarchar(200) NULL);
CREATE TABLE pyro_da.orders (id int NOT NULL PRIMARY KEY, customer_id int NULL CONSTRAINT fk_orders_customer REFERENCES pyro_da.customers (id), total decimal(12,2) NULL DEFAULT 0);
CREATE INDEX ix_orders_customer ON pyro_da.orders (customer_id);
CREATE TABLE pyro_da.notes (id int IDENTITY(1,1) PRIMARY KEY, body nvarchar(max) NULL);
GO
CREATE VIEW pyro_da.v_big AS SELECT o.id, o.total FROM pyro_da.orders o WHERE o.total > 10;
GO
CREATE TABLE pyro_db.customers (id int IDENTITY(1,1) PRIMARY KEY, name nvarchar(80) NULL DEFAULT N'x', legacy int NULL DEFAULT 0);
CREATE TABLE pyro_db.orders (id int NOT NULL, customer_id int NULL, total decimal(10,2) NULL);
CREATE TABLE pyro_db.old_stuff (id int NULL);
GO
CREATE VIEW pyro_db.v_big AS SELECT o.id FROM pyro_db.orders o;
GO
INSERT INTO pyro_db.customers (name) VALUES (N'Ana');
INSERT INTO pyro_db.orders VALUES (1, 1, 20);
GO
