// Thin wrapper around fetch for the Questr API. Types come from the backend
// (see src/api/generated, written by `cargo test` in backend/).

import type { AuthStatus } from './generated/AuthStatus';
import type { LoginRequest } from './generated/LoginRequest';
import type { Settings } from './generated/Settings';
import type { SettingsView } from './generated/SettingsView';
import type { SetupRequest } from './generated/SetupRequest';
import type { SystemStatus } from './generated/SystemStatus';

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await fetch(`/api${path}`, {
    method,
    credentials: 'same-origin',
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    throw new ApiError(res.status, data?.error ?? `Request failed (${res.status})`);
  }
  return data as T;
}

export const api = {
  authState: () => request<AuthStatus>('GET', '/auth/state'),
  setup: (req: SetupRequest) => request<AuthStatus>('POST', '/auth/setup', req),
  login: (req: LoginRequest) => request<AuthStatus>('POST', '/auth/login', req),
  logout: () => request<AuthStatus>('POST', '/auth/logout'),
  status: () => request<SystemStatus>('GET', '/status'),
  settings: () => request<SettingsView>('GET', '/settings'),
  saveSettings: (settings: Settings) => request<SettingsView>('PUT', '/settings', settings),
};
