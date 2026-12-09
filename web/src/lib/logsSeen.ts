// When the user last looked at the Logs page, so the sidebar can say "new".

import { useSyncExternalStore } from 'react';

const KEY = 'questr.logsSeen';
const listeners = new Set<() => void>();

const read = () => Number(localStorage.getItem(KEY) ?? 0);

export function markLogsSeen() {
  localStorage.setItem(KEY, String(Date.now()));
  listeners.forEach((l) => l());
}

export function useLogsSeen(): number {
  return useSyncExternalStore((l) => {
    listeners.add(l);
    return () => listeners.delete(l);
  }, read);
}
