// Typed wrappers for the field migration commands (src-tauri/src/migrate.rs).
// Everything is read-only; the export writes SQL files for the user to run.
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { invoke } from "./invoke";

export type LowerMode = "whole" | "domain_only";
export type Action = "normalize" | "link" | "compare" | "ignore";
export type FoundBy = "name" | "values" | "json";
export type Category =
  | "null"
  | "empty"
  | "clean"
  | "fix_invisible"
  | "fix_name"
  | "fix_mailto"
  | "fix_space"
  | "fix_case"
  | "multiple"
  | "invalid";

export interface Location {
  schema: string;
  table: string;
  column: string;
  json_path: string[];
  data_type: string;
}

export interface Candidate {
  location: Location;
  found_by: FoundBy[];
  sampled: number;
  looks_like: number;
  row_estimate: number;
  suggested: boolean;
  note: string | null;
}

export interface Discovery {
  candidates: Candidate[];
  tables_scanned: number;
  columns_checked: number;
  sample_rows: number;
  notes: string[];
}

export interface Profile {
  location: Location;
  total: number;
  counts: Partial<Record<Category, number>>;
  elapsed_ms: number;
}

export interface Sample {
  raw: string;
  cleaned: string;
}

export interface Mismatch {
  input: string;
  mode: LowerMode;
  expected_category: string;
  server_category: string;
  expected_cleaned: string;
  server_cleaned: string;
}

export interface SelfCheck {
  checked: number;
  agreed: number;
  mismatches: Mismatch[];
  server_version: string;
}

export interface Suggestion {
  location: string;
  action: Action;
  reason: string;
}

export interface PlanInput {
  target: Location;
  sources: { location: Location; action: Action }[];
  mode: LowerMode;
  fill_target: boolean;
}

export type StepKind = "normalize_target" | "link" | "fill_target" | "normalize_source";

export interface Step {
  n: number;
  kind: StepKind;
  location: string;
  title: string;
  expected: number | null;
  why_unknown: string | null;
}

export interface Review {
  location: string;
  title: string;
  count: number;
  list_sql: string;
}

export interface Comparison {
  location: string;
  same: number;
  differ: number;
  target_empty: number;
  source_empty_or_bad: number;
}

export interface Plan {
  id: string;
  database: string;
  created_at: string;
  input: PlanInput;
  resolved: unknown;
  steps: Step[];
  reviews: Review[];
  comparisons: Comparison[];
  warnings: string[];
  duplicate_samples: [string, string[]][];
}

export interface Scripts {
  dry_run: string;
  migrate: string;
  rollback: string;
  readme: string;
}

export interface MigProgress {
  run_id: string;
  done: number;
  total: number;
  what: string;
}

export const migrateApi = {
  discover: (sessionId: string, runId: string) => invoke<Discovery>("mig_discover", { sessionId, runId }),
  cancel: (runId: string) => invoke<void>("mig_cancel", { runId }),
  profile: (sessionId: string, location: Location, mode: LowerMode) => invoke<Profile>("mig_profile", { sessionId, location, mode }),
  samples: (sessionId: string, location: Location, mode: LowerMode, category: Category) =>
    invoke<Sample[]>("mig_samples", { sessionId, location, mode, category }),
  selfcheck: (sessionId: string) => invoke<SelfCheck>("mig_selfcheck", { sessionId }),
  suggest: (sessionId: string, target: Location, sources: Location[]) =>
    invoke<Suggestion[]>("mig_suggest", { sessionId, input: { target, sources } }),
  plan: (sessionId: string, runId: string, input: PlanInput) => invoke<Plan>("mig_plan", { sessionId, runId, input }),
  scripts: (plan: Plan) => invoke<Scripts>("mig_scripts", { plan }),
  /** Writes README + 3 SQL files to a new folder in Downloads; returns the folder. */
  export: (plan: Plan) => invoke<string>("mig_export", { plan }),
  onProgress: (f: (p: MigProgress) => void): Promise<UnlistenFn> => listen<MigProgress>("mig-progress", (e) => f(e.payload)),
};
