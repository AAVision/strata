-- Runs once when the fixture container is first created.
CREATE ROLE strata_ro LOGIN PASSWORD 'strata_ro'
  NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION;
ALTER ROLE strata_ro SET default_transaction_read_only = on;
ALTER ROLE strata_ro SET statement_timeout = '30s';
GRANT CONNECT ON DATABASE strata_fixture TO strata_ro;
-- SELECT on shop.* is granted by the generator after it loads data.
