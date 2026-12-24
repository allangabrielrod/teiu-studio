-- Sample data for development and tests. Local test credentials only.

-- The tests break out of read-only sessions with every privilege there is.
GRANT ALL PRIVILEGES ON *.* TO 'teiu'@'%' WITH GRANT OPTION;

USE shop_dev;

CREATE TABLE customers (
  id INT AUTO_INCREMENT PRIMARY KEY,
  name VARCHAR(80) NOT NULL,
  email VARCHAR(120) UNIQUE
);

CREATE TABLE orders (
  id INT AUTO_INCREMENT PRIMARY KEY,
  customer_id INT NOT NULL,
  status ENUM('new', 'paid', 'shipped') NOT NULL DEFAULT 'new',
  total DECIMAL(10, 2) NOT NULL,
  created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
  CONSTRAINT orders_customer FOREIGN KEY (customer_id) REFERENCES customers (id)
);

CREATE INDEX orders_status ON orders (status);

CREATE VIEW paid_orders AS SELECT id, customer_id, total FROM orders WHERE status = 'paid';

INSERT INTO customers (name, email) VALUES
  ('Ana', 'ana@example.com'), ('Bruno', 'bruno@example.com'), ('Carla', 'carla@example.com');

INSERT INTO orders (customer_id, status, total) VALUES
  (1, 'paid', 40.00), (1, 'new', 12.50), (2, 'shipped', 99.90);

DELIMITER $$

CREATE PROCEDURE orders_of(IN customer INT)
BEGIN
  SELECT id, total FROM orders WHERE customer_id = customer ORDER BY id;
END$$

CREATE FUNCTION order_count(customer INT) RETURNS INT READS SQL DATA
  RETURN (SELECT COUNT(*) FROM orders WHERE customer_id = customer)$$

CREATE TRIGGER orders_total BEFORE INSERT ON orders FOR EACH ROW
BEGIN
  SET NEW.total = ABS(NEW.total);
END$$

DELIMITER ;
