import { useMutation, useQueryClient } from '@tanstack/react-query';
import { CirclePause, RotateCcw } from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { Activity } from '../api/generated/Activity';

export function UsageLimitBanner({ activity }: { activity?: Activity }) {
  const client = useQueryClient();
  const retry = useMutation({
    mutationFn: api.retryLimited,
    onSuccess: async () => {
      await Promise.all(['activity', 'run', 'jobs', 'job', 'sources', 'status', 'setup'].map((key) =>
        client.invalidateQueries({ queryKey: [key] }),
      ));
    },
  });
  const count = activity?.limitRunIds.length ?? 0;
  const message = activity?.usageLimit;
  if (!activity || (!message && !count)) return null;

  const manual = activity.paused && !message;
  const queued = activity.queued.length + activity.tasks.filter(({ task }) => task.status === 'queued').length;
  return (
    <div className="paused-banner usage-limit" role="status">
      <CirclePause size={19} />
      <div>
        <strong>{message ? 'Questr paused at the Codex usage limit' : 'Earlier jobs hit the Codex usage limit'}</strong>
        <p>
          {message && 'Check Usage for the current limits and local reset times.'}
          {message && queued > 0 && ` ${queued} ${queued === 1 ? 'task is' : 'tasks are'} waiting in the queue.`}
          {count > 0 && ` You can retry ${count} earlier ${count === 1 ? 'job' : 'jobs'} together. This excludes failed applications.`}
          {manual && <> You can <Link to="/activity">resume on Activity</Link> when ready.</>}
        </p>
        {message && (
          <details className="small muted">
            <summary>Codex message</summary>
            {message}
          </details>
        )}
        {retry.error && <p className="error">{retry.error.message}</p>}
      </div>
      <button className="primary" onClick={() => retry.mutate()} disabled={retry.isPending}>
        <RotateCcw size={14} /> {manual ? 'Queue all' : count + queued > 0 ? 'Retry all' : 'Resume'}
      </button>
    </div>
  );
}
