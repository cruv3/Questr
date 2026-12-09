import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Activity, CirclePause, LoaderCircle, Play, Square } from 'lucide-react';
import { Link, useNavigate } from 'react-router';
import { api } from '../api/client';
import type { RunCard } from '../api/generated/RunCard';
import type { TaskCard } from '../api/generated/TaskCard';
import { JobMarks } from '../components/JobMarks';
import { EmptyState, PageHeader } from '../components/Page';
import { RunStatusPill, StepChips } from '../components/Pipeline';
import { TASK_LABEL, TaskLog } from '../components/TaskLog';
import { formatDuration, timeAgo } from '../lib/format';
import { STEP_LABEL, jobTitle } from '../lib/labels';
import { useNow } from '../lib/useNow';

export function ActivityPage() {
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const a = activity.data;
  const tasksActive = a?.tasks.some((t) => t.task.status === 'running' || t.task.status === 'queued') ?? false;
  const idle = a && a.running.length === 0 && a.queued.length === 0 && !tasksActive;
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
      {a && a.tasks.length > 0 && <SearchTasks tasks={a.tasks} />}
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

const TASK_STATUS: Record<string, string> = {
  queued: 'Queued',
  running: 'Running',
  done: 'Done',
  failed: 'Failed',
  cancelled: 'Stopped',
};

/** The job search's agent tasks: learning sites, searching, sorting, reviews. */
function SearchTasks({ tasks }: { tasks: TaskCard[] }) {
  const [open, setOpen] = useState<number | null>(null);
  const active = tasks.filter((t) => t.task.status === 'running' || t.task.status === 'queued').length;
  return (
    <section className="section">
      <h2>
        Job search <span className="muted">{active > 0 ? `${active} active` : tasks.length}</span>
      </h2>
      <p className="muted small">Agents that learn job sites, search, sort new listings and review your profile.</p>
      <div className="list scroll">
        {tasks.map(({ task, source }) => {
          const running = task.status === 'running';
          const line = running
            ? (task.activity ?? 'Starting')
            : task.status === 'queued'
              ? 'Waiting for a free agent'
              : task.result && task.result !== 'verified' && !task.result.startsWith('blocked')
                ? task.result
                : task.result === 'verified'
                  ? 'Recipe checked and saved'
                  : null;
          return (
            <div key={task.id}>
              <button
                className={`list-row task-row ${open === task.id ? 'selected' : ''}`}
                onClick={() => setOpen(open === task.id ? null : task.id)}
                aria-expanded={open === task.id}
              >
                <div className="list-main">
                  <span>
                    {running && <LoaderCircle size={13} className="spin" />} {TASK_LABEL[task.kind]}
                    {source && <span className="muted"> · {source}</span>}
                  </span>
                  {line && <span className="muted small">{line}</span>}
                  {task.error && <span className="error small">{task.error}</span>}
                </div>
                <span className={`pill run-${task.status}`}>{TASK_STATUS[task.status] ?? task.status}</span>
                <span className="muted small nowrap">
                  {timeAgo(task.finishedAt ?? task.startedAt ?? task.createdAt)}
                </span>
              </button>
              {open === task.id && <TaskLog task={task} />}
            </div>
          );
        })}
      </div>
    </section>
  );
}
