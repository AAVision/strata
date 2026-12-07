// Typed wrappers around the Tauri commands in src-tauri/src/commands.rs.
// The backend never returns passwords or raw row values.
import { isTauri } from "@tauri-apps/api/core";
import { invoke } from "./invoke";

export type Status = "OBSERVED" | "INFERRED";

export interface Claim {
  id: string;
  kind: string;
  subject: Record<string, string>;
  status: Status;
  confidence: number;
  statement: string;
  evidence: Array<Record<string, unknown> & { type: string }>;
  caveats: string[];
  produced_by: string;
}

export interface AppInfo {
  version: string;
  phase: string;
  store_path: string;
  cloudwatch_mock: string | null;
}

export interface UrlPreview {
  host: string;
  port: number;
  dbname: string;
  user: string;
  sslmode: string;
  has_password: boolean;
  redacted: string;
}

export type SslMode = "disable" | "allow" | "prefer" | "require" | "verify-ca" | "verify-full";
export const SSL_MODES: SslMode[] = ["disable", "allow", "prefer", "require", "verify-ca", "verify-full"];

export type Target =
  | { mode: "url"; url: string }
  | {
      mode: "fields";
      host: string;
      port: number;
      dbname: string;
      user: string;
      sslmode: SslMode;
      ssl_root_cert?: string | null;
    };

export interface ConnectionView {
  name: string;
  host: string;
  port: number;
  dbname: string;
  user: string;
  sslmode: string;
  has_saved_password: boolean;
  server: string | null;
}

export interface SessionView {
  session_id: string;
  label: string;
  host: string;
  port: number;
  dbname: string;
  user: string;
  saved: boolean;
}

export type LayerState = "ON" | "WARN" | "OFF";

export interface SafetyReport {
  database: string;
  role: string;
  server_version: string;
  server_version_num: number;
  in_recovery: boolean;
  track_commit_timestamp: boolean;
  layers: Array<{ layer: string; state: LayerState; detail: string }>;
  writable_tables_sample: string[];
  warnings: string[];
  claims: Claim[];
}

export interface Column {
  name: string;
  position: number;
  data_type: string;
  not_null: boolean;
  default_expr: string | null;
  identity: string | null;
  generated: string | null;
}

export interface ForeignKey {
  name: string;
  columns: string[];
  ref_schema: string;
  ref_table: string;
  ref_columns: string[];
  validated: boolean;
  deferrable: boolean;
  has_supporting_index: boolean;
}

export interface Index {
  name: string;
  key_columns: string[];
  unique: boolean;
  primary: boolean;
  valid: boolean;
  partial: boolean;
}

export interface Table {
  oid: number;
  schema: string;
  name: string;
  kind: string;
  is_partition: boolean;
  row_estimate: number;
  estimated_bytes: number;
  frozen_xid_age: number | null;
  last_analyze: string | null;
  columns: Column[];
  primary_key: string[];
  foreign_keys: ForeignKey[];
  indexes: Index[];
}

export interface CatalogSnapshot {
  database: string;
  server_version_num: number;
  tables: Table[];
  truncated: boolean;
  catalog_hash: string;
}

export interface SchemaView {
  snapshot: CatalogSnapshot;
  claims: Claim[];
  saved: boolean;
}

export interface GuardResult {
  accepted: boolean;
  reason: string | null;
}

export interface CmdError {
  kind: string;
  message: string;
}

export function errorMessage(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as CmdError).message);
  return String(e);
}

export const inDesktopApp = (): boolean => isTauri();

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  previewUrl: (url: string) => invoke<UrlPreview>("preview_url", { url }),
  listConnections: () => invoke<ConnectionView[]>("list_connections"),
  saveConnection: (input: {
    name: string;
    target: Target;
    password?: string | null;
    remember_password: boolean;
  }) => invoke<ConnectionView>("save_connection", { input }),
  deleteConnection: (name: string) => invoke<void>("delete_connection", { name }),
  connectSaved: (name: string, password?: string | null, url?: string | null, remember = false) =>
    invoke<SessionView>("connect", {
      input: { kind: "saved", name, password: password ?? null, url: url ?? null, remember },
    }),
  connectAdhoc: (target: Target, password?: string | null) =>
    invoke<SessionView>("connect", { input: { kind: "adhoc", target, password: password ?? null } }),
  disconnect: (sessionId: string) => invoke<void>("disconnect", { sessionId }),
  runDoctor: (sessionId: string) => invoke<SafetyReport>("run_doctor", { sessionId }),
  discoverSchema: (sessionId: string, maxTables?: number) =>
    invoke<SchemaView>("discover_schema", { sessionId, maxTables: maxTables ?? null }),
  checkSql: (sql: string) => invoke<GuardResult>("check_sql", { sql }),
};
