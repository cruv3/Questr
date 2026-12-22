import { useQuery } from '@tanstack/react-query';
import { Gauge } from 'lucide-react';
import { useEffect, useId, useRef, useState } from 'react';
import { api } from '../api/client';
import type { UsageWindow } from '../api/generated/UsageWindow';

function Limit({ label, data }: { label: string; data: UsageWindow | null }) {
  const left = data ? 100 - data.usedPercent : undefined;
  const reset = data?.resetsAt ? new Date(data.resetsAt * 1000) : null;
  const tone = left === 0 ? 'full' : left !== undefined && left <= 20 ? 'near' : '';
  return (
    <div className={`quota-window ${tone}`}>
      <div className="status-row">
        <strong>{label}</strong>
        <span>{left === undefined ? 'Unavailable' : `${left}% left`}</span>
      </div>
      {left !== undefined && (
        <div className="meter" role="meter" aria-label={`${label} quota remaining`} aria-valuenow={left}
          aria-valuemin={0} aria-valuemax={100}>
          <div style={{ width: `${left}%` }} />
        </div>
      )}
      {reset && (
        <time dateTime={reset.toISOString()} className="muted small">
          Resets {reset.toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short',
            hour: '2-digit', minute: '2-digit', timeZoneName: 'short' })}
        </time>
      )}
    </div>
  );
}

export function CodexUsage({ mobile = false }: { mobile?: boolean }) {
  const id = useId();
  const root = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<'hover' | 'focus' | 'pinned' | null>(null);
  const open = mode !== null;
  const usage = useQuery({
    queryKey: ['codex-usage'],
    queryFn: api.codexUsage,
    enabled: open,
    staleTime: 15_000,
    refetchInterval: open ? 30_000 : false,
    retry: false,
  });

  useEffect(() => {
    if (!open) return;
    const dismiss = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as Node)) setMode(null);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setMode(null);
    };
    document.addEventListener('pointerdown', dismiss);
    document.addEventListener('keydown', escape);
    return () => {
      document.removeEventListener('pointerdown', dismiss);
      document.removeEventListener('keydown', escape);
    };
  }, [open]);

  return (
    <div ref={root} className={mobile ? 'quota mobile-quota' : 'quota'}
      onPointerEnter={(e) => { if (e.pointerType === 'mouse') setMode((current) => current ?? 'hover'); }}
      onPointerLeave={() => setMode((current) => current === 'hover' ? null : current)}
      onBlur={(e) => { if (!e.currentTarget.contains(e.relatedTarget)) setMode(null); }}>
      <button className="quota-trigger quiet" aria-label="Codex usage limits" aria-expanded={open}
        aria-controls={open ? id : undefined} aria-describedby={open ? id : undefined}
        onFocus={(e) => { if (e.target.matches(':focus-visible')) setMode('focus'); }}
        onClick={() => setMode((current) => current === 'pinned' ? null : 'pinned')}>
        {!mobile && <span><span className="dot ok" /> AI (Codex)</span>}
        <span className="quota-label"><Gauge size={15} /> Usage</span>
      </button>
      {open && (
        <div className="quota-anchor">
          <div id={id} role="status" className="quota-panel">
            <h2>Codex usage</h2>
            {usage.isPending ? <p className="muted">Checking limits…</p>
              : usage.isError ? <p className="muted">Unable to check limits right now.</p>
              : !usage.data.fiveHour && !usage.data.weekly ? <p className="muted">No limits reported for this account.</p>
              : <>
                <Limit label="5 hours" data={usage.data.fiveHour} />
                <Limit label="Weekly" data={usage.data.weekly} />
              </>}
          </div>
        </div>
      )}
    </div>
  );
}
