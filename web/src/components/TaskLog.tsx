import { useMutation } from '@tanstack/react-query';
import { Square } from 'lucide-react';
import { api } from '../api/client';
import type { TaskKind } from '../api/generated/TaskKind';
import type { TaskView } from '../api/generated/TaskView';
import { formatTokens, timeAgo } from '../lib/format';
import { SteerBox, Terminal } from './Terminal';

/** A job search task's live log, with Stop and a box to steer it.
 * `shownError`: an error the page shows already, not repeated here. */
export function TaskLog({ task, shownError }: { task: TaskView; shownError?: string | null }) {
  const stop = useMutation({ mutationFn: () => api.stopTask(task.id) });
  const running = task.status === 'running';
  const tokens = task.inputTokens + task.outputTokens;
  return (
    <div className="task-log">
      <div className="task-log-head muted small">
        <span>
          {TASK_LABEL[task.kind]} · {task.status}
          {task.startedAt && <> · started {timeAgo(task.startedAt)}</>}
          {tokens > 0 && <> · {formatTokens(tokens)} tokens</>}
          {task.result && task.result !== 'verified' && !task.result.startsWith('blocked') && <> · {task.result}</>}
        </span>
        {(running || task.status === 'queued') && (
          <button className="quiet danger" disabled={stop.isPending} onClick={() => stop.mutate()}>
            <Square size={12} /> Stop
          </button>
        )}
      </div>
      {task.error && task.error !== shownError && <p className="error small">{task.error}</p>}
      <Terminal key={task.id} taskId={task.id} />
      {running && <SteerBox taskId={task.id} disabled={false} />}
    </div>
  );
}

export const TASK_LABEL: Record<TaskKind, string> = {
  learn: 'Learning the site',
  search: 'Web search',
  browser_search: 'Searching in the browser',
  triage: 'Sorting',
  ideas: 'Reviewing the profile',
  mail: 'Checking email',
  discover: 'Looking for job sites',
  reply: 'Answering a mail',
};
