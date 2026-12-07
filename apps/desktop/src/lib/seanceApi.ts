// Typed wrappers for Séance (src-tauri/src/seance.rs). Field values arrive
// masked; `reveal` fetches one field live for this session only.
import { invoke } from "./invoke";
import type { Claim, Status } from "./api";

export interface SeanceTable {
  table: string;
  pk: string[];
  pk_types: string[];
  row_estimate: number;
}

export interface Field {
  name: string;
  data_type: string;
  masked: string;
  is_null: boolean;
  sensitive: boolean;
}

export interface Linked {
  relation: "parent" | "child" | "implicit_parent" | "implicit_child";
  table: string;
  via: string;
  key: string;
  exists: boolean;
  xmin: string | null;
  same_xmin: boolean;
  axis_column: string | null;
  axis_value: string | null;
  status: Status;
}

export interface NotChecked {
  relation: string;
  table: string;
  via: string;
  reason: string;
}

export interface TimelineEvent {
  at: string | null;
  at_us: number | null;
  label: string;
  status: Status;
  source: string;
}

export interface Reliability {
  class: "HORIZON_OLD" | "BULK_LOADED" | "REWRITTEN_POSSIBLE" | "USABLE";
  reason: string;
  row_xmin_age: number | null;
  table_frozen_age: number | null;
  neighbours: number;
  neighbours_same_xmin: number;
  neighbours_distinct_xmin: number;
}

export interface SiblingCheck {
  child_table: string;
  peers: number;
  peers_with_child: number;
  rate: number;
  wilson_lower: number;
  row_has_child: boolean;
  suspicious: boolean;
  reason: string;
}

export interface EraMembership {
  table: string;
  boundary: string;
  lo_label: string;
  hi_label: string;
  side: string;
  column: string | null;
  convention: string;
  note: string;
}

/** A log/trace record that names this row's key (from open result sets). */
export interface Mention {
  source_id: string;
  event_id: string;
  ts_ms: number;
  level: string | null;
  preview: string;
  via: string;
  weak_id: boolean;
}

export interface Biography {
  table: string;
  pk: [string, string][];
  found: boolean;
  fields: Field[];
  xmin: string | null;
  commit_ts: string | null;
  commit_ts_note: string;
  reliability: Reliability | null;
  links: Linked[];
  not_checked: NotChecked[];
  mates: string[];
  siblings: SiblingCheck[];
  eras: EraMembership[];
  timeline: TimelineEvent[];
  claims: Claim[];
  limits: string[];
  /** Absent in older builds; empty when no log result set is open. */
  mentions?: Mention[];
  stats: { queries: number; millis: number; truncated: string[] };
}

export type FindingLevel = "bad" | "warn" | "info";

export interface Finding {
  level: FindingLevel;
  column: string | null;
  title: string;
  detail: string;
}

export interface CheckUp {
  found: boolean;
  findings: Finding[];
  columns_checked: number;
  columns_with_stats: number;
  notes: string[];
  queries: number;
}

export interface FoundRow {
  table: string;
  column: string;
  pk: string[];
  is_key: boolean;
}

export interface FindResult {
  rows: FoundRow[];
  columns_searched: number;
  skipped: number;
  capped: boolean;
}

export const seanceApi = {
  tables: (sessionId: string) => invoke<SeanceTable[]>("seance_tables", { sessionId }),
  summon: (sessionId: string, table: string, pk: string[]) => invoke<Biography>("seance_summon", { sessionId, table, pk }),
  reveal: (sessionId: string, table: string, pk: string[], column: string) =>
    invoke<string | null>("seance_reveal", { sessionId, table, pk, column }),
  /** Health check: the row against its table's statistics and common sense. */
  checkup: (sessionId: string, table: string, pk: string[]) => invoke<CheckUp>("seance_checkup", { sessionId, table, pk }),
  /** Rows holding this exact value in any indexed column, across all tables. */
  find: (sessionId: string, value: string) => invoke<FindResult>("seance_find", { sessionId, value }),
};
