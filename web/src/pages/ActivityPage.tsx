import { useMutation, useQuery } from '@tanstack/react-query';
import { Activity, Square } from 'lucide-react';
import { Link, useNavigate } from 'react-router';
import { api } from '../api/client';
import type { RunCard } from '../api/generated/RunCard';
import { EmptyState, PageHeader } from '../components/Page';
import { RunStatusPill, StepChips } from '../components/Pipeline';
import { formatDuration, timeAgo } from '../lib/format';
import { STEP_LABEL, jobTitle } from '../lib/labels';
import { useNow } from '../lib/useNow';

export function ActivityPage() {
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const a = activity.data;
  const idle = a && a.running.length === 0 && a.queued.length === 0;

  return (
    <>
      <PageHeader title="Activity" description="What the agents are doing right now, live." />
      {activity.isError && <p className="error">{activity.error.message}</p>}
      {a && a.running.map((card) => <WorkerCard key={card.run.id} card={card} />)}
      {idle && (
        <EmptyState icon={Activity} title="No agent is running">
          Add a job link on the <Link to="/jobs">Jobs</Link> page. Its pipeline shows up here, with a live log and a
          box to steer the agent.
        </EmptyState>
      )}
      {a && a.queued.length > 0 && (
        <section className="section">
          <h2>Queue</h2>
          <div className="list">
            {a.queued.map((card) => (
              <RunRow key={card.run.id} card={card} />
            ))}
          </div>
        </section>
      )}
      {a && a.recent.length > 0 && (
        <section className="section">
          <h2>Recent</h2>
          <div className="list">
            {a.recent.map((card) => (
              <RunRow key={card.run.id} card={card} />
            ))}
          </div>
        </section>
      )}
    </>
  );
}

function WorkerCard({ card }: { card: RunCard }) {
  const navigate = useNavigate();
  const now = useNow();
  const { run, job } = card;
  const running = run.steps.filter((s) => s.status === 'running');
  const stop = useMutation({ mutationFn: () => api.stopRun(run.id) });

  return (
    <article className="card worker-card clickable" onClick={() => navigate(`/activity/${run.id}`)}>
      <div className="card-head">
        <h2>{jobTitle(job)}</h2>
        <span className="muted">{run.startedAt ? formatDuration(now - run.startedAt) : ''}</span>
      </div>
      <StepChips steps={run.steps} score={job.score} />
      <div className="now-lines">
        {running.map((step) => (
          <p key={step.id} className="now">
            <span className="muted">{running.length > 1 ? `${STEP_LABEL[step.kind]}:` : 'Now:'}</span>{' '}
            {step.activity ?? 'Starting'}
          </p>
        ))}
      </div>
      <div className="card-actions" onClick={(e) => e.stopPropagation()}>
        <Link className="button" to={`/activity/${run.id}`}>
          Watch
        </Link>
        <Link className="button quiet" to={`/jobs?job=${job.id}`}>
          Open job
        </Link>
        <button className="quiet danger" onClick={() => stop.mutate()} disabled={stop.isPending}>
          <Square size={13} /> Stop
        </button>
      </div>
    </article>
  );
}

function RunRow({ card }: { card: RunCard }) {
  const { run, job } = card;
  const failed = run.steps.find((s) => s.status === 'failed');
  return (
    <Link className="list-row" to={`/activity/${run.id}`}>
      <div className="list-main">
        <span>{jobTitle(job)}</span>
        {failed?.error && <span className="error small">{failed.error}</span>}
      </div>
      <StepChips steps={run.steps} score={job.score} />
      <RunStatusPill status={run.status} />
      <span className="muted small nowrap">{timeAgo(run.finishedAt ?? run.createdAt)}</span>
    </Link>
  );
}
