// Typed wrappers for the Dig Site commands (src-tauri/src/digsite.rs).
// Reports hold keyed value hashes, shapes and counts; never raw row values
// (the synthetic demo is the only report with value labels).
import { invoke } from "./invoke";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Claim } from "./api";

export type Sensitivity = "conservative" | "balanced" | "sensitive";
export type AxisKind = "timestamp" | "uuidv7" | "serial";
export type Feature = "values" | "shapes" | "nulls" | "whitespace" | "encoding" | "magnitude" | "json_keys";

export interface Axis {
  column: string;
  kind: AxisKind;
  reasons: string[];
  indexed: boolean;
  user_selected: boolean;
}

export interface Share {
  label: string;
  share: number;
}

export interface FeatureChange {
  column: string;
  feature: Feature;
  effect: number;
  p: number;
  q_adj: number;
  persistence: number;
  gradual: boolean;
  before: Share[];
  after: Share[];
  note: string;
  n_before: number;
  n_after: number;
}

export interface Boundary {
  id: string;
  first_window: number;
  last_window: number;
  lo: number;
  hi: number;
  lo_label: string;
  hi_label: string;
  gradual: boolean;
  refined: boolean;
  refine_queries: number;
  refine_note?: string;
  confidence: number;
  band: "high" | "medium" | "low";
  columns: string[];
  changes: FeatureChange[];
}

export interface Fossil {
  window: number;
  lo: number;
  hi: number;
  lo_label: string;
  hi_label: string;
  columns: string[];
  features: Feature[];
  effect: number;
  q_adj: number;
}

export interface WindowInfo {
  lo: number;
  hi: number;
  rows: number;
}

export interface ColumnInfo {
  name: string;
  kind: string;
  class: string;
  features: Feature[];
}

export interface TableEras {
  table: string;
  axis: Axis | null;
  skipped: string | null;
  windows: WindowInfo[];
  columns: ColumnInfo[];
  boundaries: Boundary[];
  fossils: Fossil[];
  plan_from_stats: boolean;
  sampled_rows: number;
  notes: string[];
}

export interface FaultMember {
  table: string;
  boundary: string;
  lo: number;
  hi: number;
  columns: string[];
}

export interface Fault {
  id: string;
  lo: number;
  hi: number;
  lo_label: string;
  hi_label: string;
  tables: string[];
  members: FaultMember[];
  chance: number;
  is_fault: boolean;
  confidence: number;
}

export interface EraReport {
  report_version: number;
  tool_version: string;
  source: string;
  generated_at: string;
  options: { params: { sensitivity: Sensitivity; k: number; q: number; min_effect: number } };
  tables: TableEras[];
  faults: Fault[];
  claims: Claim[];
  caveats: string[];
}

export interface EraReportMeta {
  id: string;
  connection: string;
  created_at: number;
  sensitivity: string;
  tables: number;
  boundaries: number;
  faults: number;
}

export type ScanPhase = "catalog" | "sample" | "compare" | "save";

export type ScanProgress =
  | { scan_id: string; type: "phase"; phase: ScanPhase }
  | { scan_id: string; type: "table_started"; table: string; index: number; total: number }
  | { scan_id: string; type: "windows"; table: string; done: number; total: number }
  | { scan_id: string; type: "table_done"; table: string; boundaries: number; skipped: string | null };

export const FEATURE_LABEL: Record<Feature, string> = {
  values: "value distribution",
  shapes: "value format",
  nulls: "null rate",
  whitespace: "whitespace",
  encoding: "non-ASCII",
  magnitude: "numeric magnitude",
  json_keys: "JSON keys",
};

export const erasApi = {
  scan: (input: {
    session_id: string;
    scan_id: string;
    tables: string[];
    sensitivity: Sensitivity;
    axis?: Record<string, string>;
  }) => invoke<EraReport>("era_scan", { input }),
  cancel: (scanId: string) => invoke<void>("era_cancel", { scanId }),
  reports: (sessionId: string) => invoke<EraReportMeta[]>("era_reports", { sessionId }),
  report: (id: string) => invoke<EraReport>("era_report", { id }),
  demo: (sensitivity: Sensitivity, scanId?: string, seed?: number) => invoke<EraReport>("era_demo", { sensitivity, seed, scanId }),
  html: (report: EraReport) => invoke<string>("era_report_html", { report }),
  /** Writes the HTML report to the Downloads folder; returns the path. */
  save: (report: EraReport) => invoke<string>("era_report_save", { report }),
  /** Real values behind `#xxxxxxxx` labels, read live around a change; screen only. */
  reveal: (input: { session_id: string; table: string; column: string; kind: string; axis: Axis; ranges: [number, number][]; labels: string[] }) =>
    invoke<{ values: Record<string, string>; available: boolean }>("era_reveal", { input }),
  onProgress: (f: (p: ScanProgress) => void): Promise<UnlistenFn> =>
    listen<ScanProgress>("era-progress", (e) => f(e.payload)),
};
