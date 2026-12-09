// The color theme. Stored in the browser; `system` follows the OS setting.
// index.html applies the stored theme before the app loads, so there is no flash.

import { useSyncExternalStore } from 'react';

export type ThemeChoice = 'system' | 'night' | 'day' | 'nord';

export const THEMES: { id: ThemeChoice; label: string; hint: string; swatch: [string, string, string] }[] = [
  { id: 'system', label: 'System', hint: 'Night or Day, as your computer is set.', swatch: ['#1e1e2e', '#eff1f5', '#b4befe'] },
  { id: 'night', label: 'Night', hint: 'Soft dark, easy on the eyes.', swatch: ['#1e1e2e', '#313244', '#b4befe'] },
  { id: 'day', label: 'Day', hint: 'Calm light theme.', swatch: ['#ffffff', '#dce0e8', '#5865e8'] },
  { id: 'nord', label: 'Nord', hint: 'Cool arctic blues.', swatch: ['#2e3440', '#3b4252', '#88c0d0'] },
];

const KEY = 'questr.theme';
const listeners = new Set<() => void>();
const dark = window.matchMedia('(prefers-color-scheme: dark)');

function stored(): ThemeChoice {
  const value = localStorage.getItem(KEY);
  return THEMES.some((t) => t.id === value) ? (value as ThemeChoice) : 'system';
}

function apply() {
  const choice = stored();
  document.documentElement.dataset.theme = choice === 'system' ? (dark.matches ? 'night' : 'day') : choice;
}

dark.addEventListener('change', apply);
apply();

export function setTheme(choice: ThemeChoice) {
  localStorage.setItem(KEY, choice);
  apply();
  listeners.forEach((l) => l());
}

export function useTheme(): ThemeChoice {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    stored,
  );
}
