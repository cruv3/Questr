import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { BellOff, CircleX, EyeOff, RotateCcw } from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { RunCard } from '../api/generated/RunCard';
import { EmailCard } from '../components/EmailCard';
import { EmptyState, PageHeader } from '../components/Page';
import { RequestCard } from '../components/RequestCard';
import { timeAgo } from '../lib/format';
import { STEP_LABEL, jobTitle } from '../lib/labels';

export function NeedsYouPage() {
  const requests = useQuery({ queryKey: ['requests'], queryFn: api.requests });
  const failed = useQuery({ queryKey: ['run', 'failed'], queryFn: api.failedRuns });
  const mail = useQuery({ queryKey: ['mail', 'open'], queryFn: api.openEmails });
  const open = requests.data ?? [];
  const runs = failed.data ?? [];
  const emails = mail.data ?? [];

  return (
    <>
      <PageHeader
        title="Needs you"
        description="What waits for you: logins, captchas, questions and forms to check while Questr applies, mail from employers, and work that failed."
      />
      {(requests.error ?? failed.error ?? mail.error) && (
        <p className="error">{(requests.error ?? failed.error ?? mail.error)?.message}</p>
      )}
      {open.length === 0 && runs.length === 0 && emails.length === 0 ? (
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

function FailedRun({ card }: { card: RunCard }) {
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
    <div className="request-card failed">
      <div className="request-head">
        <CircleX size={16} className="error" />
        <strong>{step ? `${STEP_LABEL[step.kind]} failed` : 'Failed'}</strong>
        <span className="muted small">· {jobTitle(card.job)}</span>
        <span className="muted small request-until">{timeAgo(card.run.finishedAt ?? card.run.createdAt)}</span>
      </div>
      {step?.error && <p className="failed-error">{step.error}</p>}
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
