// App-wide notifications: in-app toasts, a history for the bell, and native
// OS notifications while the window is in the background. Local only.
import { useSyncExternalStore } from "react";

export type NotifyKind = "error" | "success" | "info";

export interface Note {
  id: number;
  kind: NotifyKind;
  title: string;
  body?: string;
  at: number;
  read: boolean;
}

const MAX_HISTORY = 100;
let notes: Note[] = [];
let nextId = 1;
const listeners = new Set<() => void>();

function emit() {
  for (const l of listeners) l();
}

function subscribe(l: () => void) {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

/** Newest first. */
export function useNotes(): Note[] {
  return useSyncExternalStore(subscribe, () => notes);
}

export function markAllRead() {
  if (notes.some((n) => !n.read)) {
    notes = notes.map((n) => (n.read ? n : { ...n, read: true }));
    emit();
  }
}

export function clearNotes() {
  notes = [];
  emit();
}

// Same title+body within 3 s is one notification (e.g. a failing poll loop).
let last: { key: string; at: number } | null = null;

export function notify(kind: NotifyKind, title: string, body?: string) {
  const key = `${kind}|${title}|${body ?? ""}`;
  const now = Date.now();
  if (last && last.key === key && now - last.at < 3000) return;
  last = { key, at: now };
  const n: Note = { id: nextId++, kind, title, body: body ? body.slice(0, 600) : undefined, at: now, read: false };
  notes = [n, ...notes].slice(0, MAX_HISTORY);
  emit();
  void native(n);
}

// ---- OS notifications (macOS Notification Center etc.) ----

const OS_KEY = "strata.notify.os";
let permission: "unknown" | "granted" | "denied" = "unknown";

export function osEnabled(): boolean {
  try {
    return localStorage.getItem(OS_KEY) !== "off";
  } catch {
    return true;
  }
}

export function setOsEnabled(on: boolean) {
  try {
    localStorage.setItem(OS_KEY, on ? "on" : "off");
  } catch {
    /* storage unavailable */
  }
  syncOs();
}

interface OsState {
  enabled: boolean;
  permission: "unknown" | "granted" | "denied";
}
let osState: OsState = { enabled: osEnabled(), permission: "unknown" };

function syncOs() {
  osState = { enabled: osEnabled(), permission };
  emit();
}

/** OS-notification switch and permission, for the bell panel. */
export function useOsState(): OsState {
  return useSyncExternalStore(subscribe, () => osState);
}

/** Ask the OS once (at startup) so the first real notification is not lost to the prompt. */
export async function ensureOsPermission(): Promise<typeof permission> {
  if (!("__TAURI_INTERNALS__" in window)) return "denied";
  try {
    const mod = await import("@tauri-apps/plugin-notification");
    permission = (await mod.isPermissionGranted()) || (await mod.requestPermission()) === "granted" ? "granted" : "denied";
  } catch {
    permission = "denied";
  }
  syncOs();
  return permission;
}

/** Every notification also goes to the OS, unless switched off in the bell panel. */
async function native(n: Note) {
  if (!osEnabled() || !("__TAURI_INTERNALS__" in window)) return;
  try {
    if (permission === "unknown") await ensureOsPermission();
    if (permission !== "granted") return;
    const mod = await import("@tauri-apps/plugin-notification");
    const icon = n.kind === "error" ? "⚠️ " : n.kind === "success" ? "✅ " : "";
    mod.sendNotification({ title: `${icon}${n.title}`, body: n.body ?? "" });
  } catch {
    // OS notifications unavailable: the in-app toast still shows.
  }
}
