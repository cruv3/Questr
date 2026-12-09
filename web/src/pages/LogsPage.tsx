import { useEffect, useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Check, CircleCheck, Copy, Download, ScrollText, Search, Trash2 } from 'lucide-react';
import { api } from '../api/client';
import type { LogLevel } from '../api/generated/LogLevel';
import type { LogLine } from '../api/generated/LogLine';
import { EmptyState, PageHeader } from '../components/Page';
import { markLogsSeen } from '../lib/logsSeen';
import { useNow } from '../lib/useNow';

type Filter = 'problems' | 'all';

/** Backend modules in words a user knows. */
const AREAS: [prefix: string, label: string][] = [
  ['web', 'Web page'],
  ['questr::panic', 'Crash'],
  ['questr::mail', 'Email'],
  ['questr::sources', 'Job search'],
  ['questr::pipeline', 'Jobs'],
  ['questr::jobs', 'Jobs'],
  ['questr::apply', 'Applying'],
  ['questr::assistant', 'Assistant'],
  ['questr::setup', 'Setup'],
  ['questr::ideas', 'Ideas'],
  ['questr::browser', 'Browser'],
  ['questr::codex', 'AI agent'],
  ['questr::agent', 'AI agent'],
  ['questr::mcp', 'Agent tools'],
  ['questr::documents', 'Documents'],
  ['questr::profile', 'Profile'],
  ['questr::settings', 'Settings'],
  ['questr::error', 'Server'],
  ['questr', 'Server'],
];

function area(target: string): string {
  return AREAS.find(([prefix]) => target === prefix || target.startsWith(`${prefix}::`))?.[1] ?? target.split('::')[0];
}

function when(ms: number): string {
  const date = new Date(ms);
  const time = date.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
  const today = new Date();
  if (date.toDateString() === today.toDateString()) return time;
  const yesterday = new Date(today.getTime() - 86_400_000);
  if (date.toDateString() === yesterday.toDateString()) return `Yesterday ${time}`;
  return `${date.toLocaleDateString()} ${time}`;
}

function asText(line: LogLine): string {
  const iso = new Date(line.time).toISOString().replace('T', ' ').slice(0, 19);
  const fields = line.fields ? `  ${line.fields}` : '';
  return `${iso} UTC ${line.level.toUpperCase().padEnd(5)} ${line.target}: ${line.message}${fields}`;
}

export function LogsPage() {
  const [filter, setFilter] = useState<Filter>('problems');
  const [search, setSearch] = useState('');
  const [open, setOpen] = useState<number | null>(null);
  const level: LogLevel = filter === 'problems' ? 'warn' : 'info';
  const logs = useQuery({ queryKey: ['logs', level], queryFn: () => api.logs(level), refetchInterval: 5000 });
  const queryClient = useQueryClient();
  const clear = useMutation({
    mutationFn: api.clearLogs,
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['logs'] }),
  });

  // Looking at the log clears the "new" mark in the sidebar.
  const newest = logs.data?.lines[0]?.time;
  useEffect(() => markLogsSeen(), [newest]);

  const lines = useMemo(() => {
    const all = logs.data?.lines ?? [];
    const q = search.trim().toLowerCase();
    if (!q) return all;
    return all.filter((l) => `${l.message} ${l.fields} ${l.target} ${area(l.target)}`.toLowerCase().includes(q));
  }, [logs.data, search]);

  const now = useNow(60_000);
  const dayAgo = (now - 86_400) * 1000;
  const lastDay = (logs.data?.lines ?? []).filter((l) => l.time > dayAgo);
  const errors = lastDay.filter((l) => l.level === 'error').length;
  const warnings = lastDay.filter((l) => l.level === 'warn').length;

  return (
    <>
      <PageHeader
        title="Logs"
        description="Warnings and errors from Questr, its agents and this web page, newest first. When something goes wrong, copy the lines into a bug report."
        actions={
          <>
            <CopyButton text={() => lines.map(asText).join('\n')} label="Copy shown" disabled={lines.length === 0} />
            <a className="button" href="/api/logs/download" download>
              <Download size={14} /> Download
            </a>
            <button
              className="quiet danger icon"
              title="Clear the log"
              disabled={clear.isPending}
              onClick={() => window.confirm('Delete the whole log? This cannot be undone.') && clear.mutate()}
            >
              <Trash2 size={15} />
            </button>
          </>
        }
      />

      <div className={`log-summary ${errors ? 'bad' : warnings ? 'meh' : 'good'}`}>
        {errors || warnings ? (
          <span>
            Last 24 hours: <strong>{errors}</strong> error{errors === 1 ? '' : 's'}, <strong>{warnings}</strong> warning
            {warnings === 1 ? '' : 's'}
          </span>
        ) : (
          <span>
            <CircleCheck size={15} /> No problems in the last 24 hours.
          </span>
        )}
        {logs.data?.path && <span className="muted small">File: {logs.data.path}</span>}
      </div>

      <div className="log-toolbar">
        <div className="segmented">
          <button className={filter === 'problems' ? 'selected' : ''} onClick={() => setFilter('problems')}>
            Problems
          </button>
          <button className={filter === 'all' ? 'selected' : ''} onClick={() => setFilter('all')}>
            Everything
          </button>
        </div>
        <label className="search-input">
          <Search size={15} />
          <input value={search} onChange={(e) => setSearch(e.target.value)} placeholder="Filter by text or area…" />
        </label>
      </div>

      {logs.isError && <p className="error">{logs.error.message}</p>}
      {logs.data && lines.length === 0 ? (
        <EmptyState icon={ScrollText} title={search ? 'Nothing matches' : 'Nothing logged'}>
          {search
            ? 'No line contains this text.'
            : filter === 'problems'
              ? 'No warnings or errors. When something fails, it shows up here with the details.'
              : 'The log is empty.'}
        </EmptyState>
      ) : (
        <div className="log-list">
          {lines.map((line) => (
            <LogRow key={line.id} line={line} open={open === line.id} onToggle={() => setOpen(open === line.id ? null : line.id)} />
          ))}
        </div>
      )}
    </>
  );
}

function LogRow({ line, open, onToggle }: { line: LogLine; open: boolean; onToggle: () => void }) {
  return (
    <div className={`log-row ${line.level} ${open ? 'open' : ''}`}>
      <button className="log-line" onClick={onToggle} aria-expanded={open}>
        <span className="log-time">{when(line.time)}</span>
        <span className={`log-level ${line.level}`}>{line.level === 'warn' ? 'warning' : line.level}</span>
        <span className="log-area">{area(line.target)}</span>
        <span className="log-message">{line.message}</span>
      </button>
      {open && (
        <div className="log-detail">
          <pre>{line.message}</pre>
          {line.fields && <pre className="log-fields">{line.fields.replaceAll(' detail=', '\ndetail=')}</pre>}
          <div className="log-detail-foot">
            <span className="muted small">
              {line.target} · {new Date(line.time).toLocaleString()}
            </span>
            <CopyButton text={() => asText(line)} label="Copy" small />
          </div>
        </div>
      )}
    </div>
  );
}

function CopyButton({ text, label, disabled, small }: { text: () => string; label: string; disabled?: boolean; small?: boolean }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      className={small ? 'small-button' : undefined}
      disabled={disabled}
      onClick={() => {
        navigator.clipboard?.writeText(text()).then(() => {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1500);
        });
      }}
    >
      {copied ? <Check size={14} /> : <Copy size={14} />} {copied ? 'Copied' : label}
    </button>
  );
}
