# Fixtures

Synthetic data only. Never put real company data, schemas or logs here.

- `docker-compose.yml`: a throwaway local PostgreSQL (127.0.0.1 only).
- `docker/init-roles.sql`: creates the read-only role `stratadb_ro`.
- `generator/`: `stratadb-fixtures`, which loads the messy `shop` schema and writes `out/ground_truth.json`.

The generator refuses to write unless the host is local and the database name starts with `stratadb_fixture`.

See `../TESTING.md` §4 for commands. Injected defects are listed in the ground-truth file.
