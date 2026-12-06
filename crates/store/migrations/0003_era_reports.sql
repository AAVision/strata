-- Migration 3: saved era reports (Dig Site). report_json holds window summaries'
-- derived data only: keyed value hashes, shapes, counts, magnitudes, JSON key
-- paths, boundaries and claims. Never raw row values (ADR-0004).
CREATE TABLE era_reports (
  id            TEXT PRIMARY KEY,
  connection    TEXT NOT NULL,
  created_at    INTEGER NOT NULL,
  sensitivity   TEXT NOT NULL,
  tables        INTEGER NOT NULL,
  boundaries    INTEGER NOT NULL,
  faults        INTEGER NOT NULL,
  report_json   TEXT NOT NULL
);
CREATE INDEX era_reports_by_conn ON era_reports(connection, created_at DESC);
