// Problems in the web UI go to Questr's log (Logs page), next to the backend's.
// Reports are best-effort: a failing report is dropped, never reported again.

import type { ClientReport } from '../api/generated/ClientReport';

const recent = new Map<string, number>();
const SAME_MESSAGE_MS = 15_000;

export function reportProblem(level: ClientReport['level'], message: string, detail?: string) {
  const now = Date.now();
  // The same problem in a render loop is reported once.
  if ((recent.get(message) ?? 0) > now - SAME_MESSAGE_MS) return;
  recent.set(message, now);
  if (recent.size > 100) recent.clear();
  const body: ClientReport = { level, message, detail: detail ?? null, page: location.pathname + location.search };
  fetch('/api/logs/client', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
    keepalive: true,
  }).catch(() => {});
}

/** Script errors and rejected promises nobody handled. Call once at startup. */
export function catchUnhandled() {
  window.addEventListener('error', (e) => {
    // Errors of images or scripts that failed to load have no `error`.
    if (!e.error && !e.message) return;
    reportProblem('error', e.message || String(e.error), e.error?.stack);
  });
  window.addEventListener('unhandledrejection', (e) => {
    const reason = e.reason;
    const message = reason instanceof Error ? reason.message : String(reason);
    reportProblem('error', `Unhandled: ${message}`, reason instanceof Error ? reason.stack : undefined);
  });
}
