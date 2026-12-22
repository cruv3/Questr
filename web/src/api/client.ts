// Thin wrapper around fetch for the Questr API. Types come from the backend
// (see src/api/generated, written by `cargo test` in backend/).

import type { Activity } from './generated/Activity';
import type { ChatSummary } from './generated/ChatSummary';
import type { ChatView } from './generated/ChatView';
import type { AddJobResponse } from './generated/AddJobResponse';
import type { ApplyMode } from './generated/ApplyMode';
import type { BrowserView } from './generated/BrowserView';
import type { SiteLogin } from './generated/SiteLogin';
import type { SaveSiteLogin } from './generated/SaveSiteLogin';
import type { SavedAnswer } from './generated/SavedAnswer';
import type { UserRequest } from './generated/UserRequest';
import type { DiscussResponse } from './generated/DiscussResponse';
import type { ExtraDocument } from './generated/ExtraDocument';
import type { GeneralCv } from './generated/GeneralCv';
import type { IdeasView } from './generated/IdeasView';
import type { JobDetail } from './generated/JobDetail';
import type { JobMark } from './generated/JobMark';
import type { Approval } from './generated/Approval';
import type { JobSummary } from './generated/JobSummary';
import type { LogEntry } from './generated/LogEntry';
import type { Profile } from './generated/Profile';
import type { RunCard } from './generated/RunCard';
import type { RunView } from './generated/RunView';
import type { Settings } from './generated/Settings';
import type { SearchPlan } from './generated/SearchPlan';
import type { SignatureView } from './generated/SignatureView';
import type { SettingsView } from './generated/SettingsView';
import type { DocumentFeedback } from './generated/DocumentFeedback';
import type { ConnectMail } from './generated/ConnectMail';
import type { Discovery } from './generated/Discovery';
import type { EmailMessage } from './generated/EmailMessage';
import type { EmailView } from './generated/EmailView';
import type { MailPatch } from './generated/MailPatch';
import type { MailView } from './generated/MailView';
import type { JobRule } from './generated/JobRule';
import type { RateRequest } from './generated/RateRequest';
import type { SetupPatch } from './generated/SetupPatch';
import type { SetupView } from './generated/SetupView';
import type { SourcesView } from './generated/SourcesView';
import type { SystemStatus } from './generated/SystemStatus';
import type { BulkResult } from './generated/BulkResult';
import type { RunNowResult } from './generated/RunNowResult';
import type { ScoreWhich } from './generated/ScoreWhich';
import type { CodexUsage } from './generated/CodexUsage';
import type { CodexLoginView } from './generated/CodexLoginView';
import type { LogLevel } from './generated/LogLevel';
import type { LogsView } from './generated/LogsView';
import { reportProblem } from '../lib/report';

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  // Form data and files (a Blob carries its own content type) go as they are.
  const raw = body instanceof FormData || body instanceof Blob;
  const siteLogin = path.startsWith('/site-logins');
  const res = await fetch(`/api${path}`, {
    method,
    ...(siteLogin && { redirect: 'error', cache: 'no-store' }),
    headers: body === undefined || raw ? undefined : { 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
  });
  const data = await res.json().catch(() => null);
  if (!res.ok) {
    const message = data?.error ?? `Request failed (${res.status})`;
    // The backend logs its own 5xx errors with details; a refused request is
    // only seen here. A missing thing on a GET is normal (deleted meanwhile).
    if (!siteLogin && res.status < 500 && !(method === 'GET' && res.status === 404)) {
      reportProblem('warn', `${method} /api${path} → ${res.status}: ${message}`);
    }
    throw new ApiError(res.status, message);
  }
  return data as T;
}

type Ok = { ok: boolean };

export const api = {
  status: () => request<SystemStatus>('GET', '/status'),
  logs: (level: LogLevel) => request<LogsView>('GET', `/logs?level=${level}`),
  clearLogs: () => request<Ok>('DELETE', '/logs'),
  codexUsage: () => request<CodexUsage>('GET', '/codex/usage'),
  codexLogin: () => request<CodexLoginView>('GET', '/codex/login'),
  startCodexLogin: () => request<CodexLoginView>('POST', '/codex/login'),
  cancelCodexLogin: () => request<CodexLoginView>('DELETE', '/codex/login'),
  codexApiKey: (key: string) => request<CodexLoginView>('POST', '/codex/api-key', { key }),
  settings: () => request<SettingsView>('GET', '/settings'),
  saveSettings: (settings: Settings) => request<SettingsView>('PUT', '/settings', settings),
  profile: () => request<Profile>('GET', '/profile'),
  saveProfile: (profile: Profile) => request<Profile>('PUT', '/profile', profile),
  generalCvs: () => request<GeneralCv[]>('GET', '/profile/cvs'),
  extraDocuments: () => request<ExtraDocument[]>('GET', '/profile/extras'),
  uploadExtraDocument: (label: string, file: File) => {
    const form = new FormData();
    form.append('label', label);
    form.append('file', file);
    return request<ExtraDocument[]>('POST', '/profile/extras', form);
  },
  deleteExtraDocument: (id: number) => request<ExtraDocument[]>('DELETE', `/profile/extras/${id}`),
  makeSmallCopy: (id: number) => request<ExtraDocument[]>('POST', `/profile/extras/${id}/small`),
  approveSmallCopy: (id: number) => request<ExtraDocument[]>('POST', `/profile/extras/${id}/small/approve`),
  discardSmallCopy: (id: number) => request<ExtraDocument[]>('DELETE', `/profile/extras/${id}/small`),
  signature: () => request<SignatureView>('GET', '/profile/signature'),
  saveSignature: (png: Blob) => request<SignatureView>('PUT', '/profile/signature', png),
  deleteSignature: () => request<SignatureView>('DELETE', '/profile/signature'),

  activity: () => request<Activity>('GET', '/activity'),
  jobs: () => request<JobSummary[]>('GET', '/jobs'),
  job: (id: number) => request<JobDetail>('GET', `/jobs/${id}`),
  addJob: (url: string) => request<AddJobResponse>('POST', '/jobs', { url }),
  deleteJob: (id: number) => request<Ok>('DELETE', `/jobs/${id}`),
  rerunJob: (id: number) => request<RunView>('POST', `/jobs/${id}/runs`),
  prepareJob: (id: number) => request<RunView>('POST', `/jobs/${id}/prepare`),
  applyJob: (id: number, mode: ApplyMode) => request<RunView>('POST', `/jobs/${id}/apply`, { mode }),
  approvals: () => request<Approval[]>('GET', '/approvals'),
  declineJob: (id: number) => request<Approval[]>('POST', `/jobs/${id}/decline`),
  markJob: (id: number, mark: JobMark) => request<JobSummary>('POST', `/jobs/${id}/mark`, { mark }),
  stopAll: () => request<Ok>('POST', '/activity/stop'),
  resume: () => request<Ok>('POST', '/activity/resume'),
  runNow: () => request<RunNowResult>('POST', '/activity/run-now'),
  scoreAll: (which: ScoreWhich) => request<BulkResult>('POST', '/jobs/score', { which }),
  applyMatches: () => request<BulkResult>('POST', '/jobs/apply-matches'),
  archiveBelow: () => request<BulkResult>('POST', '/jobs/archive-below'),

  mail: () => request<MailView>('GET', '/mail'),
  patchMail: (patch: MailPatch) => request<MailView>('PATCH', '/mail', patch),
  checkMail: () => request<MailView>('POST', '/mail/check'),
  discoverMail: (address: string) => request<Discovery>('POST', '/mail/discover', { address }),
  connectMail: (body: ConnectMail) => request<MailView>('PUT', '/mail/account', body),
  disconnectMail: () => request<MailView>('DELETE', '/mail/account'),
  emailMessage: (id: number) => request<EmailMessage>('GET', `/mail/${id}/message`),
  openEmails: () => request<EmailView[]>('GET', '/mail/open'),
  emailDone: (id: number) => request<EmailView[]>('POST', `/mail/${id}/done`),
  replyEmail: (id: number, instruction: string) =>
    request<EmailView[]>('POST', `/mail/${id}/reply`, { instruction }),
  sendReply: (id: number, subject: string, text: string) =>
    request<EmailView[]>('POST', `/mail/${id}/reply/send`, { subject, text }),
  discardReply: (id: number) => request<EmailView[]>('DELETE', `/mail/${id}/reply`),

  run: (id: number) => request<RunCard>('GET', `/runs/${id}`),
  failedRuns: () => request<RunCard[]>('GET', '/runs/failed'),
  hideRun: (id: number) => request<Ok>('POST', `/runs/${id}/hide`),
  stopRun: (id: number) => request<Ok>('POST', `/runs/${id}/stop`),
  retryLimited: () => request<BulkResult>('POST', '/runs/retry-limited'),
  retryRun: (id: number) => request<Ok>('POST', `/runs/${id}/retry`),
  stepLog: (id: number) => request<LogEntry[]>('GET', `/steps/${id}/log`),
  steer: (id: number, text: string) => request<Ok>('POST', `/steps/${id}/steer`, { text }),

  requests: () => request<UserRequest[]>('GET', '/requests'),
  answerRequest: (id: number, body: { text?: string; cancel?: boolean; remember?: boolean }) =>
    request<Ok>('POST', `/requests/${id}/answer`, body),
  answers: () => request<SavedAnswer[]>('GET', '/answers'),
  updateAnswer: (id: number, answer: string) => request<SavedAnswer[]>('PUT', `/answers/${id}`, { answer }),
  deleteAnswer: (id: number) => request<SavedAnswer[]>('DELETE', `/answers/${id}`),
  browser: () => request<BrowserView>('GET', '/browser'),
  openTab: (url: string) => request<{ targetId: string }>('POST', '/browser/tabs', { url }),
  siteLogins: () => request<SiteLogin[]>('GET', '/site-logins'),
  saveSiteLogin: (body: SaveSiteLogin) => request<SiteLogin[]>('PUT', '/site-logins', body),
  toggleSiteLogin: (id: number, automatic: boolean) =>
    request<SiteLogin[]>('PATCH', `/site-logins/${id}`, { automatic }),
  forgetSiteLogin: (id: number) => request<SiteLogin[]>('DELETE', `/site-logins/${id}`),
  signInToSite: (targetId: string, id: number) =>
    request<{ message: string; submitted: boolean }>('POST', '/site-logins/sign-in', { targetId, id }),

  sources: () => request<SourcesView>('GET', '/sources'),
  saveSearchPlan: (plan: SearchPlan) => request<SearchPlan>('PUT', '/sources/plan', plan),
  addSource: (body: { url?: string; preset?: string }) =>
    request<{ id: number; duplicate: boolean }>('POST', '/sources', body),
  updateSource: (id: number, body: { enabled?: boolean; name?: string; useBrowser?: boolean }) =>
    request<Ok>('PATCH', `/sources/${id}`, body),
  deleteSource: (id: number) => request<Ok>('DELETE', `/sources/${id}`),
  learnSource: (id: number) => request<Ok>('POST', `/sources/${id}/learn`),
  discoverSources: () => request<Ok>('POST', '/sources/discover'),
  addSuggestion: (id: number) => request<{ id: number; duplicate: boolean }>('POST', `/sources/suggestions/${id}/add`),
  dismissSuggestion: (id: number) => request<Ok>('POST', `/sources/suggestions/${id}/dismiss`),
  scanNow: (sourceId?: number) => request<Ok>('POST', '/sources/scan', sourceId === undefined ? {} : { sourceId }),
  taskLog: (id: number) => request<LogEntry[]>('GET', `/tasks/${id}/log`),
  stopTask: (id: number) => request<Ok>('POST', `/tasks/${id}/stop`),
  steerTask: (id: number, text: string) => request<Ok>('POST', `/tasks/${id}/steer`, { text }),

  assistant: () => request<ChatView>('GET', '/assistant'),
  chats: () => request<ChatSummary[]>('GET', '/assistant/chats'),
  newChat: () => request<ChatView>('POST', '/assistant/chats'),
  deleteChat: (chatId: number) => request<Ok>('DELETE', `/assistant/chats/${chatId}`),
  chat: (chatId: number) => request<ChatView>('GET', `/assistant/chats/${chatId}`),
  sendMessage: (chatId: number, message: { text: string; jobId?: number | null; file?: File | null }) => {
    const form = new FormData();
    form.append('text', message.text);
    if (message.jobId != null) form.append('jobId', String(message.jobId));
    if (message.file) form.append('file', message.file);
    return request<Ok>('POST', `/assistant/chats/${chatId}/messages`, form);
  },
  stopChat: (chatId: number) => request<Ok>('POST', `/assistant/chats/${chatId}/stop`),
  undoChange: (changeId: number) => request<Ok>('POST', `/assistant/changes/${changeId}/undo`),

  ideas: () => request<IdeasView>('GET', '/ideas'),
  reviewIdeas: () => request<IdeasView>('POST', '/ideas/review'),
  applyIdea: (id: number) => request<IdeasView>('POST', `/ideas/${id}/apply`),
  undoIdea: (id: number) => request<IdeasView>('POST', `/ideas/${id}/undo`),
  dismissIdea: (id: number) => request<IdeasView>('POST', `/ideas/${id}/dismiss`),
  discussIdea: (id: number, answer?: string, chatId?: number) =>
    request<DiscussResponse>('POST', `/ideas/${id}/discuss`, { answer: answer ?? null, chatId }),

  setup: () => request<SetupView>('GET', '/setup'),
  patchSetup: (patch: SetupPatch) => request<SetupView>('PATCH', '/setup', patch),
  rateJob: (rating: RateRequest) => request<Ok>('POST', '/setup/ratings', rating),
  unrateJob: (jobId: number) => request<Ok>('DELETE', `/setup/ratings/${jobId}`),
  saveRules: (rules: JobRule[]) => request<SetupView>('PUT', '/setup/rules', { rules }),
  learnFromRatings: () => request<Ok>('POST', '/setup/learn'),
  buildSearch: () => request<Ok>('POST', '/setup/search'),
  documentFeedback: (feedback: DocumentFeedback) => request<Ok>('POST', '/setup/feedback', feedback),
};

// `at` (the document's createdAt) busts the browser's cache: a writing step
// that saves again replaces its version.
export const pdfUrl = (documentId: number, at?: number) => `/api/documents/${documentId}/pdf${at ? `?v=${at}` : ''}`;
/** One page as an image, counted from 1. */
export const pageUrl = (documentId: number, page: number, at?: number) =>
  `/api/documents/${documentId}/pages/${page}${at ? `?v=${at}` : ''}`;
