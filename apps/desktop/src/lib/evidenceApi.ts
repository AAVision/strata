// Files / Loki / OTLP queries, correlation, and the synthetic demo workspace.
import { invoke } from "./invoke";
import type { CatalogSnapshot, Claim } from "./api";
import type { Level, QueryView } from "./logsApi";

export type EvSource =
  | { kind: "files"; paths: string[] }
  | { kind: "otlp"; paths: string[] }
  | { kind: "loki"; url: string; selector: string; tenant?: string | null; token?: string | null };

export interface EntityMap {
  entity: string;
  table: string;
  column: string;
  data_type: string;
  key_type: "integer" | "uuid" | "text";
  how: string;
}

export interface Link {
  event_id: string;
  source_id: string;
  event_ts_ms: number;
  table: string;
  key: string;
  via: string;
  exists: boolean;
  weak: boolean;
  row_created_us: number | null;
  before_row: boolean;
}

export interface CorrelationView {
  mappings: EntityMap[];
  links_total: number;
  links_existing: number;
  links_missing: number;
  weak: number;
  before_row: number;
  unmapped: Record<string, number>;
  type_mismatch: number;
  /** Lookups that failed (`table.column: error`); those ids are left out. */
  errors?: string[];
  lookups: number;
  truncated: boolean;
  sample: Link[];
  claims: Claim[];
}

export const evidenceApi = {
  query: (input: {
    query_id: string;
    source: EvSource;
    start_ms: number;
    end_ms: number;
    min_level?: Level | null;
    text?: string | null;
    max_events?: number;
  }) => invoke<QueryView>("ev_query", { input }),
  correlate: (resultId: string, sessionId: string) => invoke<CorrelationView>("ev_correlate", { resultId, sessionId }),
  demoSchema: () => invoke<CatalogSnapshot>("demo_schema"),
  demoLogs: (queryId: string) => invoke<QueryView>("demo_logs", { queryId }),
  demoCorrelate: (resultId: string) => invoke<CorrelationView>("demo_correlate", { resultId }),
};
