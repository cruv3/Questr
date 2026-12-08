// Thin wrapper around fetch for the Questr API. Types come from the backend
// (see src/api/generated, written by `cargo test` in backend/).

import type { Activity } from './generated/Activity';
import type { AddJobResponse } from './generated/AddJobResponse';
import type { JobDetail } from './generated/JobDetail';
import type { JobSummary } from './generated/JobSummary';
import type { LogEntry } from './generated/LogEntry';
import type { Profile } from './generated/Profile';
import type { RunCard } from './generated/RunCard';
import type { RunView } from './generated/RunView';
import type { Settings } from './generated/Settings';
import type { SettingsView } from './generated/SettingsView';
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
    headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    throw new ApiError(res.status, data?.error ?? `Request failed (${res.status})`);
  }
  return data as T;
}

type Ok = { ok: boolean };

export const api = {
  status: () => request<SystemStatus>('GET', '/status'),
  settings: () => request<SettingsView>('GET', '/settings'),
  saveSettings: (settings: Settings) => request<SettingsView>('PUT', '/settings', settings),
  profile: () => request<Profile>('GET', '/profile'),
  saveProfile: (profile: Profile) => request<Profile>('PUT', '/profile', profile),

  activity: () => request<Activity>('GET', '/activity'),
  jobs: () => request<JobSummary[]>('GET', '/jobs'),
  job: (id: number) => request<JobDetail>('GET', `/jobs/${id}`),
  addJob: (url: string) => request<AddJobResponse>('POST', '/jobs', { url }),
  deleteJob: (id: number) => request<Ok>('DELETE', `/jobs/${id}`),
  rerunJob: (id: number) => request<RunView>('POST', `/jobs/${id}/runs`),

  run: (id: number) => request<RunCard>('GET', `/runs/${id}`),
  stopRun: (id: number) => request<Ok>('POST', `/runs/${id}/stop`),
  retryRun: (id: number) => request<Ok>('POST', `/runs/${id}/retry`),
  stepLog: (id: number) => request<LogEntry[]>('GET', `/steps/${id}/log`),
  steer: (id: number, text: string) => request<Ok>('POST', `/steps/${id}/steer`, { text }),
};

export const pdfUrl = (documentId: number) => `/api/documents/${documentId}/pdf`;
