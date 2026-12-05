-- PyroStudio PostgreSQL demo: a small shop in two schemas.
-- Loaded by docker-compose.yml on the first start; safe to run again.

CREATE EXTENSION IF NOT EXISTS pg_stat_statements;

DROP SCHEMA IF EXISTS shop CASCADE;
DROP SCHEMA IF EXISTS geo CASCADE;

CREATE SCHEMA geo;
COMMENT ON SCHEMA geo IS 'Reference data shared by other schemas';

CREATE TABLE geo.countries (
    code char(2) PRIMARY KEY,
    name text NOT NULL UNIQUE,
    region text NOT NULL
);
COMMENT ON TABLE geo.countries IS 'ISO 3166 countries';

INSERT INTO geo.countries (code, name, region) VALUES
    ('MX', 'Mexico', 'Americas'), ('US', 'United States', 'Americas'),
    ('CA', 'Canada', 'Americas'), ('AR', 'Argentina', 'Americas'),
    ('CO', 'Colombia', 'Americas'), ('ES', 'Spain', 'Europe'),
    ('FR', 'France', 'Europe'), ('DE', 'Germany', 'Europe'),
    ('JP', 'Japan', 'Asia'), ('BR', 'Brazil', 'Americas');

CREATE SCHEMA shop;
COMMENT ON SCHEMA shop IS 'Online store';

CREATE TYPE shop.order_status AS ENUM ('pending', 'paid', 'shipped', 'delivered', 'cancelled');

CREATE TABLE shop.customers (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL,
    email text NOT NULL UNIQUE,
    country_code char(2) NOT NULL REFERENCES geo.countries (code),
    created_at timestamptz NOT NULL DEFAULT now(),
    preferences jsonb NOT NULL DEFAULT '{}'
);
COMMENT ON TABLE shop.customers IS 'People who buy in the store';
COMMENT ON COLUMN shop.customers.country_code IS 'Points into another schema (geo)';

CREATE TABLE shop.categories (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL UNIQUE
);

CREATE TABLE shop.products (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    sku uuid NOT NULL DEFAULT gen_random_uuid() UNIQUE,
    category_id integer NOT NULL REFERENCES shop.categories (id),
    name text NOT NULL,
    price numeric(10, 2) NOT NULL CHECK (price >= 0),
    stock integer NOT NULL DEFAULT 0,
    active boolean NOT NULL DEFAULT true,
    tags text[] NOT NULL DEFAULT '{}'
);

CREATE TABLE shop.orders (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    customer_id integer NOT NULL REFERENCES shop.customers (id),
    status shop.order_status NOT NULL DEFAULT 'pending',
    ordered_at timestamptz NOT NULL DEFAULT now(),
    total numeric(12, 2) NOT NULL DEFAULT 0
);

CREATE TABLE shop.order_items (
    order_id integer NOT NULL REFERENCES shop.orders (id) ON DELETE CASCADE,
    product_id integer NOT NULL REFERENCES shop.products (id),
    quantity integer NOT NULL CHECK (quantity > 0),
    unit_price numeric(10, 2) NOT NULL,
    PRIMARY KEY (order_id, product_id)
);

-- Keeps orders.total in step with its items.
CREATE FUNCTION shop.refresh_order_total() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE shop.orders o
       SET total = coalesce((SELECT sum(quantity * unit_price)
                               FROM shop.order_items
                              WHERE order_id = o.id), 0)
     WHERE o.id = coalesce(NEW.order_id, OLD.order_id);
    RETURN NULL;
END;
$$;

CREATE TRIGGER order_items_total
AFTER INSERT OR UPDATE OR DELETE ON shop.order_items
FOR EACH ROW EXECUTE FUNCTION shop.refresh_order_total();

INSERT INTO shop.categories (name) VALUES
    ('Books'), ('Electronics'), ('Home'), ('Games'), ('Garden'), ('Sports');

INSERT INTO shop.customers (name, email, country_code, created_at, preferences)
SELECT 'Customer ' || n,
       'customer' || n || '@example.com',
       (ARRAY['MX','US','CA','AR','CO','ES','FR','DE','JP','BR'])[1 + n % 10],
       now() - (n || ' hours')::interval,
       jsonb_build_object('newsletter', n % 3 = 0, 'language', (ARRAY['es','en','fr'])[1 + n % 3])
  FROM generate_series(1, 2000) AS n;

INSERT INTO shop.products (category_id, name, price, stock, active, tags)
SELECT 1 + n % 6,
       (ARRAY['Classic','Smart','Compact','Deluxe','Eco','Pro'])[1 + n % 6] || ' item ' || n,
       round((5 + (n * 37 % 500))::numeric + 0.99, 2),
       n * 13 % 120,
       n % 17 <> 0,
       ARRAY[(ARRAY['new','sale','gift','popular'])[1 + n % 4]]
  FROM generate_series(1, 300) AS n;

INSERT INTO shop.orders (customer_id, status, ordered_at)
SELECT 1 + (n * 7) % 2000,
       (ARRAY['pending','paid','shipped','delivered','delivered','cancelled'])[1 + n % 6]::shop.order_status,
       now() - (n * 17 || ' minutes')::interval
  FROM generate_series(1, 8000) AS n;

INSERT INTO shop.order_items (order_id, product_id, quantity, unit_price)
SELECT o.id, p.id, 1 + (o.id + p.id) % 4, p.price
  FROM shop.orders o
  JOIN shop.products p ON p.id IN (1 + o.id % 300, 1 + (o.id * 7) % 300)
ON CONFLICT DO NOTHING;

CREATE VIEW shop.sales_by_country AS
SELECT c.name AS country, count(DISTINCT o.id) AS orders, sum(o.total) AS revenue
  FROM shop.orders o
  JOIN shop.customers cu ON cu.id = o.customer_id
  JOIN geo.countries c ON c.code = cu.country_code
 WHERE o.status <> 'cancelled'
 GROUP BY c.name;

CREATE INDEX orders_customer ON shop.orders (customer_id);
CREATE INDEX orders_status ON shop.orders (status);

ANALYZE;
