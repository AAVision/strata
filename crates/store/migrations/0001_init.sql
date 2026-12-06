-- StrataDB local store, migration 1.
-- Rule: no raw row values. Only identifiers, aggregates, hashes and catalog metadata.

CREATE TABLE connections (
  id                 TEXT PRIMARY KEY,
  name               TEXT NOT NULL UNIQUE,
  host               TEXT NOT NULL,
  port               INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
  dbname             TEXT NOT NULL,
  username           TEXT NOT NULL,
  sslmode            TEXT NOT NULL,
  ssl_root_cert      TEXT,
  keyring_ref        TEXT,             -- NULL = no stored secret (prompt / PGPASSWORD / pgpass)
  server_fingerprint TEXT,
  created_at         INTEGER NOT NULL,
  updated_at         INTEGER NOT NULL
);

CREATE TABLE schema_snapshots (
  id            INTEGER PRIMARY KEY,
  connection_id TEXT NOT NULL REFERENCES connections(id) ON DELETE CASCADE,
  taken_at      INTEGER NOT NULL,
  catalog_hash  TEXT NOT NULL,
  payload_json  TEXT NOT NULL          -- catalog metadata only (tables, columns, FKs, indexes)
);
CREATE INDEX schema_snapshots_by_conn ON schema_snapshots(connection_id, taken_at DESC);

CREATE TABLE claims (
  id            TEXT PRIMARY KEY,
  kind          TEXT NOT NULL,
  subject_json  TEXT NOT NULL,
  status        TEXT NOT NULL CHECK (status IN ('OBSERVED', 'INFERRED')),
  confidence    REAL NOT NULL CHECK (confidence BETWEEN 0 AND 1),
  statement     TEXT NOT NULL,
  evidence_json TEXT NOT NULL CHECK (json_array_length(evidence_json) > 0),
  caveats_json  TEXT NOT NULL,
  produced_by   TEXT NOT NULL,
  created_at    INTEGER NOT NULL
);
CREATE INDEX claims_by_kind ON claims(kind);
