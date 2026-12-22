import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { BellOff, CircleX, EyeOff, Globe, PenLine, RotateCcw, Send, ShieldAlert, ThumbsDown } from 'lucide-react';
import type { ApplyMode } from '../api/generated/ApplyMode';
import type { Approval } from '../api/generated/Approval';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { RunCard } from '../api/generated/RunCard';
import type { SourceView } from '../api/generated/SourceView';
import { EarlierApplications } from '../components/EarlierApplications';
import { EmailCard } from '../components/EmailCard';
import { EmptyState, PageHeader } from '../components/Page';
import { UsageLimitBanner } from '../components/UsageLimitBanner';
import { RequestCard } from '../components/RequestCard';
import { timeAgo } from '../lib/format';
import { STEP_LABEL, jobTitle } from '../lib/labels';
import { siteChecks } from '../lib/siteChecks';
import { useOpenInBrowser } from '../lib/useOpenInBrowser';

export function NeedsYouPage() {
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const requests = useQuery({ queryKey: ['requests'], queryFn: api.requests });
  const failed = useQuery({ queryKey: ['run', 'failed'], queryFn: api.failedRuns });
  const mail = useQuery({ queryKey: ['mail', 'open'], queryFn: api.openEmails });
  const approvals = useQuery({ queryKey: ['approvals'], queryFn: api.approvals });
  const sources = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const checks = siteChecks(sources.data?.sources);
  const ready = approvals.data ?? [];
  const open = requests.data ?? [];
  const limitedIds = new Set(activity.data?.limitRunIds);
  const runs = (failed.data ?? []).filter(({ run }) => !limitedIds.has(run.id));
  const limited = (failed.data ?? []).filter(({ run }) => limitedIds.has(run.id));
  const emails = mail.data ?? [];
  const empty = !open.length && !runs.length && !emails.length && !ready.length && !checks.length
    && !limitedIds.size && !activity.data?.usageLimit;

  return (
    <>
      <PageHeader
        title="Needs you"
        description="What waits for you: logins, captchas, questions and forms to check while Questr applies, job sites behind a check, jobs ready to apply to, mail from employers, and work that failed."
      />
      <UsageLimitBanner activity={activity.data} />
      {limited.length > 0 && (
        <details className="limited-runs">
          <summary>Show affected jobs{limitedIds.size > limited.length && ` (latest ${limited.length})`}</summary>
          <div className="failed-list">
            {limited.map((card) => <FailedRun key={card.run.id} card={card} limited />)}
          </div>
        </details>
      )}
      {(requests.error ?? failed.error ?? mail.error) && (
        <p className="error">{(requests.error ?? failed.error ?? mail.error)?.message}</p>
      )}
      {empty ? (
        <EmptyState icon={BellOff} title="Nothing waits for you">
          When an agent fills in an application and needs a login, a captcha solved or a fact that is not in your
          profile, it asks here and waits. Mail from employers that needs an answer and failed work show up here too.
        </EmptyState>
      ) : (
        <>
          {open.length > 0 && (
            <div className="request-list">
              {open.map((r) => (
                <RequestCard key={r.id} request={r} />
              ))}
            </div>
          )}
          {checks.length > 0 && (
            <div className="request-list">
              {checks.map((s) => (
                <SiteCheckCard key={s.id} source={s} />
              ))}
            </div>
          )}
          {ready.length > 0 && (
            <section className="email-cards">
              <h2>Ready to apply</h2>
              <p className="muted small">
                Good matches with application documents ready. Check them on the job, then apply or leave them.
              </p>
              <div className="request-list">
                {ready.map((a) => (
                  <ApprovalCard key={a.job.id} approval={a} />
                ))}
              </div>
            </section>
          )}
          {emails.length > 0 && (
            <section className="email-cards">
              <h2>Mail</h2>
              <div className="request-list">
                {emails.map((e) => (
                  <EmailCard key={e.id} email={e} />
                ))}
              </div>
            </section>
          )}
          {runs.length > 0 && (
            <section className="failed-list">
              <h2>Failed</h2>
              {runs.map((card) => (
                <FailedRun key={card.run.id} card={card} />
              ))}
            </section>
          )}
        </>
      )}
    </>
  );
}

/** A job site whose search stopped at a captcha: solve it in the browser, then search again. */
function SiteCheckCard({ source: s }: { source: SourceView }) {
  const openInBrowser = useOpenInBrowser();
  const learned = !!s.method;
  const again = useMutation({ mutationFn: () => (learned ? api.scanNow(s.id) : api.learnSource(s.id)) });
  return (
    <div className="request-card">
      <div className="request-head">
        <ShieldAlert size={16} />
        <strong>{s.name} shows a check</strong>
      </div>
      <p>
        The site asks for a captcha or an "are you human" check that Questr's browser cannot pass by itself. Solve it
        once in the browser; the site then usually lets Questr search for a while.
      </p>
      <div className="request-actions">
        <button className="primary" disabled={openInBrowser.isPending} onClick={() => openInBrowser.mutate(s.checkUrl!)}>
          <Globe size={14} /> Solve in the browser
        </button>
        <button disabled={again.isPending || again.isSuccess} onClick={() => again.mutate()}>
          <RotateCcw size={14} /> {again.isSuccess ? 'Started' : learned ? 'Search again' : 'Learn again'}
        </button>
      </div>
      {(openInBrowser.error ?? again.error) && (
        <p className="error small">{(openInBrowser.error ?? again.error)?.message}</p>
      )}
    </div>
  );
}

/** A good match with its documents written, waiting for the user's go. */
function ApprovalCard({ approval }: { approval: Approval }) {
  const { job } = approval;
  const queryClient = useQueryClient();
  const done = () => {
    queryClient.invalidateQueries({ queryKey: ['approvals'] });
    queryClient.invalidateQueries({ queryKey: ['job', job.id] });
    queryClient.invalidateQueries({ queryKey: ['activity'] });
  };
  const apply = useMutation({ mutationFn: (mode: ApplyMode) => api.applyJob(job.id, mode), onSuccess: done });
  const decline = useMutation({ mutationFn: () => api.declineJob(job.id), onSuccess: done });
  const busy = apply.isPending || decline.isPending;
  return (
    <div className="request-card">
      <div className="request-head">
        <Send size={16} />
        <strong>{jobTitle(job)}</strong>
        {job.score !== null && <span className="pill">{job.score}</span>}
        {job.location && <span className="muted small">· {job.location}</span>}
      </div>
      {job.scoreSummary && <p>{job.scoreSummary}</p>}
      <EarlierApplications earlier={approval.earlierApplications} />
      <div className="request-actions">
        <button className="primary" disabled={busy} onClick={() => apply.mutate('submit')}>
          <Send size={14} /> Apply
        </button>
        <button disabled={busy} onClick={() => apply.mutate('fill_only')} title="Questr fills in the form; you submit it">
          <PenLine size={14} /> Fill in only
        </button>
        <Link className="button" to={`/jobs?job=${job.id}`}>
          Check the documents
        </Link>
        <button className="quiet" disabled={busy} onClick={() => decline.mutate()} title="Do not apply to this job">
          <ThumbsDown size={14} /> Not this one
        </button>
      </div>
      {(apply.error ?? decline.error) && <p className="error small">{(apply.error ?? decline.error)?.message}</p>}
    </div>
  );
}

function FailedRun({ card, limited }: { card: RunCard; limited?: boolean }) {
  const queryClient = useQueryClient();
  const done = () => {
    queryClient.invalidateQueries({ queryKey: ['run'] });
    queryClient.invalidateQueries({ queryKey: ['job', card.job.id] });
    queryClient.invalidateQueries({ queryKey: ['activity'] });
  };
  const retry = useMutation({ mutationFn: () => api.retryRun(card.run.id), onSuccess: done });
  const hide = useMutation({ mutationFn: () => api.hideRun(card.run.id), onSuccess: done });
  const step = card.run.steps.find((s) => s.status === 'failed');

  return (
    <div className={limited ? 'request-card' : 'request-card failed'}>
      <div className="request-head">
        {!limited && <CircleX size={16} className="error" />}
        <strong>{limited ? 'Usage limit' : step ? `${STEP_LABEL[step.kind]} failed` : 'Failed'}</strong>
        <span className="muted small">· {jobTitle(card.job)}</span>
        <span className="muted small request-until">{timeAgo(card.run.finishedAt ?? card.run.createdAt)}</span>
      </div>
      {!limited && step?.error && <p className="failed-error">{step.error}</p>}
      <div className="request-actions">
        <button className="primary" onClick={() => retry.mutate()} disabled={retry.isPending}>
          <RotateCcw size={14} /> Retry
        </button>
        <Link className="button" to={`/activity/${card.run.id}`}>
          Show the log
        </Link>
        <Link className="button quiet" to={`/jobs?job=${card.job.id}`}>
          Open the job
        </Link>
        <button className="quiet" onClick={() => hide.mutate()} disabled={hide.isPending} title="Remove it from this list">
          <EyeOff size={14} /> Hide
        </button>
      </div>
      {(retry.error ?? hide.error) && <p className="error small">{(retry.error ?? hide.error)?.message}</p>}
    </div>
  );
}
