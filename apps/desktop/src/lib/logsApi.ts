// Typed wrappers for the CloudWatch viewer commands (src-tauri/src/logs.rs).
// Everything returned is redacted unless an event is explicitly revealed.
import { invoke } from "@tauri-apps/api/core";

export type Level = "trace" | "debug" | "info" | "warn" | "error" | "fatal";
export const LEVELS: Level[] = ["trace", "debug", "info", "warn", "error", "fatal"];

export type CredentialMode = "chain" | "pasted_keys";

export interface SourceView {
  name: string;
  profile: string | null;
  region: string;
  role_arn: string | null;
  credentials: CredentialMode;
}

/** What was found in pasted keys. The secret and token are never returned. */
export interface KeysPreview {
  access_key_id_masked: string;
  has_session_token: boolean;
  temporary: boolean;
  region_hint: string | null;
  warnings: string[];
}

export type CredsInput = { mode: "chain" } | { mode: "keys"; text: string; remember: boolean };

export interface LogGroupInfo {
  name: string;
  arn: string | null;
  retention_days: number | null;
  stored_bytes: number | null;
  created_ms: number | null;
  class: string | null;
}

export interface Validation {
  region: string;
  identity: { account: string; arn: string } | null;
  identity_error: string | null;
  can_list_log_groups: boolean;
  list_error: string | null;
  sample_groups: string[];
}

export type IdKind = { type: "request" | "trace" | "span" | "task" } | { type: "entity"; name: string };

export interface ExtractedId {
  kind: IdKind;
  value: string;
  source: string;
  provenance: "field" | "pattern";
}

export interface EventView {
  idx: number;
  timestamp_ms: number;
  level: Level | null;
  preview: string;
  multiline: boolean;
  joined: number;
  stream: string;
  group: string;
  ids: ExtractedId[];
  incident: string | null;
  pattern: string | null;
}

export interface EventDetail {
  view: EventView;
  message: string;
  fields: unknown;
  raw_ref: Record<string, unknown>;
  ingestion_ms: number | null;
  truncated: boolean;
  revealed: boolean;
}

export interface Page {
  total_matching: number;
  offset: number;
  rows: EventView[];
}

export interface Bucket {
  start_ms: number;
  error: number;
  warn: number;
  info: number;
  other: number;
}

export type Category = "python_exception" | "database" | "celery_task" | "timeout" | "error_log";

export interface Incident {
  id: string;
  category: Category;
  title: string;
  exception_type: string | null;
  frames: string[];
  detail: string;
  count: number;
  first_seen_ms: number;
  last_seen_ms: number;
  max_level: Level | null;
  streams: string[];
  streams_more: boolean;
  groups: string[];
  representative: number;
  samples: number[];
  request_ids: string[];
  spark: number[];
}

export interface Pattern {
  id: string;
  template: string;
  count: number;
  first_seen_ms: number;
  last_seen_ms: number;
  max_level: Level | null;
  sample: number;
  spark: number[];
}

export interface Facet {
  value: string;
  count: number;
}

export interface Analysis {
  total_events: number;
  error_events: number;
  histogram: Bucket[];
  bucket_ms: number;
  incidents: Incident[];
  incidents_overflow: number;
  patterns: Pattern[];
  patterns_overflow: number;
  levels: Facet[];
  streams: Facet[];
  groups: Facet[];
  id_kinds: Facet[];
}

export type Completeness = { kind: "complete" } | { kind: "truncated"; limit: string } | { kind: "cancelled" };

export interface QueryStats {
  api_calls: number;
  pages: number;
  events_received: number;
  events_after_local_filter: number;
  elapsed_ms: number;
}

export interface QueryView {
  result_id: string;
  completeness: Completeness;
  memory_capped: boolean;
  stats: QueryStats;
  warnings: string[];
  total: number;
  analysis: Analysis;
  page: Page;
}

export interface FollowView {
  result_id: string;
  new_events: number;
  total: number;
  possible_gaps: string[];
  high_water_ms: number;
  analysis: Analysis;
  page: Page;
}

export interface PageFilter {
  incident?: string | null;
  pattern?: string | null;
  id_value?: string | null;
  min_level?: Level | null;
  text?: string | null;
  stream?: string | null;
  oldest_first?: boolean;
}

export interface CostEstimate {
  kind: "exact" | "rough" | "no_scan_charge" | "unknown";
  bytes: number | null;
  usd_low: number | null;
  usd_high: number | null;
  note: string;
}

export interface InsightsResult {
  query_id: string;
  status: string;
  columns: string[];
  rows: Array<Record<string, string>>;
  stats: { records_matched: number; records_scanned: number; bytes_scanned: number; usd_actual: number };
}

export const newId = (): string =>
  `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`;

export const logsApi = {
  profiles: () => invoke<string[]>("aws_profiles"),
  sources: () => invoke<SourceView[]>("cw_sources"),
  saveSource: (input: {
    name: string;
    profile: string | null;
    region: string;
    role_arn: string | null;
    credentials: CredsInput;
  }) => invoke<SourceView>("cw_source_save", { input }),
  parseKeys: (text: string) => invoke<KeysPreview>("cw_parse_keys", { text }),
  setKeys: (name: string, text: string, remember: boolean) =>
    invoke<KeysPreview>("cw_source_set_keys", { name, text, remember }),
  deleteSource: (name: string) => invoke<void>("cw_source_delete", { name }),
  validate: (source: string) => invoke<Validation>("cw_validate", { source }),
  logGroups: (source: string, pattern: string | null) =>
    invoke<{ groups: LogGroupInfo[]; truncated: boolean }>("cw_log_groups", { source, pattern }),
  query: (input: {
    query_id: string;
    source: string;
    groups: string[];
    start_ms: number;
    end_ms: number;
    pattern: string | null;
    min_level: Level | null;
    text: string | null;
    max_events: number;
  }) => invoke<QueryView>("cw_query", { input }),
  cancel: (queryId: string) => invoke<void>("cw_cancel", { queryId }),
  page: (resultId: string, filter: PageFilter, offset: number, limit: number) =>
    invoke<Page>("cw_page", { resultId, filter, offset, limit }),
  event: (resultId: string, idx: number, reveal: boolean) => invoke<EventDetail>("cw_event", { resultId, idx, reveal }),
  release: (resultId: string) => invoke<void>("cw_release", { resultId }),
  estimate: (groups: LogGroupInfo[], startMs: number, endMs: number, usdPerGb: number) =>
    invoke<CostEstimate>("cw_insights_estimate", { groups, startMs, endMs, usdPerGb }),
  templates: () => invoke<Array<{ name: string; query: string }>>("cw_insights_templates"),
  insights: (input: {
    query_id: string;
    source: string;
    groups: string[];
    start_ms: number;
    end_ms: number;
    query: string;
    limit: number;
    usd_per_gb: number;
  }) => invoke<InsightsResult>("cw_insights_run", { input }),
  followStart: (input: { follow_id: string; source: string; groups: string[]; pattern: string | null; lookback_ms: number }) =>
    invoke<void>("cw_follow_start", { input }),
  followPoll: (followId: string) => invoke<FollowView>("cw_follow_poll", { followId }),
  followStop: (followId: string) => invoke<void>("cw_follow_stop", { followId }),
};
