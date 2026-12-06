-- Runs once when the fixture container is first created.
CREATE ROLE stratadb_ro LOGIN PASSWORD 'stratadb_ro'
  NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
ALTER ROLE stratadb_ro SET default_transaction_read_only = on;
ALTER ROLE stratadb_ro SET statement_timeout = '30s';
GRANT CONNECT ON DATABASE stratadb_fixture TO stratadb_ro;
-- SELECT on shop.* is granted by the generator after it loads data.
