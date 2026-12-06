# Local SQLite store

## 1. Principles

- One file per workspace, at the OS app-data dir (`directories` crate), e.g. `~/Library/Application Support/StrataDB/workspace.db`.
- `PRAGMA journal_mode=WAL; synchronous=NORMAL; foreign_keys=ON; busy_timeout=5000;`
- **Single writer.** All writes go through one dedicated thread that owns a `rusqlite::Connection` and receives commands over a bounded channel. Writes are batched (≤ 1000 rows or 50 ms per transaction). Reads use a small pool of read-only connections (ADR-0003).
- **No raw row values** (ADR-0004). Columns that could hold user data hold hashes, counts, shapes or identifiers.
- Migrations are forward-only and numbered. `schema_version` is checked at open, and a newer DB than the binary is refused.

## 2. Keyed hashing

Category values and other value-derived tokens are stored as `BLAKE3-keyed(workspace_key, normalized_value)` truncated to 16 bytes. The 32-byte `workspace_key` lives in the OS keychain, or in memory only under the no-keychain fallback, in which case hashes aren't comparable across sessions and the UI says so. The key stops a copied `workspace.db` from being brute-forced offline for low-cardinality values. Without the key, a hash of `"active"` is not guessable.

## 3. Schema (v1 draft)

```sql
-- meta
CREATE TABLE schema_version (version INTEGER NOT NULL);

-- connections (no secrets)
CREATE TABLE connections (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
  dbname TEXT NOT NULL, username TEXT NOT NULL, sslmode TEXT NOT NULL,
  keyring_ref TEXT,                    -- NULL = prompt each session
  server_fingerprint TEXT,             -- system_identifier + version, to detect "different DB, same name"
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);

-- schema snapshots (catalog metadata is not row data)
CREATE TABLE schema_snapshots (
  id INTEGER PRIMARY KEY, connection_id TEXT NOT NULL REFERENCES connections(id),
  taken_at INTEGER NOT NULL, catalog_hash TEXT NOT NULL, payload_json TEXT NOT NULL  -- tables, columns, types, FKs, indexes
);

-- era scans
CREATE TABLE scans (
  id INTEGER PRIMARY KEY, connection_id TEXT NOT NULL REFERENCES connections(id),
  table_oid INTEGER NOT NULL, schema_name TEXT NOT NULL, table_name TEXT NOT NULL,
  axis_kind TEXT NOT NULL CHECK (axis_kind IN ('user','auto_timestamp','pk_serial','pk_uuidv7')),
  axis_column TEXT NOT NULL, axis_claim_id TEXT NOT NULL,
  sampling_mode TEXT NOT NULL, params_json TEXT NOT NULL, params_hash TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('planned','running','paused','complete','failed','cancelled')),
  started_at INTEGER, finished_at INTEGER, engine_version TEXT NOT NULL
);
CREATE INDEX scans_by_table ON scans(connection_id, table_oid, params_hash);

CREATE TABLE scan_windows (
  scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
  idx INTEGER NOT NULL, axis_lo TEXT NOT NULL, axis_hi TEXT NOT NULL,
  rows_estimated INTEGER, rows_sampled INTEGER,
  state TEXT NOT NULL CHECK (state IN ('pending','done','failed')),
  fingerprint TEXT,                    -- e.g. count + max(xmin age) of window, to skip unchanged on rescan
  PRIMARY KEY (scan_id, idx)
);

CREATE TABLE window_summaries (
  scan_id INTEGER NOT NULL, idx INTEGER NOT NULL, column_name TEXT NOT NULL,
  summary BLOB NOT NULL,               -- versioned, compact binary (postcard) WindowSummary; hashes/counts only
  PRIMARY KEY (scan_id, column_name, idx),
  FOREIGN KEY (scan_id, idx) REFERENCES scan_windows(scan_id, idx) ON DELETE CASCADE
) WITHOUT ROWID;

-- claims (shared by all features)
CREATE TABLE claims (
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, subject_kind TEXT NOT NULL, subject_ref TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('observed','inferred')),
  confidence REAL NOT NULL CHECK (confidence BETWEEN 0 AND 1),
  statement TEXT NOT NULL, evidence_json TEXT NOT NULL, caveats_json TEXT NOT NULL,
  producer TEXT NOT NULL, created_at INTEGER NOT NULL
);
CREATE INDEX claims_by_subject ON claims(subject_kind, subject_ref);

-- eras, boundaries, faults
CREATE TABLE boundaries (
  id INTEGER PRIMARY KEY, scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE,
  axis_lo TEXT NOT NULL, axis_hi TEXT NOT NULL, gradual INTEGER NOT NULL,
  confidence REAL NOT NULL, claim_id TEXT NOT NULL REFERENCES claims(id)
);
CREATE TABLE boundary_columns (
  boundary_id INTEGER NOT NULL REFERENCES boundaries(id) ON DELETE CASCADE,
  column_name TEXT NOT NULL, change_kind TEXT NOT NULL,
  before_json TEXT NOT NULL, after_json TEXT NOT NULL,      -- aggregates, shapes, value hashes
  effect_size REAL, p_adj REAL, PRIMARY KEY (boundary_id, column_name, change_kind)
);
CREATE TABLE eras (
  scan_id INTEGER NOT NULL REFERENCES scans(id) ON DELETE CASCADE, idx INTEGER NOT NULL,
  axis_lo TEXT NOT NULL, axis_hi TEXT NOT NULL, rows_estimated INTEGER, PRIMARY KEY (scan_id, idx)
);
CREATE TABLE faults (id INTEGER PRIMARY KEY, connection_id TEXT NOT NULL, t_lo INTEGER NOT NULL, t_hi INTEGER NOT NULL,
  confidence REAL NOT NULL, claim_id TEXT NOT NULL REFERENCES claims(id));
CREATE TABLE fault_members (fault_id INTEGER NOT NULL REFERENCES faults(id) ON DELETE CASCADE,
  boundary_id INTEGER NOT NULL REFERENCES boundaries(id) ON DELETE CASCADE, PRIMARY KEY (fault_id, boundary_id));

-- séance cache (identifiers only)
CREATE TABLE seance_cache (
  connection_id TEXT NOT NULL, table_oid INTEGER NOT NULL, pk_hash BLOB NOT NULL,
  pk_display TEXT NOT NULL,            -- the PK value itself: a row identifier, allowed
  row_xmin INTEGER, xmin_class TEXT, claim_ids_json TEXT NOT NULL,
  computed_at INTEGER NOT NULL, PRIMARY KEY (connection_id, table_oid, pk_hash)
) WITHOUT ROWID;

-- evidence sources
CREATE TABLE evidence_sources (
  id TEXT PRIMARY KEY, source_type TEXT NOT NULL, name TEXT NOT NULL, enabled INTEGER NOT NULL,
  config_json TEXT NOT NULL,           -- non-secret (regions, profile names, paths, URLs)
  keyring_ref TEXT, store_messages TEXT NOT NULL DEFAULT 'none' CHECK (store_messages IN ('none','redacted')),
  config_version INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE TABLE field_mappings (
  source_id TEXT NOT NULL REFERENCES evidence_sources(id) ON DELETE CASCADE, version INTEGER NOT NULL,
  mapping_json TEXT NOT NULL, detection_evidence_json TEXT, confirmed INTEGER NOT NULL,
  PRIMARY KEY (source_id, version)
);
CREATE TABLE id_rules (
  id TEXT PRIMARY KEY, source_id TEXT NOT NULL REFERENCES evidence_sources(id) ON DELETE CASCADE,
  rule_kind TEXT NOT NULL CHECK (rule_kind IN ('regex','jsonpath','field')), pattern TEXT NOT NULL,
  id_kind TEXT NOT NULL, entity_name TEXT, weak INTEGER NOT NULL DEFAULT 0, enabled INTEGER NOT NULL, version INTEGER NOT NULL
);
CREATE TABLE source_checkpoints (
  source_id TEXT NOT NULL REFERENCES evidence_sources(id) ON DELETE CASCADE, stream_key TEXT NOT NULL,
  position_json TEXT NOT NULL, high_water_ts INTEGER, updated_at INTEGER NOT NULL,
  PRIMARY KEY (source_id, stream_key)
) WITHOUT ROWID;
CREATE TABLE dedup_seen (
  source_id TEXT NOT NULL, stream_key TEXT NOT NULL, event_key BLOB NOT NULL, event_ts INTEGER NOT NULL,
  PRIMARY KEY (source_id, stream_key, event_key)
) WITHOUT ROWID;
CREATE INDEX dedup_prune ON dedup_seen(source_id, stream_key, event_ts);
CREATE TABLE source_gaps (
  id INTEGER PRIMARY KEY, source_id TEXT NOT NULL, stream_key TEXT NOT NULL,
  t_lo INTEGER NOT NULL, t_hi INTEGER NOT NULL, reason TEXT NOT NULL, resolved INTEGER NOT NULL DEFAULT 0
);

-- event index (no raw text by default)
CREATE TABLE events (
  rowid INTEGER PRIMARY KEY, source_id TEXT NOT NULL, event_id TEXT NOT NULL,
  ts INTEGER NOT NULL, ingestion_ts INTEGER, level INTEGER,
  fingerprint BLOB, template_id INTEGER REFERENCES message_templates(id),
  raw_ref_json TEXT NOT NULL, message_redacted TEXT,      -- NULL unless the source opted in
  UNIQUE (source_id, event_id)
);
CREATE INDEX events_by_ts ON events(ts);
CREATE TABLE message_templates (id INTEGER PRIMARY KEY, template_hash BLOB UNIQUE NOT NULL, template TEXT NOT NULL);
CREATE TABLE event_ids (
  event_rowid INTEGER NOT NULL REFERENCES events(rowid) ON DELETE CASCADE,
  id_kind TEXT NOT NULL, entity_name TEXT, id_value TEXT NOT NULL, rule_id TEXT NOT NULL,
  PRIMARY KEY (id_kind, id_value, event_rowid)
) WITHOUT ROWID;

-- incidents
CREATE TABLE incidents (
  id INTEGER PRIMARY KEY, fingerprint BLOB UNIQUE NOT NULL, signature TEXT NOT NULL, error_class TEXT NOT NULL,
  first_seen INTEGER NOT NULL, last_seen INTEGER NOT NULL, count INTEGER NOT NULL, severity INTEGER,
  sources_json TEXT NOT NULL, representative_event INTEGER REFERENCES events(rowid)
);
CREATE TABLE incident_samples (incident_id INTEGER NOT NULL REFERENCES incidents(id) ON DELETE CASCADE,
  event_rowid INTEGER NOT NULL REFERENCES events(rowid) ON DELETE CASCADE, PRIMARY KEY (incident_id, event_rowid));

-- correlation links
CREATE TABLE links (
  id INTEGER PRIMARY KEY, event_rowid INTEGER NOT NULL REFERENCES events(rowid) ON DELETE CASCADE,
  target_kind TEXT NOT NULL CHECK (target_kind IN ('row','era','boundary','incident')),
  target_ref TEXT NOT NULL, claim_id TEXT NOT NULL REFERENCES claims(id)
);
CREATE INDEX links_by_target ON links(target_kind, target_ref);
```

Notes:
- `id_value` stores ID values (request/trace/entity IDs). They are identifiers, which the brief allows. Values a detector classifies as sensitive (emails used as IDs, for example) are stored keyed-hashed instead, with `id_kind` suffixed `_h`.
- `message_templates.template` holds literal-free templates (`"Payment <NUM> failed for user <UUID>"`). Templating is best-effort. When the template still looks sensitive to the redaction detectors, only its hash is kept.
- Retention: events and dedup rows have configurable retention, with pruning in batched deletes.
