-- Sample data for development and tests. Local test credentials only.
-- It runs again after a restart of the container, so it must not repeat itself.

IF DB_ID('shop_dev') IS NULL CREATE DATABASE shop_dev;
GO
-- The tests break out of read-only sessions with every privilege there is.
IF SUSER_ID('teiu') IS NULL
BEGIN
  CREATE LOGIN teiu WITH PASSWORD = 'teiu', CHECK_POLICY = OFF, DEFAULT_DATABASE = shop_dev;
  ALTER SERVER ROLE sysadmin ADD MEMBER teiu;
END
GO
USE shop_dev;
GO
IF OBJECT_ID('dbo.seeded') IS NOT NULL SET NOEXEC ON;
GO
CREATE TABLE dbo.customers (
  id INT IDENTITY PRIMARY KEY,
  name NVARCHAR(80) NOT NULL,
  email NVARCHAR(120) UNIQUE
);
CREATE TABLE dbo.orders (
  id INT IDENTITY PRIMARY KEY,
  customer_id INT NOT NULL CONSTRAINT orders_customer REFERENCES dbo.customers (id),
  status VARCHAR(10) NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'paid', 'shipped')),
  total DECIMAL(10, 2) NOT NULL,
  created_at DATETIME2 NOT NULL DEFAULT SYSDATETIME()
);
CREATE INDEX orders_status ON dbo.orders (status);
CREATE SEQUENCE dbo.invoice_numbers START WITH 1;
CREATE SYNONYM dbo.clients FOR dbo.customers;
CREATE TYPE dbo.email_address FROM NVARCHAR(120);
GO
CREATE VIEW dbo.paid_orders AS SELECT id, customer_id, total FROM dbo.orders WHERE status = 'paid';
GO
CREATE PROCEDURE dbo.orders_of @customer INT AS
  SELECT id, total FROM dbo.orders WHERE customer_id = @customer ORDER BY id;
GO
CREATE FUNCTION dbo.order_count(@customer INT) RETURNS INT AS
BEGIN
  RETURN (SELECT COUNT(*) FROM dbo.orders WHERE customer_id = @customer);
END
GO
CREATE TRIGGER dbo.orders_total ON dbo.orders AFTER INSERT AS
  UPDATE o SET total = ABS(o.total) FROM dbo.orders o JOIN inserted i ON i.id = o.id;
GO
INSERT INTO dbo.customers (name, email) VALUES
  ('Ana', 'ana@example.com'), ('Bruno', 'bruno@example.com'), ('Carla', 'carla@example.com');
INSERT INTO dbo.orders (customer_id, status, total) VALUES
  (1, 'paid', 40.00), (1, 'new', 12.50), (2, 'shipped', 99.90);
GO
CREATE VIEW dbo.seeded AS SELECT 1 AS done;
GO
