import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Check, RotateCcw, X } from 'lucide-react';
import { api } from '../api/client';
import type { JobMark } from '../api/generated/JobMark';
import type { JobSummary } from '../api/generated/JobSummary';

/** "Applied" and "Dismiss" for an open job, "Reopen" for a marked one. */
export function JobMarks({ job, compact = false }: { job: Pick<JobSummary, 'id' | 'status'>; compact?: boolean }) {
  const queryClient = useQueryClient();
  const mark = useMutation({
    mutationFn: (m: JobMark) => api.markJob(job.id, m),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['jobs'] });
      queryClient.invalidateQueries({ queryKey: ['job', job.id] });
      queryClient.invalidateQueries({ queryKey: ['activity'] });
    },
  });
  const marked = job.status === 'applied' || job.status === 'dismissed' || job.status === 'skipped';
  const cls = compact ? 'quiet small-button' : '';
  // Rows and cards that hold these buttons open something on click.
  const click = (m: JobMark) => (e: React.MouseEvent) => {
    e.preventDefault();
    e.stopPropagation();
    mark.mutate(m);
  };

  return (
    <span className="job-marks">
      {marked ? (
        <button className={cls} onClick={click('open')} disabled={mark.isPending} title="Back to the open jobs">
          <RotateCcw size={13} /> Reopen
        </button>
      ) : (
        <>
          <button
            className={cls}
            onClick={click('applied')}
            disabled={mark.isPending}
            title="You applied to this job (also by hand)"
          >
            <Check size={13} /> Applied
          </button>
          <button
            className={cls}
            onClick={click('dismissed')}
            disabled={mark.isPending}
            title="Not interesting: hide it and stop its work"
          >
            <X size={13} /> Dismiss
          </button>
        </>
      )}
      {mark.error && <span className="error small">{mark.error.message}</span>}
    </span>
  );
}
