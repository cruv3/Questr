import type { DocumentKind } from '../api/generated/DocumentKind';
import type { EmailKind } from '../api/generated/EmailKind';
import type { Idea } from '../api/generated/Idea';
import type { IdeaArea } from '../api/generated/IdeaArea';
import type { JobSummary } from '../api/generated/JobSummary';
import type { Outcome } from '../api/generated/Outcome';
import type { RequestKind } from '../api/generated/RequestKind';
import type { RunStatus } from '../api/generated/RunStatus';
import type { StepKind } from '../api/generated/StepKind';

export const STEP_LABEL: Record<StepKind, string> = {
  score: 'Score',
  cover_letter: 'Application text',
  cv: 'CV',
  apply: 'Apply',
};

export const DOCUMENT_LABEL: Record<DocumentKind, string> = {
  cover_letter: 'Cover letter',
  cv: 'CV',
};

export const OUTCOME_LABEL: Record<Outcome, string> = {
  submitted: 'Submitted',
  maybe_submitted: 'Probably submitted',
  filled: 'Filled in, not submitted',
  not_possible: 'Not possible',
};

export const EMAIL_KIND_LABEL: Record<EmailKind, string> = {
  confirmation: 'Received',
  rejection: 'Rejection',
  interview: 'Interview',
  question: 'Question',
  offer: 'Offer',
  other: 'Email',
};

/** What the employer answered, as the job list shows it. */
export const RESPONSE_LABEL: Record<string, string> = {
  rejected: 'Rejected',
  interview: 'Interview',
  offer: 'Offer',
};

export const REQUEST_LABEL: Record<RequestKind, string> = {
  login: 'Log in',
  captcha: 'Solve a captcha',
  question: 'Question',
  check: 'Check the form',
};

export const RUN_LABEL: Record<RunStatus, string> = {
  queued: 'Queued',
  running: 'Running',
  done: 'Done',
  failed: 'Failed',
  cancelled: 'Stopped',
};

/** "Senior Engineer @ Example GmbH", or the link while the job is unread. */
export function jobTitle(job: JobSummary): string {
  if (!job.title) return shortUrl(job.url);
  return job.company ? `${job.title} @ ${job.company}` : job.title;
}

export function shortUrl(url: string): string {
  try {
    const u = new URL(url);
    const path = u.pathname.length > 32 ? `${u.pathname.slice(0, 32)}…` : u.pathname;
    return `${u.hostname.replace(/^www\./, '')}${path}`;
  } catch {
    return url;
  }
}

/** Why a job does not fit: quick choices on job ratings. */
export const DISLIKE_REASONS = [
  'Too far',
  'Wrong role',
  'Wrong tech',
  'Too junior',
  'Too senior',
  'Agency',
  'Salary',
  'Company',
];

export const AREA_LABEL: Record<IdeaArea, string> = {
  cv: 'CV',
  preferences: 'What you look for',
  search: 'Search',
  writing: 'Writing style',
};

export const PRIORITY_LABEL: Record<number, string> = { 1: 'Important', 2: 'Worth doing', 3: 'Nice to have' };

/** The Apply button of an idea, in words for its change. */
export function applyLabelOf(idea: Idea): string {
  switch (idea.action?.type) {
    case 'addSearchTerms':
      return idea.action.remove.length > 0 ? 'Change search' : 'Add to search';
    case 'useSmallerCopy':
      return 'Use the smaller copy';
    default:
      return 'Apply';
  }
}
