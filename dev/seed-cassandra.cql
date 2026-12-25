-- Sample data for the Cassandra of docker-compose.yml. Test credentials only.
CREATE ROLE IF NOT EXISTS teiu WITH PASSWORD = 'teiu' AND LOGIN = true AND SUPERUSER = true;

CREATE KEYSPACE IF NOT EXISTS events
  WITH replication = {'class': 'SimpleStrategy', 'replication_factor': 1};

CREATE TYPE IF NOT EXISTS events.device (kind text, os text);

CREATE TABLE IF NOT EXISTS events.page_views (
  day date,
  viewed_at timestamp,
  user_id int,
  path text,
  PRIMARY KEY (day, viewed_at)
) WITH CLUSTERING ORDER BY (viewed_at DESC);

INSERT INTO events.page_views (day, viewed_at, user_id, path) VALUES ('2026-12-22', '2026-12-22 14:02:11+0000', 1001, '/products/12');
INSERT INTO events.page_views (day, viewed_at, user_id, path) VALUES ('2026-12-22', '2026-12-22 14:01:48+0000', 1004, '/cart');
INSERT INTO events.page_views (day, viewed_at, user_id, path) VALUES ('2026-12-22', '2026-12-22 13:59:30+0000', 1002, '/');

CREATE MATERIALIZED VIEW IF NOT EXISTS events.views_by_user AS
  SELECT * FROM events.page_views
  WHERE user_id IS NOT NULL AND day IS NOT NULL AND viewed_at IS NOT NULL
  PRIMARY KEY (user_id, day, viewed_at);

CREATE INDEX IF NOT EXISTS page_views_path ON events.page_views (path);

CREATE FUNCTION IF NOT EXISTS events.twice (n int)
  RETURNS NULL ON NULL INPUT RETURNS int LANGUAGE java AS $$ return n * 2; $$;

-- Created last: the health check waits for it.
CREATE TABLE IF NOT EXISTS events.seeded (done int PRIMARY KEY);
INSERT INTO events.seeded (done) VALUES (1);
