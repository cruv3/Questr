import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Activity, CirclePause, Play, Square } from 'lucide-react';
import { Link, useNavigate } from 'react-router';
import { api } from '../api/client';
import type { RunCard } from '../api/generated/RunCard';
import { JobMarks } from '../components/JobMarks';
import { EmptyState, PageHeader } from '../components/Page';
import { RunStatusPill, StepChips } from '../components/Pipeline';
import { formatDuration, timeAgo } from '../lib/format';
import { STEP_LABEL, jobTitle } from '../lib/labels';
import { useNow } from '../lib/useNow';

export function ActivityPage() {
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const a = activity.data;
  const idle = a && a.running.length === 0 && a.queued.length === 0;
  const queryClient = useQueryClient();
  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['activity'] });
    queryClient.invalidateQueries({ queryKey: ['sources'] });
  };
  const stopAll = useMutation({ mutationFn: api.stopAll, onSuccess: refresh });
  const resume = useMutation({ mutationFn: api.resume, onSuccess: refresh });

  return (
    <>
      <PageHeader
        title="Activity"
        description="What the agents are doing right now, live."
        actions={
          a &&
          !a.paused && (
            <button
              className="danger"
              disabled={stopAll.isPending}
              onClick={() =>
                window.confirm(
                  'Stop every agent and pause Questr? Running and queued jobs are stopped, and no search or scoring starts until you resume.',
                ) && stopAll.mutate()
              }
            >
              <Square size={13} /> Stop everything
            </button>
          )
        }
      />
      {activity.isError && <p className="error">{activity.error.message}</p>}
      {(stopAll.error || resume.error) && <p className="error">{(stopAll.error ?? resume.error)?.message}</p>}
      {a?.paused && (
        <div className="paused-banner">
          <CirclePause size={18} />
          <span>
            <strong>Questr is paused.</strong> No search, sorting or scoring starts until you resume. Stopped jobs can
            be retried from their run.
          </span>
          <button className="primary" onClick={() => resume.mutate()} disabled={resume.isPending}>
            <Play size={13} /> Resume
          </button>
        </div>
      )}
      {a && a.running.map((card) => <WorkerCard key={card.run.id} card={card} />)}
      {idle && (
        <EmptyState icon={Activity} title="No agent is running">
          Add a job link on the <Link to="/jobs">Jobs</Link> page. Its pipeline shows up here, with a live log and a box
          to steer the agent.
        </EmptyState>
      )}
      {a && a.queued.length > 0 && (
        <section className="section">
          <h2>
            Queue <span className="muted">{a.queued.length}</span>
          </h2>
          <div className="list scroll">
            {a.queued.map((card) => (
              <RunRow key={card.run.id} card={card} queued />
            ))}
          </div>
        </section>
      )}
      {a && a.recent.length > 0 && (
        <section className="section">
          <h2>
            Recent <span className="muted">{a.recent.length}</span>
          </h2>
          <div className="list scroll">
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

function RunRow({ card, queued = false }: { card: RunCard; queued?: boolean }) {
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
      {queued && <JobMarks job={job} compact />}
    </Link>
  );
}
