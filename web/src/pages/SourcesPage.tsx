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
  Trash2,
  Wand2,
  X,
} from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { MailView } from '../api/generated/MailView';
import type { Place } from '../api/generated/Place';
import type { SearchPlan } from '../api/generated/SearchPlan';
import type { SourceView } from '../api/generated/SourceView';
import type { SourcesView } from '../api/generated/SourcesView';
import { EmailRow } from '../components/EmailCard';
import { MailboxForm } from '../components/MailboxForm';
import { PageHeader } from '../components/Page';
import { TaskLog } from '../components/TaskLog';
import { nowSeconds, timeAgo } from '../lib/format';
import { useNow } from '../lib/useNow';
import { useOpenInBrowser } from '../lib/useOpenInBrowser';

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
  // Job alerts by email are a source in the backend, but a switch in the
  // Email card here: it is the same mailbox and the same check.
  const sites = view.sources.filter((s) => s.kind !== 'email');
  const alerts = view.sources.find((s) => s.kind === 'email') ?? null;
  const active = sites.filter((s) => s.enabled && s.status === 'active').length;
  return (
    <>
      <section className="section">
        <div className="section-head">
          <h2>Your sources</h2>
          {sites.length > 0 && (
            <span className="muted small">
              {active} of {sites.length} searching
            </span>
          )}
        </div>
        <div className="source-list">
          {sites.map((s) => (
            <SourceCard key={s.id} source={s} hasTerms={view.plan.terms.length > 0} />
          ))}
          <EmailSource alerts={alerts} />
        </div>
      </section>
      <section className="section">
        <div className="section-head">
          <h2>Add a source</h2>
        </div>
        <div className="card add-card">
          <AddSource view={view} />
          <Suggestions view={view} />
        </div>
      </section>
    </>
  );
}

/** Job sites an agent found for the user, to add or dismiss. */
function Suggestions({ view }: { view: SourcesView }) {
  const [open, setOpen] = useState(false);
  const start = useMutation({ mutationFn: api.discoverSources });
  const add = useMutation({ mutationFn: api.addSuggestion });
  const dismiss = useMutation({ mutationFn: api.dismissSuggestion });
  const task = view.discover;
  const running = task !== null && (task.status === 'running' || task.status === 'queued');
  const error = start.error ?? add.error ?? dismiss.error;
  return (
    <div className="suggestions">
      <div className="suggestions-head">
        <div className="setup-card-icon">
          <Wand2 size={16} />
        </div>
        <div className="list-main">
          <strong>Find more job sites</strong>
          <span className="muted small">
            An agent looks for job boards that fit your field and places, checks that they list fitting jobs, and
            suggests them here. Uses tokens.
          </span>
        </div>
        <button
          className="quiet"
          disabled={running || start.isPending || view.plan.terms.length === 0}
          onClick={() => start.mutate()}
        >
          {running ? <LoaderCircle size={14} className="spin" /> : <Search size={14} />}{' '}
          {running ? 'Looking…' : 'Find sites'}
        </button>
      </div>
      {task && (
        <div className="source-meta muted small">
          <span className={task.status === 'failed' ? 'error' : undefined}>
            {running
              ? (task.activity ?? 'Starting')
              : `Last search ${timeAgo(task.finishedAt ?? task.createdAt)}${task.status === 'failed' ? ' · failed' : task.result ? `: ${task.result}` : ''}`}
          </span>
          <button className="link" onClick={() => setOpen(!open)}>
            {open ? 'Hide' : 'Show'} agent log
          </button>
        </div>
      )}
      {task?.status === 'failed' && task.error && <p className="error small">{task.error}</p>}
      {error && <p className="error small">{error.message}</p>}
      {task && open && <TaskLog task={task} shownError={task.status === 'failed' ? task.error : null} />}
      {view.suggestions.length > 0 && (
        <div className="presets">
          {view.suggestions.map((s) => (
            <div className="preset" key={s.id}>
              <div className="list-main">
                <strong>
                  {s.name}{' '}
                  <a href={s.url} target="_blank" rel="noreferrer" className="muted small">
                    {s.url.replace(/^https?:\/\/(www\.)?/, '')} <ExternalLink size={10} />
                  </a>
                </strong>
                <span className="muted small">{s.reason}</span>
              </div>
              <button disabled={add.isPending} onClick={() => add.mutate(s.id)} title="Questr learns how to read it">
                <Plus size={14} /> Add
              </button>
              <button
                className="quiet icon"
                title="Not for me"
                disabled={dismiss.isPending}
                onClick={() => dismiss.mutate(s.id)}
              >
                <X size={14} />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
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
  const openInBrowser = useOpenInBrowser();
  const error = toggle.error ?? learn.error ?? useBrowser.error ?? scan.error ?? remove.error ?? openInBrowser.error;
  const scan_ = s.lastScan;
  const isWeb = s.kind === 'web_search';
  const isEmail = s.kind === 'email';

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
            ) : isEmail ? (
              <>
                <Mail size={12} /> Job alerts in your mailbox
              </>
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
            <button
              className="quiet"
              disabled={!hasTerms || scan.isPending || !!taskActive || (isEmail && scan_?.status === 'running')}
              onClick={() => scan.mutate()}
              title={isEmail ? 'Check the inbox now, for answers and job alerts' : undefined}
            >
              <RefreshCw size={14} /> {isEmail ? 'Check now' : 'Search'}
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
            <button
              className="quiet"
              disabled={openInBrowser.isPending}
              onClick={() => openInBrowser.mutate(s.url)}
              title="Open this site in Questr's browser to log in"
            >
              <Globe size={14} /> Log in
            </button>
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
      {s.checkUrl && (
        <div className="site-check">
          <p className="small">
            The site shows a check (a captcha or "are you human") that Questr's browser cannot pass by itself. Solve it
            once in the browser, then {s.method ? 'search' : 'learn the site'} again.
          </p>
          <button className="quiet" disabled={openInBrowser.isPending} onClick={() => openInBrowser.mutate(s.checkUrl!)}>
            <Globe size={14} /> Solve in the browser
          </button>
        </div>
      )}
      {s.notes && <p className="muted small">{s.notes}</p>}
      {isEmail && s.enabled && (
        <p className="muted small">
          Each inbox check also reads the job alerts from LinkedIn, Indeed, StepStone, XING, Glassdoor and others. Their
          jobs go the usual way: known ones are dropped, the rest sorted and scored. Set up the alerts on those sites,
          sent to an address that reaches your connected mailbox. LinkedIn and XING show the whole posting only when you
          are logged in, so Questr reads those in its browser:{' '}
          <Link to="/browser">log in there once</Link>.
        </p>
      )}

      <div className="source-meta muted small">
        {scan_ && (
          <span className={scan_.status === 'failed' ? 'error' : undefined}>
            {scan_.status === 'running' ? (
              <span className="source-search-progress" role="status" aria-label="Source search in progress">
                <Cog size={14} className="spin" aria-hidden="true" />
                {isEmail ? 'Reading job alerts' : 'Searching'} since {timeAgo(scan_.startedAt)}…
              </span>
            ) : isEmail ? (
              <>
                Last check {timeAgo(scan_.finishedAt ?? scan_.startedAt)}:{' '}
                {scan_.searches === 0
                  ? 'no job alerts'
                  : `${scan_.found} job${scan_.found === 1 ? '' : 's'} from ${scan_.searches} alert email${scan_.searches === 1 ? '' : 's'}, ${scan_.new} new`}
                {scan_.kept !== null && scan_.new > 0 && `, ${scan_.kept} kept`}
                {scan_.status === 'failed' && ' · failed'}
              </>
            ) : (
              <>
                Last search {timeAgo(scan_.finishedAt ?? scan_.startedAt)}: {scan_.found} found, {scan_.new} new
                {scan_.kept !== null && scan_.new > 0 && `, ${scan_.kept} kept`}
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
      {task && showLog && <TaskLog task={task} shownError={s.statusDetail} />}
    </article>
  );
}

const MAIL_INTERVALS = [
  { minutes: 15, label: 'every 15 minutes' },
  { minutes: 30, label: 'every 30 minutes' },
  { minutes: 60, label: 'every hour' },
  { minutes: 180, label: 'every 3 hours' },
  { minutes: 720, label: 'twice a day' },
  { minutes: 0, label: 'only when I ask' },
];

/** The user's mailbox: connecting it, the inbox check and its latest finds. */
function EmailSource({ alerts }: { alerts: SourceView | null }) {
  const queryClient = useQueryClient();
  const mail = useQuery({ queryKey: ['mail'], queryFn: api.mail });
  const profile = useQuery({ queryKey: ['profile'], queryFn: api.profile });
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState(false);
  const onView = (view: MailView) => queryClient.setQueryData(['mail'], view);
  const patch = useMutation({ mutationFn: api.patchMail, onSuccess: onView });
  const check = useMutation({ mutationFn: api.checkMail, onSuccess: onView });
  const disconnect = useMutation({ mutationFn: api.disconnectMail, onSuccess: onView });
  const m = mail.data;
  if (!m) return null;
  const account = m.account;
  const on = m.enabled && account !== null;
  const task = m.task;
  const checking = task !== null && (task.status === 'running' || task.status === 'queued');
  const error = patch.error ?? check.error ?? disconnect.error ?? mail.error;
  const connected = (view: MailView) => {
    onView(view);
    setEditing(false);
  };

  return (
    <article className={`card source-card email-source${on ? '' : ' paused'}`}>
      <div className="source-head">
        <div className="list-main">
          <div className="source-title">
            <strong>Email</strong>
            <span className={`pill source-${on ? 'active' : 'paused'}`}>
              {checking && <LoaderCircle size={11} className="spin" />}
              {on ? 'Active' : account ? 'Off' : 'Not connected'}
            </span>
            {account && (
              <button
                className="source-toggle"
                type="button"
                role="switch"
                aria-checked={on}
                aria-label={`Email: ${on ? 'on' : 'off'}`}
                title={on ? 'Turn mail off' : 'Turn mail on'}
                disabled={patch.isPending}
                onClick={() => patch.mutate({ enabled: !on })}
              >
                <span />
              </button>
            )}
          </div>
          {account && (
            <span className="muted small">
              <Mail size={12} /> {account.address}
              {account.provider ? ` · ${account.provider}` : ` · ${account.imap.host}`}
            </span>
          )}
        </div>
        <div className="source-actions">
          {on && !editing && (
            <button className="quiet" disabled={checking || check.isPending} onClick={() => check.mutate()}>
              <RefreshCw size={14} /> Check now
            </button>
          )}
          {account && !editing && (
            <button className="quiet" onClick={() => setEditing(true)}>
              Change
            </button>
          )}
        </div>
      </div>

      {!account || editing ? (
        <>
          {!account && (
            <p className="muted small">
              Connect your mailbox: Questr checks it for answers to your applications, marks rejections, interviews and
              offers on the job, saves reply drafts in your drafts folder, and applies by email where a posting asks
              for it. It never deletes mail and sends nothing else.
            </p>
          )}
          <MailboxForm
            account={account}
            suggestedAddress={profile.data?.email ?? ''}
            onDone={connected}
            onCancel={account ? () => setEditing(false) : undefined}
          />
          {account && (
            <p className="small">
              <button
                className="link"
                disabled={disconnect.isPending}
                onClick={() => {
                  if (confirm(`Disconnect ${account.address}? Questr forgets the login; saved mail stays.`)) {
                    disconnect.mutate(undefined, { onSuccess: () => setEditing(false) });
                  }
                }}
              >
                Disconnect this mailbox
              </button>
            </p>
          )}
        </>
      ) : on ? (
        <>
          <p className="muted small">
            Questr reads answers to your applications, marks rejections, interviews and offers on the job, saves reply
            drafts in your drafts folder and shows what needs you on Needs you. Postings that take applications only by
            email get one, with your cover letter and CV attached. It never sends anything else.
          </p>
          <p className="muted small">
            {m.watchedFolders.length > 0
              ? `Also checks these folders: ${m.watchedFolders.join(', ')}.`
              : 'To check another mailbox folder too, tell Questr in chat.'}
          </p>
        </>
      ) : (
        <p className="muted small">Off. Turn it on to check your inbox for answers and apply by email.</p>
      )}

      {on && !editing && m.sender.mismatch && <SenderHint mail={m} />}
      {on && !editing && m.sender.profileEmailArrives && (
        <p className="muted small">
          Mail to {m.sender.profileEmail} (your profile) arrives in this mailbox too, so Questr reads replies to both
          addresses.
        </p>
      )}
      {on && !editing && (
        <div className="source-meta muted small">
          {task && (
            <span className={task.status === 'failed' ? 'error' : undefined}>
              {checking ? (
                <span className="source-search-progress" role="status">
                  <Cog size={14} className="spin" aria-hidden="true" />
                  Checking{task.startedAt ? ` since ${timeAgo(task.startedAt)}` : ''}…
                </span>
              ) : (
                <>
                  Last check {timeAgo(task.finishedAt ?? task.createdAt)}
                  {task.status === 'failed' ? ' · failed' : task.result ? `: ${task.result}` : ''}
                </>
              )}
            </span>
          )}
          <label className="inline-select">
            Check{' '}
            <select
              value={m.intervalMinutes}
              disabled={patch.isPending}
              onChange={(e) => patch.mutate({ intervalMinutes: Number(e.target.value) })}
            >
              {MAIL_INTERVALS.map((i) => (
                <option key={i.minutes} value={i.minutes}>
                  {i.label}
                </option>
              ))}
            </select>
          </label>
          {task && (
            <button className="link" onClick={() => setOpen(!open)}>
              {open ? 'Hide' : 'Show'} agent log
            </button>
          )}
        </div>
      )}
      {on && !editing && <JobAlerts source={alerts} />}
      {on && task?.status === 'failed' && task.error && <p className="error small">{task.error}</p>}
      {error && <p className="error small">{error.message}</p>}
      {task && open && <TaskLog task={task} shownError={on && task.status === 'failed' ? task.error : null} />}
      {on && !editing && m.recent.length > 0 && (
        <details className="email-recent">
          <summary className="small">Recent mail ({m.recent.length})</summary>
          <div className="email-list">
            {m.recent.map((e) => (
              <EmailRow key={e.id} email={e} showJob />
            ))}
          </div>
        </details>
      )}
    </article>
  );
}

/** The switch in the Email card that also reads job alert mails: on turns
 * the "Job alerts by email" source on, or adds it the first time. */
function JobAlerts({ source }: { source: SourceView | null }) {
  const queryClient = useQueryClient();
  const done = () => queryClient.invalidateQueries({ queryKey: ['sources'] });
  const add = useMutation({ mutationFn: () => api.addSource({ preset: 'email_alerts' }), onSuccess: done });
  const toggle = useMutation({
    mutationFn: (enabled: boolean) => api.updateSource(source!.id, { enabled }),
    onSuccess: done,
  });
  const on = !!source?.enabled;
  const scan = source?.lastScan;
  const error = add.error ?? toggle.error;
  return (
    <div className="job-alerts">
      <div className="source-title">
        <button
          className="source-toggle"
          type="button"
          role="switch"
          aria-checked={on}
          aria-label={`Read job alerts: ${on ? 'on' : 'off'}`}
          disabled={add.isPending || toggle.isPending}
          onClick={() => (source ? toggle.mutate(!on) : add.mutate())}
        >
          <span />
        </button>
        <strong className="small">Also read job alerts</strong>
        {source && source.jobs > 0 && <span className="muted small">{source.jobs} jobs</span>}
      </div>
      <p className="muted small">
        {on ? (
          <>
            Each check also reads the job alerts from LinkedIn, Indeed, StepStone, XING, Glassdoor and others; their
            jobs are sorted and scored like any other. Set up the alerts on those sites, sent to this mailbox. For
            LinkedIn and XING postings, <Link to="/browser">log in once in Questr's browser</Link>.
          </>
        ) : (
          'Turn on to find jobs in the alert mails that job sites send you.'
        )}
      </p>
      {on && scan && scan.status !== 'running' && (
        <p className={`small ${scan.status === 'failed' ? 'error' : 'muted'}`}>
          Job alerts, last check {timeAgo(scan.finishedAt ?? scan.startedAt)}:{' '}
          {scan.searches === 0
            ? 'none'
            : `${scan.found} job${scan.found === 1 ? '' : 's'} from ${scan.searches} alert email${scan.searches === 1 ? '' : 's'}, ${scan.new} new`}
          {scan.kept !== null && scan.new > 0 && `, ${scan.kept} kept`}
          {scan.status === 'failed' && ' · failed'}
        </p>
      )}
      {on && scan?.error && <ScanErrors text={scan.error} />}
      {error && <p className="error small">{error.message}</p>}
    </div>
  );
}

/** Mail goes out from another address than the one in the profile. */
function SenderHint({ mail }: { mail: MailView }) {
  const { profileEmail, fromAddress } = mail.sender;
  const prompt = `Mail from Questr comes from ${fromAddress}, not from ${profileEmail}. What should I do?`;
  return (
    <details className="sender-hint">
      <summary className="small">
        Mail goes out from {fromAddress}, but your profile (CV, cover letter) says {profileEmail}
      </summary>
      <p className="small">
        Employers who write to {profileEmail} instead of answering the mail reach a mailbox Questr does not read. Either
        connect the mailbox of {profileEmail} here (Change), or put {fromAddress} in your profile.{' '}
        <Link to={`/assistant?${new URLSearchParams({ prompt })}`}>Ask the Assistant</Link>
      </p>
    </details>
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
        <>
          <h3 className="subhead">Known sites · one click</h3>
          {view.sources.length === 0 && (
            <p className="muted small">
              <Radar size={12} /> No sources yet. Add one of these, or any job site by its address.
            </p>
          )}
          <div className="preset-grid">
            {view.presets.filter((p) => p.key !== 'email_alerts').map((p) => (
              <div className="preset-tile" key={p.key}>
                <div className="preset-tile-head">
                  <strong>{p.name}</strong>
                  <button
                    className="small-button"
                    disabled={add.isPending}
                    onClick={() => add.mutate({ preset: p.key })}
                    aria-label={`Add ${p.name}`}
                  >
                    <Plus size={13} /> Add
                  </button>
                </div>
                <span className="muted small clamp-3" title={p.description}>
                  {p.description}
                </span>
              </div>
            ))}
          </div>
        </>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- triage

const TRIAGE_SHOWN = 4;

function Triage({ view }: { view: SourcesView }) {
  const [open, setOpen] = useState<number | null>(null);
  const [all, setAll] = useState(false);
  if (view.triage.length === 0 && view.waiting === 0) return null;
  const shown = all ? view.triage : view.triage.slice(0, TRIAGE_SHOWN);
  return (
    <section className="section">
      <div className="section-head">
        <h2>Sorting new jobs</h2>
        {view.triage.length > TRIAGE_SHOWN && (
          <button className="link small" onClick={() => setAll(!all)}>
            {all ? 'Show fewer' : `Show all ${view.triage.length}`}
          </button>
        )}
      </div>
      <p className="muted small">
        An agent sorts new jobs by title and short text first. Only the ones worth it are scored in full
        {view.waiting > 0 && <> · {view.waiting} waiting</>}.
      </p>
      <div className="list">
        {shown.map((t) => (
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
