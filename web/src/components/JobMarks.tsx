import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent as ReactMouseEvent } from 'react';
import { createPortal } from 'react-dom';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Check, RotateCcw, ThumbsDown, X } from 'lucide-react';
import { api } from '../api/client';
import type { JobMark } from '../api/generated/JobMark';
import type { JobSummary } from '../api/generated/JobSummary';
import { DISLIKE_REASONS } from '../lib/labels';

/** "Applied" and "Doesn't fit" for an open job, "Reopen" for a marked one. */
export function JobMarks({ job, compact = false }: { job: Pick<JobSummary, 'id' | 'status'>; compact?: boolean }) {
  const queryClient = useQueryClient();
  const refresh = () => {
    queryClient.invalidateQueries({ queryKey: ['jobs'] });
    queryClient.invalidateQueries({ queryKey: ['job', job.id] });
    queryClient.invalidateQueries({ queryKey: ['activity'] });
    queryClient.invalidateQueries({ queryKey: ['setup'] });
  };
  const mark = useMutation({ mutationFn: (m: JobMark) => api.markJob(job.id, m), onSuccess: refresh });
  // The "Doesn't fit" button while its reasons are open.
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const asking = anchor !== null;
  const marked = job.status === 'applied' || job.status === 'dismissed' || job.status === 'skipped';
  const cls = compact ? 'quiet small-button' : '';
  // Rows and cards that hold these buttons open something on click.
  const click = (action: (e: ReactMouseEvent<HTMLButtonElement>) => void) => (e: ReactMouseEvent<HTMLButtonElement>) => {
    e.preventDefault();
    e.stopPropagation();
    action(e);
  };

  return (
    <span className={`job-marks ${asking ? 'open' : ''}`}>
      {marked ? (
        <button className={cls} onClick={click(() => mark.mutate('open'))} disabled={mark.isPending} title="Back to the open jobs">
          <RotateCcw size={13} /> Reopen
        </button>
      ) : (
        <>
          <button
            className={cls}
            onClick={click(() => mark.mutate('applied'))}
            disabled={mark.isPending}
            title="You applied to this job (also by hand)"
          >
            <Check size={13} /> Applied
          </button>
          <button
            className={`${cls} ${asking ? 'active' : ''}`}
            onClick={click((e) => setAnchor(asking ? null : e.currentTarget))}
            disabled={mark.isPending}
            title="Not for you: say why, hide it and stop its work. Questr learns from the reasons."
            aria-expanded={asking}
          >
            <ThumbsDown size={13} /> Doesn't fit
          </button>
        </>
      )}
      {anchor && <NoFit jobId={job.id} anchor={anchor} onDone={refresh} onClose={() => setAnchor(null)} />}
      {mark.error && <span className="error small">{mark.error.message}</span>}
    </span>
  );
}

/** Reasons to pick, under the "Doesn't fit" button. */
function NoFit({
  jobId,
  anchor,
  onDone,
  onClose,
}: {
  jobId: number;
  anchor: HTMLElement;
  onDone: () => void;
  onClose: () => void;
}) {
  const [reasons, setReasons] = useState<string[]>([]);
  const [other, setOther] = useState('');
  const box = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  useLayoutEffect(() => {
    const place = () => {
      const r = anchor.getBoundingClientRect();
      const width = box.current?.offsetWidth ?? 300;
      const height = box.current?.offsetHeight ?? 200;
      const below = r.bottom + 6 + height < window.innerHeight;
      setPos({
        top: below ? r.bottom + 6 : Math.max(8, r.top - 6 - height),
        left: Math.min(Math.max(8, r.right - width), window.innerWidth - width - 8),
      });
    };
    place();
    window.addEventListener('resize', place);
    window.addEventListener('scroll', place, true);
    return () => {
      window.removeEventListener('resize', place);
      window.removeEventListener('scroll', place, true);
    };
  }, [anchor]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (!box.current?.contains(target) && !anchor.contains(target)) onClose();
    };
    document.addEventListener('keydown', onKey);
    document.addEventListener('mousedown', onDown);
    return () => {
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('mousedown', onDown);
    };
  }, [anchor, onClose]);

  const all = [...reasons, ...(other.trim() ? [other.trim()] : [])];
  const send = useMutation({
    mutationFn: async () => {
      if (all.length > 0) await api.rateJob({ jobId, rating: 'dislike', reasons: all });
      else await api.markJob(jobId, 'dismissed');
    },
    onSuccess: () => {
      onDone();
      onClose();
    },
  });
  const toggle = (r: string) => setReasons(reasons.includes(r) ? reasons.filter((x) => x !== r) : [...reasons, r]);

  return createPortal(
    <div
      ref={box}
      className="no-fit"
      style={pos ? { top: pos.top, left: pos.left } : { visibility: 'hidden' }}
      onClick={(e) => e.stopPropagation()}
      role="dialog"
      aria-label="Why does this job not fit?"
    >
      <div className="no-fit-head">
        <strong>Why doesn't it fit?</strong>
        <button className="quiet icon" onClick={onClose} title="Close">
          <X size={13} />
        </button>
      </div>
      <div className="no-fit-reasons">
        {DISLIKE_REASONS.map((r) => (
          <button
            key={r}
            type="button"
            className={`chip-button ${reasons.includes(r) ? 'selected' : ''}`}
            onClick={() => toggle(r)}
          >
            {r}
          </button>
        ))}
      </div>
      <input
        value={other}
        onChange={(e) => setOther(e.target.value)}
        onKeyDown={(e) => e.key === 'Enter' && !send.isPending && send.mutate()}
        placeholder="Another reason (optional)"
        maxLength={120}
      />
      <p className="muted small">
        The job is hidden and its work stops. Questr learns from your reasons and suggests rules on the Ideas page.
      </p>
      {send.error && <p className="error small">{send.error.message}</p>}
      <div className="no-fit-actions">
        <button className="primary" onClick={() => send.mutate()} disabled={send.isPending}>
          <ThumbsDown size={13} /> {all.length > 0 ? "Doesn't fit" : 'Hide without a reason'}
        </button>
      </div>
    </div>,
    document.body,
  );
}
