CREATE EXTENSION pg_stat_statements;

CREATE TYPE order_status AS ENUM ('pending', 'paid', 'shipped', 'refunded');

CREATE TABLE customers (
  id bigserial PRIMARY KEY,
  name text NOT NULL,
  email text NOT NULL UNIQUE,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE products (
  id bigserial PRIMARY KEY,
  name text NOT NULL,
  price numeric(10,2) NOT NULL,
  stock int NOT NULL DEFAULT 0
);

CREATE TABLE orders (
  id bigserial PRIMARY KEY,
  customer_id bigint NOT NULL CONSTRAINT orders_customer_fk REFERENCES customers,
  status text NOT NULL,
  total numeric(10,2) NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX orders_customer_idx ON orders (customer_id);

CREATE TABLE order_items (
  order_id bigint NOT NULL CONSTRAINT order_items_order_fk REFERENCES orders,
  product_id bigint NOT NULL CONSTRAINT order_items_product_fk REFERENCES products,
  qty int NOT NULL
);

CREATE FUNCTION touch_updated() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN NEW; END $$;
CREATE TRIGGER orders_touch_updated BEFORE UPDATE ON orders FOR EACH ROW EXECUTE FUNCTION touch_updated();

INSERT INTO customers (name, email)
SELECT name, lower(replace(name, ' ', '.')) || '@example.com'
FROM unnest(ARRAY['Ana Souza','Bruno Lima','Carla Dias','Diego Alves','Elisa Rocha',
                  'Felipe Nunes','Gabi Melo','Hugo Reis','Iara Pinto','Joao Faria']) AS name;

INSERT INTO products (name, price, stock)
SELECT 'Product ' || n, (n * 7.35)::numeric(10,2), n * 3 FROM generate_series(1, 20) n;

INSERT INTO orders (customer_id, status, total, created_at)
SELECT (n % 10) + 1,
       (ARRAY['paid','paid','pending','shipped'])[(n % 4) + 1],
       ((n * 37) % 400 + 10)::numeric(10,2),
       timestamptz '2026-01-01' + n * interval '7 hours'
FROM generate_series(1, 1048) n;

INSERT INTO order_items SELECT id, (id % 20) + 1, (id % 3) + 1 FROM orders;

CREATE VIEW paid_orders AS SELECT * FROM orders WHERE status = 'paid';
CREATE MATERIALIZED VIEW sales_by_month AS
  SELECT date_trunc('month', created_at) AS month, sum(total) AS total FROM orders GROUP BY 1;
ANALYZE;
