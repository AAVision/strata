// Column spider and generic migration (src-tauri/src/migrate.rs). Read-only;
// exports write files to Downloads.
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { invoke } from "./invoke";
import type { Location, Review, Scripts } from "./migrateApi";

export type Level = "exact" | "spaces" | "case" | "format" | "missing" | "empty" | "null";
export type CopyKind = "copy" | "partial" | "weak";
export type CopyAction = "align" | "sync" | "link" | "ignore";

export interface PickColumn {
  location: Location;
  row_estimate: number;
  is_key: boolean;
}

export interface SpiderOptions {
  timeout_secs: number;
  include_json: boolean;
}

export interface OriginalProfile {
  rows: number;
  nulls: number;
  blanks: number;
  distinct: number;
  distinct_spaces: number;
  distinct_case: number;
  distinct_format: number;
}

export interface LinkedCompare {
  via: string;
  fk_column: string | null;
  counts: Record<string, number>;
}

export interface CopyReport {
  location: Location;
  row_estimate: number;
  kind: CopyKind;
  counts: Partial<Record<Level, number>>;
  distinct: Partial<Record<Level, number>>;
  sample_hits: number;
  linked: LinkedCompare | null;
  elapsed_ms: number;
  error: string | null;
}

export interface SpiderReport {
  original: Location;
  database: string;
  started_at: string;
  profile: OriginalProfile | null;
  copies: CopyReport[];
  candidates: number;
  tables: number;
  exact_scans: number;
  notes: string[];
  elapsed_ms: number;
}

export type SpiderPhase = "original" | "json" | "sample" | "exact" | "linked" | "done";

export interface SpiderProgress {
  run_id: string;
  phase: SpiderPhase;
  done: number;
  total: number;
  what: string;
  found: number;
}

export interface CopySuggestion {
  location: string;
  action: CopyAction;
  reason: string;
}

export interface GenericInput {
  original: Location;
  copies: { location: Location; action: CopyAction }[];
  align_levels: Level[];
  clean_original: boolean;
  timeout_secs: number;
}

export interface GStep {
  n: number;
  kind: "clean_original" | "align" | "sync" | "link";
  location: string;
  title: string;
  expected: number | null;
  why_unknown: string | null;
}

export interface GenericPlan {
  id: string;
  database: string;
  created_at: string;
  input: GenericInput;
  resolved: unknown;
  steps: GStep[];
  reviews: Review[];
  warnings: string[];
}

export const spiderApi = {
  columns: (sessionId: string) => invoke<PickColumn[]>("spider_columns", { sessionId }),
  run: (sessionId: string, runId: string, original: Location, options: SpiderOptions) =>
    invoke<SpiderReport>("spider_run", { sessionId, runId, original, options }),
  cancel: (runId: string) => invoke<void>("mig_cancel", { runId }),
  samples: (sessionId: string, input: { original: Location; copy: Location; level?: Level; linked?: string; timeout_secs: number }) =>
    invoke<[string, string | null][]>("spider_samples", { sessionId, input }),
  suggest: (sessionId: string, original: Location, copies: { location: Location; linked: LinkedCompare | null }[]) =>
    invoke<CopySuggestion[]>("spider_suggest", { sessionId, input: { original, copies } }),
  plan: (sessionId: string, runId: string, input: GenericInput) => invoke<GenericPlan>("spider_plan", { sessionId, runId, input }),
  scripts: (plan: GenericPlan) => invoke<Scripts>("spider_scripts", { plan }),
  export: (plan: GenericPlan) => invoke<string>("spider_export", { plan }),
  saveReport: (report: SpiderReport) => invoke<string>("spider_report_save", { report }),
  onProgress: (f: (p: SpiderProgress) => void): Promise<UnlistenFn> => listen<SpiderProgress>("spider-progress", (e) => f(e.payload)),
};
