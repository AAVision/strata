// Every backend call goes through here: errors anywhere become notifications,
// and long-running processes announce when they finish.
import { invoke as tauriInvoke, type InvokeArgs } from "@tauri-apps/api/core";
import { notify } from "./notify";

interface Spec {
  label: string;
  /** Announce success (processes the user waits for). */
  done?: boolean;
  /** Errors are shown inline while typing; don't notify. */
  quiet?: boolean;
  /** One-line result summary for the notification. */
  summary?: (r: unknown) => string | undefined;
}

const count = (r: unknown, key: string): number | undefined => {
  const v = r && typeof r === "object" ? (r as Record<string, unknown>)[key] : undefined;
  return typeof v === "number" ? v : undefined;
};
const events = (r: unknown) => {
  const n = count(r, "total");
  return n === undefined ? undefined : `${n.toLocaleString("en")} events`;
};

const SPECS: Record<string, Spec> = {
  preview_url: { label: "Reading the URL", quiet: true },
  check_sql: { label: "SQL check", quiet: true },
  cw_parse_keys: { label: "Reading pasted keys", quiet: true },
  connect: { label: "Connect", done: true, summary: (r) => (r as { label?: string })?.label },
  disconnect: { label: "Disconnect" },
  save_connection: { label: "Save connection", done: true },
  delete_connection: { label: "Delete connection", done: true },
  run_doctor: { label: "Safety check", done: true },
  discover_schema: { label: "Schema discovery" },
  era_scan: { label: "Dig Site scan", done: true },
  era_demo: { label: "Demo Dig Site scan", done: true },
  era_report_html: { label: "Report export" },
  era_report_save: { label: "Report export", done: true, summary: (r) => (typeof r === "string" ? r : undefined) },
  seance_tables: { label: "Loading Séance tables" },
  seance_summon: { label: "Séance", done: true, summary: (r) => ((r as { found?: boolean })?.found === false ? "row not found" : "row summoned") },
  seance_reveal: { label: "Reveal field" },
  seance_checkup: { label: "Row health check" },
  seance_find: { label: "Find by value", done: true, summary: (r) => `${(r as { rows?: unknown[] })?.rows?.length ?? 0} rows found` },
  era_reveal: { label: "Showing values", quiet: true },
  mig_discover: { label: "Email search", done: true, summary: (r) => `${(r as { candidates?: unknown[] })?.candidates?.length ?? 0} places found` },
  mig_cancel: { label: "Cancel", quiet: true },
  mig_profile: { label: "Measuring emails" },
  mig_samples: { label: "Email examples", quiet: true },
  mig_selfcheck: { label: "Email rules check" },
  mig_suggest: { label: "Suggesting actions", quiet: true },
  mig_plan: { label: "Email migration plan", done: true, summary: (r) => `${(r as { steps?: unknown[] })?.steps?.length ?? 0} steps` },
  mig_scripts: { label: "Plan files", quiet: true },
  spider_columns: { label: "Loading columns", quiet: true },
  spider_run: { label: "Column spider", done: true, summary: (r) => `${(r as { copies?: { kind: string }[] })?.copies?.filter((c) => c.kind !== "weak").length ?? 0} places with copies` },
  spider_samples: { label: "Examples", quiet: true },
  spider_suggest: { label: "Suggesting actions", quiet: true },
  spider_plan: { label: "Migration plan", done: true, summary: (r) => `${(r as { steps?: unknown[] })?.steps?.length ?? 0} steps` },
  spider_scripts: { label: "Plan files", quiet: true },
  spider_export: { label: "Migration files saved", done: true, summary: (r) => (typeof r === "string" ? r : undefined) },
  spider_report_save: { label: "Report saved", done: true, summary: (r) => (typeof r === "string" ? r : undefined) },
  mig_export: { label: "Migration files saved", done: true, summary: (r) => (typeof r === "string" ? r : undefined) },
  ev_query: { label: "Log query", done: true, summary: events },
  ev_correlate: {
    label: "Linking logs to the database",
    done: true,
    summary: (r) => `${(count(r, "links_existing") ?? 0).toLocaleString("en")} rows found, ${(count(r, "links_missing") ?? 0).toLocaleString("en")} absent`,
  },
  demo_logs: { label: "Demo logs", done: true, summary: events },
  demo_correlate: { label: "Demo linking", done: true },
  cw_query: { label: "CloudWatch query", done: true, summary: events },
  cw_insights_run: { label: "Logs Insights query", done: true },
  cw_validate: { label: "CloudWatch access check", done: true },
  cw_source_save: { label: "Save CloudWatch source", done: true },
  cw_source_delete: { label: "Delete CloudWatch source" },
  cw_log_groups: { label: "Listing CloudWatch log groups" },
  cw_follow_start: { label: "CloudWatch follow" },
  cw_follow_poll: { label: "CloudWatch follow" },
  cw_page: { label: "Loading events" },
};

function message(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

const cancelled = (msg: string) => /cancel/i.test(msg);

export async function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  const spec = SPECS[cmd];
  const t0 = performance.now();
  try {
    const r = await tauriInvoke<T>(cmd, args);
    if (spec?.done) {
      const secs = (performance.now() - t0) / 1000;
      const extra = spec.summary?.(r);
      notify("success", `${spec.label} finished`, [extra, secs >= 1 ? `${secs.toFixed(1)} s` : null].filter(Boolean).join(" · "));
    }
    return r;
  } catch (e) {
    const msg = message(e);
    if (!spec?.quiet) {
      const label = spec?.label ?? cmd.replace(/_/g, " ");
      if (cancelled(msg)) notify("info", `${label} cancelled`);
      else notify("error", `${label} failed`, msg);
    }
    throw e;
  }
}
