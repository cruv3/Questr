import { useState, type FormEvent, type KeyboardEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Cog,
  ExternalLink,
  Globe,
  LoaderCircle,
  Mail,
  MessageSquare,
  Plus,
  Radar,
  RefreshCw,
  Search,
  Square,
  Trash2,
  Wand2,
  X,
} from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { Place } from '../api/generated/Place';
import type { SearchPlan } from '../api/generated/SearchPlan';
import type { TaskKind } from '../api/generated/TaskKind';
import type { SourceView } from '../api/generated/SourceView';
import type { SourcesView } from '../api/generated/SourcesView';
import type { TaskView } from '../api/generated/TaskView';
import { PageHeader } from '../components/Page';
import { SteerBox, Terminal } from '../components/Terminal';
import { formatTokens, nowSeconds, timeAgo } from '../lib/format';
import { useNow } from '../lib/useNow';

export function SourcesPage() {
  const query = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const scan = useMutation({ mutationFn: () => api.scanNow() });
  const v = query.data;
  const canScan = v && v.plan.terms.length > 0 && v.sources.some((s) => s.enabled && s.status === 'active');

  return (
    <>
      <PageHeader
        title="Sources"
        description="What Questr searches for, and where. New jobs are sorted and scored automatically; matches are ready when you want to apply."
        actions={
          <button className="primary" disabled={!canScan || v?.scanning || scan.isPending} onClick={() => scan.mutate()}>
            {v?.scanning ? <LoaderCircle size={15} className="spin" /> : <Search size={15} />}
            {v?.scanning ? 'Searching…' : 'Search now'}
          </button>
        }
      />
      {query.isError && <p className="error">{query.error.message}</p>}
      {scan.isError && <p className="error">{scan.error.message}</p>}
      {v && (
        <>
          {/* A new key after saving starts the editor again from the saved plan. */}
          <PlanEditor key={JSON.stringify(v.plan)} view={v} />
          <SourceList view={v} />
          <Triage view={v} />
        </>
      )}
    </>
  );
}

// ---------------------------------------------------------------- plan

export function PlanEditor({ view, compact = false }: { view: SourcesView; compact?: boolean }) {
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState<SearchPlan>(view.plan);
  const save = useMutation({
    mutationFn: (plan: SearchPlan) => api.saveSearchPlan(plan),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['sources'] }),
  });
  const dirty = JSON.stringify(draft) !== JSON.stringify(view.plan);
  const searches = draft.terms.length * Math.max(1, draft.places.length);
  const setPlace = (i: number, patch: Partial<Place>) =>
    setDraft({ ...draft, places: draft.places.map((p, j) => (j === i ? { ...p, ...patch } : p)) });

  return (
    <section className="card">
      <div className="card-head">
        <div>
          <h2>What to search for</h2>
          <p className="muted">
            Every source runs each term in each place
            {searches > 0 && <>: {searches} searches</>}.{' '}
            {view.intervalHours > 0 ? <>Every {view.intervalHours} h</> : <>Only when you press “Search now”</>},
            matches from score {view.minScore} (<Link to="/settings">Settings</Link>).
          </p>
        </div>
        {!compact && (
          <Link className="button quiet" to="/setup" title="The Setup builds the search from your profile">
            <MessageSquare size={14} /> Set up step by step
          </Link>
        )}
      </div>

      <div className="plan-grid">
        <div className="field">
          <span className="field-label">Search terms</span>
          <ChipInput
            values={draft.terms}
            max={6}
            placeholder="A job title, then Enter: Rust Entwickler"
            onChange={(terms) => setDraft({ ...draft, terms })}
          />
          <small className="muted">Job titles as postings write them. Specific titles find better jobs than single words.</small>
        </div>

        <div className="field">
          <span className="field-label">Places</span>
          <div className="places">
            {draft.places.map((place, i) => (
              <div className="place-row" key={i}>
                {place.remote ? (
                  <span className="place-remote">Remote</span>
                ) : (
                  <>
                    <input
                      value={place.location}
                      placeholder="City"
                      onChange={(e) => setPlace(i, { location: e.target.value })}
                    />
                    <input
                      className="radius"
                      type="number"
                      min={0}
                      max={200}
                      value={place.radiusKm}
                      onChange={(e) => setPlace(i, { radiusKm: Number(e.target.value) })}
                      title="Radius in km"
                    />
                    <span className="muted small">km</span>
                  </>
                )}
                <button
                  className="quiet icon"
                  title="Remove"
                  onClick={() => setDraft({ ...draft, places: draft.places.filter((_, j) => j !== i) })}
                >
                  <X size={14} />
                </button>
              </div>
            ))}
            {draft.places.length < 3 && (
              <div className="place-add">
                <button
                  className="quiet"
                  onClick={() =>
                    setDraft({ ...draft, places: [...draft.places, { location: '', radiusKm: 30, remote: false }] })
                  }
                >
                  <Plus size={14} /> City
                </button>
                {!draft.places.some((p) => p.remote) && (
                  <button
                    className="quiet"
                    onClick={() =>
                      setDraft({ ...draft, places: [...draft.places, { location: '', radiusKm: 0, remote: true }] })
                    }
                  >
                    <Plus size={14} /> Remote
                  </button>
                )}
              </div>
            )}
          </div>
        </div>

        <div className="field">
          <span className="field-label">Leave out titles or companies with</span>
          <ChipInput
            values={draft.exclude}
            max={30}
            placeholder="A word, then Enter: Praktikum"
            onChange={(exclude) => setDraft({ ...draft, exclude })}
          />
        </div>
      </div>

      {save.isError && <p className="error">{save.error.message}</p>}
      {dirty && (
        <div className="save-bar">
          <button className="quiet" onClick={() => setDraft(view.plan)}>
            Discard
          </button>
          <button className="primary" disabled={save.isPending} onClick={() => save.mutate(draft)}>
            Save
          </button>
        </div>
      )}
    </section>
  );
}

function ChipInput({
  values,
  onChange,
  placeholder,
  max,
}: {
  values: string[];
  onChange: (values: string[]) => void;
  placeholder: string;
  max: number;
}) {
  const [text, setText] = useState('');
  const add = () => {
    const value = text.trim();
    if (value && !values.includes(value) && values.length < max) onChange([...values, value]);
    setText('');
  };
  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Enter' || e.key === ',') {
      e.preventDefault();
      add();
    } else if (e.key === 'Backspace' && !text && values.length) {
      onChange(values.slice(0, -1));
    }
  };
  return (
    <div className="chips">
      {values.map((v) => (
        <span className="chip" key={v}>
          {v}
          <button className="quiet icon" title="Remove" onClick={() => onChange(values.filter((x) => x !== v))}>
            <X size={12} />
          </button>
        </span>
      ))}
      {values.length < max && (
        <input
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={onKeyDown}
          onBlur={add}
          placeholder={values.length ? '' : placeholder}
        />
      )}
    </div>
  );
}

// ---------------------------------------------------------------- sources

function SourceList({ view }: { view: SourcesView }) {
  return (
    <section className="section">
      <h2>Sources</h2>
      {view.sources.length > 0 && (
        <div className="source-list">
          {view.sources.map((s) => (
            <SourceCard key={s.id} source={s} hasTerms={view.plan.terms.length > 0} />
          ))}
          <EmailSource />
        </div>
      )}
      {view.sources.length === 0 && <div className="source-list"><EmailSource /></div>}
      <AddSource view={view} />
    </section>
  );
}

const STATUS_LABEL = { learning: 'Learning', active: 'Active', failed: 'Failed' } as const;

function SourceCard({ source: s, hasTerms }: { source: SourceView; hasTerms: boolean }) {
  const now = useNow();
  const task = s.task;
  const taskActive = task && (task.status === 'running' || task.status === 'queued');
  const [open, setOpen] = useState(false);
  const showLog = open || (s.status === 'learning' && !!task);
  const toggle = useMutation({ mutationFn: () => api.updateSource(s.id, { enabled: !s.enabled }) });
  const learn = useMutation({ mutationFn: () => api.learnSource(s.id) });
  const useBrowser = useMutation({ mutationFn: () => api.updateSource(s.id, { useBrowser: true }) });
  const scan = useMutation({ mutationFn: () => api.scanNow(s.id) });
  const remove = useMutation({ mutationFn: () => api.deleteSource(s.id) });
  const error = toggle.error ?? learn.error ?? useBrowser.error ?? scan.error ?? remove.error;
  const scan_ = s.lastScan;
  const isWeb = s.kind === 'web_search';

  return (
    <article className={`card source-card${s.enabled ? '' : ' paused'}`}>
      <div className="source-head">
        <div className="list-main">
          <div className="source-title">
            <strong>{s.name}</strong>
            <span className={`pill source-${s.enabled ? s.status : 'paused'}`}>
              {s.status === 'learning' && <LoaderCircle size={11} className="spin" />}
              {s.enabled ? STATUS_LABEL[s.status] : 'Paused'}
            </span>
            <button
              className="source-toggle"
              type="button"
              role="switch"
              aria-checked={s.enabled}
              aria-label={`${s.name}: ${s.enabled ? 'active' : 'paused'}`}
              title={s.enabled ? 'Pause source' : 'Activate source'}
              disabled={toggle.isPending}
              onClick={() => toggle.mutate()}
            >
              <span />
            </button>
            {s.jobs > 0 && <span className="muted small">{s.jobs} jobs</span>}
          </div>
          <span className="muted small">
            {isWeb ? (
              'An agent searches the web for career pages'
            ) : (
              <a href={s.url} target="_blank" rel="noreferrer" className="muted">
                {s.url.replace(/^https?:\/\/(www\.)?/, '')} <ExternalLink size={10} />
              </a>
            )}
            {s.method && <> · {s.method}</>}
          </span>
        </div>
        <div className="source-actions">
          {s.status === 'active' && s.enabled && (
            <button className="quiet" disabled={!hasTerms || scan.isPending || !!taskActive} onClick={() => scan.mutate()}>
              <RefreshCw size={14} /> Search
            </button>
          )}
          {s.kind === 'recipe' && s.status !== 'learning' && (
            <button className="quiet" disabled={learn.isPending} onClick={() => learn.mutate()} title="Have an agent learn this site again">
              <Wand2 size={14} /> Learn again
            </button>
          )}
          {s.kind === 'recipe' && s.status === 'failed' && (
            <button
              className="quiet"
              disabled={useBrowser.isPending}
              onClick={() => useBrowser.mutate()}
              title="Have an agent search this site in Questr's browser, with your login if it needs one. Uses tokens, so once a day."
            >
              <Globe size={14} /> Search in the browser
            </button>
          )}
          {s.kind === 'browser' && s.statusDetail && (
            <Link className="button quiet" to="/browser">
              <Globe size={14} /> Log in
            </Link>
          )}
          <button
            className="quiet icon danger"
            title="Remove"
            onClick={() => window.confirm(`Remove ${s.name}? Its jobs stay.`) && remove.mutate()}
          >
            <Trash2 size={14} />
          </button>
        </div>
      </div>

      {s.statusDetail && <p className={s.status === 'failed' ? 'error small' : 'muted small'}>{s.statusDetail}</p>}
      {s.notes && <p className="muted small">{s.notes}</p>}

      <div className="source-meta muted small">
        {scan_ && (
          <span className={scan_.status === 'failed' ? 'error' : undefined}>
            {scan_.status === 'running' ? (
              <span className="source-search-progress" role="status" aria-label="Source search in progress">
                <Cog size={14} className="spin" aria-hidden="true" />
                Searching since {timeAgo(scan_.startedAt)}…
              </span>
            ) : (
              <>
                Last search {timeAgo(scan_.finishedAt ?? scan_.startedAt)}: {scan_.found} found, {scan_.new} new
                {scan_.status === 'failed' && ' · failed'}
              </>
            )}
          </span>
        )}
        {s.status === 'active' && s.enabled && s.nextScanAt !== null && s.nextScanAt > now && (
          <span>next in {untilText(s.nextScanAt - now)}</span>
        )}
        {task && (
          <button className="link" onClick={() => setOpen(!showLog)}>
            {showLog ? 'Hide' : 'Show'} agent log
          </button>
        )}
      </div>
      {scan_?.error && <ScanErrors text={scan_.error} />}
      {task && taskActive && task.activity && (
        <p className="now small">
          <span className="muted">Now:</span> {task.activity}
        </p>
      )}
      {error && <p className="error small">{error.message}</p>}
      {task && showLog && <TaskLog task={task} />}
    </article>
  );
}

/** Gmail stays a Codex CLI plugin; it is not connected to the Questr Assistant yet. */
function EmailSource() {
  return (
    <article className="card source-card email-source">
      <div className="source-head">
        <div className="list-main">
          <div className="source-title">
            <strong>Email</strong>
            <span className="pill">Not connected to Assistant</span>
          </div>
          <span className="muted small">
            <Mail size={12} /> Gmail is a Codex CLI plugin. Questr cannot create drafts, send mail or read replies yet.
          </span>
        </div>
        <div className="source-actions">
          <Link className="quiet button" to="/assistant">
            <Wand2 size={14} /> Ask the Assistant
          </Link>
        </div>
      </div>
    </article>
  );
}

function ScanErrors({ text }: { text: string }) {
  const lines = text.split('\n');
  return (
    <details className="scan-errors">
      <summary className="error small">
        {lines.length === 1 ? 'A search failed' : `${lines.length} searches failed`}
      </summary>
      <pre className="term-detail">{text}</pre>
    </details>
  );
}

function untilText(seconds: number): string {
  if (seconds < 3600) return `${Math.max(1, Math.round(seconds / 60))} min`;
  return `${Math.round(seconds / 3600)} h`;
}

function TaskLog({ task }: { task: TaskView }) {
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
      {task.error && <p className="error small">{task.error}</p>}
      <Terminal key={task.id} taskId={task.id} />
      {running && <SteerBox taskId={task.id} disabled={false} />}
    </div>
  );
}

const TASK_LABEL: Record<TaskKind, string> = {
  learn: 'Learning the site',
  search: 'Web search',
  browser_search: 'Searching in the browser',
  triage: 'Sorting',
  ideas: 'Reviewing the profile',
};

function AddSource({ view }: { view: SourcesView }) {
  const queryClient = useQueryClient();
  const [url, setUrl] = useState('');
  const [note, setNote] = useState<string | null>(null);
  const add = useMutation({
    mutationFn: (body: { url?: string; preset?: string }) => api.addSource(body),
    onSuccess: (res) => {
      setUrl('');
      setNote(res.duplicate ? 'This source is already there.' : null);
      queryClient.invalidateQueries({ queryKey: ['sources'] });
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setNote(null);
    if (url.trim()) add.mutate({ url: url.trim() });
  };

  return (
    <div className="add-source">
      <form className="add-job" onSubmit={submit}>
        <input
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="Add a job site or career page by its address…"
          type="url"
          required
        />
        <button className="primary" type="submit" disabled={add.isPending}>
          <Plus size={15} /> Add
        </button>
        <p className={add.error ? 'error' : 'muted small'}>
          {add.error?.message ??
            note ??
            'For a site Questr does not know, an agent finds out how to read it, and Questr checks the result before it searches there.'}
        </p>
      </form>
      {view.presets.length > 0 && (
        <div className="presets">
          {view.presets.map((p) => (
            <div className="preset" key={p.key}>
              <div className="list-main">
                <strong>{p.name}</strong>
                <span className="muted small">{p.description}</span>
              </div>
              <button disabled={add.isPending} onClick={() => add.mutate({ preset: p.key })}>
                <Plus size={14} /> Add
              </button>
            </div>
          ))}
        </div>
      )}
      {view.sources.length === 0 && view.presets.length > 0 && (
        <p className="muted small">
          <Radar size={12} /> No sources yet. Add one of the known sites above, or any job site by its address.
        </p>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- triage

function Triage({ view }: { view: SourcesView }) {
  const [open, setOpen] = useState<number | null>(null);
  if (view.triage.length === 0 && view.waiting === 0) return null;
  return (
    <section className="section">
      <h2>Sorting new jobs</h2>
      <p className="muted small">
        An agent sorts new jobs by title and short text first. Only the ones worth it are scored in full
        {view.waiting > 0 && <> · {view.waiting} waiting</>}.
      </p>
      <div className="list">
        {view.triage.map((t) => (
          <div key={t.id}>
            <button className="list-row triage-row" onClick={() => setOpen(open === t.id ? null : t.id)}>
              <div className="list-main">
                <span>{t.result ?? t.activity ?? 'Waiting'}</span>
                {t.error && <span className="error small">{t.error}</span>}
              </div>
              <span className={`pill run-${t.status === 'cancelled' ? 'cancelled' : t.status}`}>{t.status}</span>
              <span className="muted small nowrap">{timeAgo(t.finishedAt ?? t.startedAt ?? t.createdAt ?? nowSeconds())}</span>
            </button>
            {open === t.id && <TaskLog task={t} />}
          </div>
        ))}
      </div>
    </section>
  );
}
