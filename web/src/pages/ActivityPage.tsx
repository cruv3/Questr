import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Activity, CirclePause, LoaderCircle, Play, Square } from 'lucide-react';
import { Link, useNavigate } from 'react-router';
import { api } from '../api/client';
import type { RunCard } from '../api/generated/RunCard';
import type { TaskCard } from '../api/generated/TaskCard';
import { UsageLimitBanner } from '../components/UsageLimitBanner';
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
  const runningTasks = a?.tasks.filter(({ task }) => task.status === 'running') ?? [];
  const queuedTasks = a?.tasks.filter(({ task }) => task.status === 'queued') ?? [];
  const waiting = (a?.queued.length ?? 0) + queuedTasks.length;
  const running = (a?.running.length ?? 0) + runningTasks.length;
  const queryClient = useQueryClient();
  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['activity'] });
    queryClient.invalidateQueries({ queryKey: ['sources'] });
  };
  const stopAll = useMutation({ mutationFn: api.stopAll, onSuccess: refresh });
  const resume = useMutation({ mutationFn: api.resume, onSuccess: refresh });

  const [filter, setFilter] = useState<HistoryFilter>('main');
  const doneTasks = a?.tasks.filter((t) => t.task.status !== 'running' && t.task.status !== 'queued') ?? [];
  const history = historyItems(a?.recent ?? [], doneTasks);
  const counts = new Map(HISTORY_FILTERS.map((f) => [f.key, history.filter((h) => f.match(h.status)).length]));
  const shown = history.filter((h) => HISTORY_FILTERS.find((f) => f.key === filter)!.match(h.status));

  return (
    <>
      <PageHeader
        title="Activity"
        description="What the agents are doing right now, and what they did today."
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
      <UsageLimitBanner activity={a} />
      {a?.paused && !a.usageLimit && (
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

      {a && (running > 0 || (!a.paused && !waiting)) && (
        <section className="section">
          <h2>Now</h2>
          {a.running.map((card) => <WorkerCard key={card.run.id} card={card} />)}
          {runningTasks.length > 0 && <TaskList tasks={runningTasks} />}
          {!running && (
            <EmptyState icon={Activity} title="Nothing is running">
              Questr searches on its schedule and starts work on its own. To try it now, paste a job link on the{' '}
              <Link to="/jobs">Jobs</Link> page.
            </EmptyState>
          )}
        </section>
      )}

      {a && waiting > 0 && (
        <section className="section">
          <h2>
            Waiting <span className="muted">{waiting}</span>
          </h2>
          <div className="list scroll">
            {queuedTasks.length > 0 && <TaskList tasks={queuedTasks} bare paused={a.paused} />}
            {a.queued.map((card) => (
              <RunRow key={card.run.id} card={card} queued />
            ))}
          </div>
        </section>
      )}

      {history.length > 0 && (
        <section className="section">
          <div className="card-head">
            <h2>Last 24 hours</h2>
            <div className="job-tabs">
              {HISTORY_FILTERS.map((f) => (
                <button key={f.key} className={f.key === filter ? 'selected' : ''} onClick={() => setFilter(f.key)}>
                  {f.label} <span className="count">{counts.get(f.key) ?? 0}</span>
                </button>
              ))}
            </div>
          </div>
          {shown.length === 0 ? (
            <p className="muted">Nothing here.</p>
          ) : (
            <div className="list scroll">
              {shown.map((h) =>
                h.kind === 'run' ? <RunRow key={h.key} card={h.run} /> : <TaskList key={h.key} tasks={[h.task]} bare />,
              )}
            </div>
          )}
        </section>
      )}
    </>
  );
}

type HistoryFilter = 'main' | 'failed' | 'stopped';

/** Stopped work is hidden by default: it is what the user cancelled. */
const HISTORY_FILTERS: {
  key: HistoryFilter;
  label: string;
  match: (status: string) => boolean;
}[] = [
  { key: 'main', label: 'Done and failed', match: (s) => s !== 'cancelled' },
  { key: 'failed', label: 'Failed', match: (s) => s === 'failed' },
  { key: 'stopped', label: 'Stopped', match: (s) => s === 'cancelled' },
];

type HistoryItem =
  | { kind: 'run'; key: string; at: number; status: string; run: RunCard }
  | { kind: 'task'; key: string; at: number; status: string; task: TaskCard };

/** Finished runs and search tasks in one list, newest first. */
function historyItems(runs: RunCard[], tasks: TaskCard[]): HistoryItem[] {
  const items: HistoryItem[] = [
    ...runs.map((run) => ({
      kind: 'run' as const,
      key: `run-${run.run.id}`,
      at: run.run.finishedAt ?? run.run.createdAt,
      status: run.run.status,
      run,
    })),
    ...tasks.map((task) => ({
      kind: 'task' as const,
      key: `task-${task.task.id}`,
      at: task.task.finishedAt ?? task.task.startedAt ?? task.task.createdAt,
      status: task.task.status,
      task,
    })),
  ];
  return items.sort((x, y) => y.at - x.at);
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
    <Link className="list-row run-row" to={`/activity/${run.id}`}>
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
function TaskList({ tasks, bare = false, paused = false }: { tasks: TaskCard[]; bare?: boolean; paused?: boolean }) {
  const [open, setOpen] = useState<number | null>(null);
  const rows = (
    <>
      {tasks.map(({ task, source }) => {
        const running = task.status === 'running';
        const line = running
          ? (task.activity ?? 'Starting')
          : task.status === 'queued'
            ? paused ? 'Waiting for you to resume' : 'Waiting for a free agent'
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
              <span className="muted small nowrap">{timeAgo(task.finishedAt ?? task.startedAt ?? task.createdAt)}</span>
            </button>
            {open === task.id && <TaskLog task={task} />}
          </div>
        );
      })}
    </>
  );
  return bare ? rows : <div className="list">{rows}</div>;
}
