-- Migration 2: configured evidence sources (CloudWatch first).
-- config_json holds only non-secret settings: profile name, region, role ARN.
CREATE TABLE evidence_sources (
  id          TEXT PRIMARY KEY,
  name        TEXT NOT NULL UNIQUE,
  source_type TEXT NOT NULL CHECK (source_type IN ('cloudwatch', 'files', 'grafana', 'loki', 'otel')),
  config_json TEXT NOT NULL,
  enabled     INTEGER NOT NULL DEFAULT 1,
  created_at  INTEGER NOT NULL,
  updated_at  INTEGER NOT NULL
);
