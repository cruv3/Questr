import { useEffect, useState, type FormEvent, type ReactNode } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Archive, Briefcase, Copy, ExternalLink, FileText, Gauge, Globe, MessageSquare, Plus, RotateCcw, Send, SquarePen, Trash2, X } from 'lucide-react';
import { Link, useNavigate, useSearchParams } from 'react-router';
import { api, pageUrl, pdfUrl } from '../api/client';
import type { ApplyMode } from '../api/generated/ApplyMode';
import type { DocumentInfo } from '../api/generated/DocumentInfo';
import type { DocumentKind } from '../api/generated/DocumentKind';
import type { JobDetail } from '../api/generated/JobDetail';
import type { JobSummary } from '../api/generated/JobSummary';
import { EarlierApplications } from '../components/EarlierApplications';
import { JobMarks } from '../components/JobMarks';
import { EmptyState, PageHeader } from '../components/Page';
import { RunStatusPill, ScoreBadge, StepChips } from '../components/Pipeline';
import { timeAgo } from '../lib/format';
import { EmailRow } from '../components/EmailCard';
import { DOCUMENT_LABEL, OUTCOME_LABEL, RESPONSE_LABEL, jobTitle, shortUrl } from '../lib/labels';

type Tab = 'matches' | 'below' | 'unscored' | 'applied' | 'rejected' | 'dismissed' | 'archived';
type Sort = 'score' | 'newest';

const TABS: { key: Tab; label: (min: number) => string }[] = [
  { key: 'matches', label: (min) => `Matches (${min}+)` },
  { key: 'below', label: (min) => `Below ${min}` },
  { key: 'unscored', label: () => 'Not scored yet' },
  { key: 'applied', label: () => 'Applied' },
  { key: 'rejected', label: () => 'Rejected' },
  { key: 'dismissed', label: () => 'Dismissed' },
  { key: 'archived', label: () => 'Archived' },
];

/** Tabs of jobs that are out of the open lists, newest mark first. */
const CLOSED: Tab[] = ['applied', 'rejected', 'dismissed', 'archived'];

function tabOf(job: JobSummary, min: number): Tab {
  switch (job.status) {
    case 'applied':
      return job.response === 'rejected' ? 'rejected' : 'applied';
    case 'dismissed':
    case 'skipped':
      return 'dismissed';
    case 'archived':
      return 'archived';
    case 'scored':
      return job.score != null && job.score >= min ? 'matches' : 'below';
    default:
      return 'unscored';
  }
}

export function JobsPage() {
  const jobs = useQuery({ queryKey: ['jobs'], queryFn: api.jobs });
  const settings = useQuery({ queryKey: ['settings'], queryFn: api.settings });
  const min = settings.data?.settings.search.minScore ?? 70;
  const [params, setParams] = useSearchParams();
  const selected = params.get('job') ? Number(params.get('job')) : null;
  const tab = (params.get('tab') as Tab | null) ?? 'matches';
  const setParam = (key: string, value: string | null) => {
    const next = new URLSearchParams(params);
    if (value === null) next.delete(key);
    else next.set(key, value);
    setParams(next);
  };
  const select = (id: number | null) => setParam('job', id === null ? null : String(id));
  const [query, setQuery] = useState('');
  const [sort, setSort] = useState<Sort>('score');

  const counts = new Map<Tab, number>();
  for (const job of jobs.data ?? []) {
    const t = tabOf(job, min);
    counts.set(t, (counts.get(t) ?? 0) + 1);
  }
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = (jobs.data ?? [])
    .filter((j) => tabOf(j, min) === tab)
    .filter((j) => {
      const text = [j.title, j.company, j.location, j.url].join(' ').toLowerCase();
      return words.every((w) => text.includes(w));
    })
    .sort((a, b) => {
      if (CLOSED.includes(tab)) return (b.appliedAt ?? b.updatedAt) - (a.appliedAt ?? a.updatedAt);
      if (sort === 'score' && (a.score ?? -1) !== (b.score ?? -1)) return (b.score ?? -1) - (a.score ?? -1);
      return b.createdAt - a.createdAt;
    });

  return (
    <>
      <div>
        <PageHeader title="Jobs" description="Every job, scored against your profile." />
        <AddJob onAdded={select} />
        {jobs.isError && <p className="error">{jobs.error.message}</p>}
        {jobs.data?.length === 0 && (
          <EmptyState icon={Briefcase} title="No jobs yet">
            Paste the link of a job posting above, or set up the job search on the <Link to="/sources">Sources</Link>{' '}
            page. Questr reads each job and scores it against your profile. When you want to apply, it writes the cover
            letter and CV.
          </EmptyState>
        )}
        {jobs.data && jobs.data.length > 0 && (
          <>
            <div className="job-tabs">
              {TABS.map((t) => (
                <button
                  key={t.key}
                  className={t.key === tab ? 'selected' : ''}
                  onClick={() => setParam('tab', t.key === 'matches' ? null : t.key)}
                >
                  {t.label(min)} <span className="count">{counts.get(t.key) ?? 0}</span>
                </button>
              ))}
            </div>
            <div className="job-filters">
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Filter by title, company or place…"
              />
              {!CLOSED.includes(tab) && (
                <select value={sort} onChange={(e) => setSort(e.target.value as Sort)}>
                  <option value="score">Best score first</option>
                  <option value="newest">Newest first</option>
                </select>
              )}
              <BulkActions tab={tab} jobs={(jobs.data ?? []).filter((j) => tabOf(j, min) === tab)} />
            </div>
            {shown.length === 0 ? (
              <p className="muted">{words.length > 0 ? 'No job matches the filter.' : 'Nothing here.'}</p>
            ) : (
              <table className="table">
                <thead>
                  <tr>
                    <th>Position</th>
                    <th>Score</th>
                    <th>{shown.some(hasStatus) ? 'Status' : ''}</th>
                    <th>{tab === 'applied' || tab === 'rejected' ? 'Applied' : tab === 'dismissed' || tab === 'archived' ? 'When' : 'Added'}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {shown.map((job) => (
                    <tr
                      key={job.id}
                      className={[job.id === selected ? 'selected' : '', tab === 'dismissed' || tab === 'archived' ? 'dim' : ''].join(' ')}
                      onClick={() => select(job.id)}
                    >
                      <td>
                        <div className="cell-title">{jobTitle(job)}</div>
                        <div className="muted small clamp-2">
                          {[job.location, job.scoreSummary].filter(Boolean).join(' · ') || shortUrl(job.url)}
                        </div>
                      </td>
                      <td>
                        <ScoreBadge job={job} />
                      </td>
                      <td>
                        {job.status === 'skipped' ? (
                          <span className="pill">Sorted out</span>
                        ) : job.status === 'dismissed' ? (
                          <span className="pill">Dismissed</span>
                        ) : job.status === 'archived' ? (
                          <span className="pill">Archived</span>
                        ) : job.status === 'applied' && job.response ? (
                          <span className={`pill response-${job.response}`}>{RESPONSE_LABEL[job.response] ?? job.response}</span>
                        ) : job.status === 'applied' ? (
                          <span className="pill run-done">Applied</span>
                        ) : job.status === 'triaging' ? (
                          <span className="pill run-running" title="A quick look sorts out jobs that clearly do not fit">
                            Sorting
                          </span>
                        ) : job.status === 'new' ? (
                          <span className="pill" title="A quick look sorts out jobs that clearly do not fit; scoring comes after it">
                            Waiting to be sorted
                          </span>
                        ) : (
                          // A finished run needs no word: the score shows it. Only work in
                          // progress and failures are worth a glance.
                          job.lastRunStatus &&
                          job.lastRunStatus !== 'done' && <RunStatusPill status={job.lastRunStatus} />
                        )}
                      </td>
                      <td className="muted small nowrap">
                        {timeAgo(
                          CLOSED.includes(tab)
                            ? (job.appliedAt ?? job.updatedAt)
                            : job.createdAt,
                        )}
                      </td>
                      <td className="row-actions">
                        <JobMarks job={job} compact />
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </>
        )}
      </div>
      {selected !== null && <JobPanel jobId={selected} onClose={() => select(null)} />}
    </>
  );
}

const busy = (j: JobSummary) => j.lastRunStatus === 'queued' || j.lastRunStatus === 'running';
/** New listings get a quick look first that sorts out clear misfits; only
 * after it can a job be scored. */
const sorting = (j: JobSummary) => j.status === 'new' || j.status === 'triaging';

/** Work on every job of a tab at once: score the unscored ones, score
 * again after a profile change, apply to all matches. */
function BulkActions({ tab, jobs }: { tab: Tab; jobs: JobSummary[] }) {
  const queryClient = useQueryClient();
  // The note belongs to the tab it was made on.
  const [noteFor, setNoteFor] = useState<{ tab: Tab; text: string } | null>(null);
  const note = noteFor?.tab === tab ? noteFor.text : null;
  const done = (what: string) => (res: { queued: number }) => {
    setNoteFor({ tab, text: res.queued === 0 ? 'Nothing to start.' : `${res.queued} job${res.queued === 1 ? '' : 's'} ${what}.` });
    queryClient.invalidateQueries({ queryKey: ['jobs'] });
    queryClient.invalidateQueries({ queryKey: ['status'] });
  };
  const score = useMutation({ mutationFn: api.scoreAll, onSuccess: done('queued for scoring') });
  const apply = useMutation({ mutationFn: api.applyMatches, onSuccess: done('queued to apply') });
  const archive = useMutation({ mutationFn: api.archiveBelow, onSuccess: done('archived') });
  const idle = jobs.filter((j) => !busy(j) && (tab !== 'unscored' || j.status === 'found'));
  const error = score.error ?? apply.error ?? archive.error;
  const waiting = tab === 'unscored' ? jobs.filter(sorting).length : 0;
  const hint =
    waiting > 0
      ? `${waiting} new listing${waiting === 1 ? ' is' : 's are'} sorted first: Questr drops the ones that clearly do not fit, then scores the rest.`
      : null;

  let buttons: ReactNode = null;
  if (tab === 'unscored') {
    buttons = (
      <button className="primary" disabled={idle.length === 0 || score.isPending} onClick={() => score.mutate('unscored')}>
        <Gauge size={15} /> Score all{idle.length > 0 && ` (${idle.length})`}
      </button>
    );
  } else if (tab === 'matches' || tab === 'below') {
    // Only the jobs of this tab: rescoring hundreds of low scores costs
    // time and tokens when only the matches matter.
    const open = jobs.filter((j) => !busy(j));
    const rescore = () =>
      window.confirm(
        `Score the ${open.length} job${open.length === 1 ? '' : 's'} in ${tab === 'matches' ? 'Matches' : 'Below'} again against your current profile?` +
          (tab === 'matches' ? ' Jobs that still match wait for your approval again.' : ''),
      ) && score.mutate(tab);
    buttons = (
      <>
        <button
          disabled={open.length === 0 || score.isPending}
          onClick={rescore}
          title="After you changed your profile or preferences: scores only the jobs in this tab"
        >
          <RotateCcw size={15} /> Score again{open.length > 0 && ` (${open.length})`}
        </button>
        {tab === 'below' && (
          <button
            disabled={open.length === 0 || archive.isPending}
            onClick={() =>
              window.confirm(
                `Archive ${open.length} job${open.length === 1 ? '' : 's'} below the minimum score? They move to Archived and are never scored again. Questr still knows them, so they do not come back from the search.`,
              ) && archive.mutate()
            }
            title="Move every job below the minimum score to Archived"
          >
            <Archive size={15} /> Archive all{open.length > 0 && ` (${open.length})`}
          </button>
        )}
        {tab === 'matches' && (
          <button
            className="primary"
            disabled={idle.length === 0 || apply.isPending}
            onClick={() =>
              window.confirm(
                `Apply to ${idle.length} job${idle.length === 1 ? '' : 's'}? Questr prepares the requested documents and sends each application.`,
              ) && apply.mutate()
            }
          >
            <Send size={15} /> Apply to all{idle.length > 0 && ` (${idle.length})`}
          </button>
        )}
      </>
    );
  }
  if (!buttons) return null;
  return (
    <>
      {buttons}
      {(error || note || hint) && (
        <p className={`bulk-note ${error ? 'error' : 'muted'} small`}>{error?.message ?? note ?? hint}</p>
      )}
    </>
  );
}

function AddJob({ onAdded }: { onAdded: (jobId: number) => void }) {
  const queryClient = useQueryClient();
  const [url, setUrl] = useState('');
  const [note, setNote] = useState<string | null>(null);
  const add = useMutation({
    mutationFn: () => api.addJob(url),
    onSuccess: (res) => {
      setUrl('');
      setNote(res.duplicate ? 'This job is already in the list.' : null);
      queryClient.invalidateQueries({ queryKey: ['jobs'] });
      onAdded(res.jobId);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setNote(null);
    if (url.trim()) add.mutate();
  };
  return (
    <form className="add-job" onSubmit={submit}>
      <input
        value={url}
        onChange={(e) => setUrl(e.target.value)}
        placeholder="Paste the link of a job posting…"
        type="url"
        required
      />
      <button className="primary" type="submit" disabled={add.isPending}>
        <Plus size={15} /> Add and run
      </button>
      {(add.error || note) && <p className={add.error ? 'error' : 'muted'}>{add.error?.message ?? note}</p>}
    </form>
  );
}

function JobPanel({ jobId, onClose }: { jobId: number; onClose: () => void }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const detail = useQuery({
    queryKey: ['job', jobId],
    queryFn: () => api.job(jobId),
  });
  const rerun = useMutation({
    mutationFn: () => api.rerunJob(jobId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['job', jobId] }),
  });
  const prepare = useMutation({
    mutationFn: () => api.prepareJob(jobId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['job', jobId] }),
  });
  const apply = useMutation({
    mutationFn: (mode: ApplyMode) => api.applyJob(jobId, mode),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['job', jobId] }),
  });
  const remove = useMutation({
    mutationFn: () => api.deleteJob(jobId),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['jobs'] });
      onClose();
    },
  });

  const d = detail.data;
  const packageName = d?.applicationFormat === 'short_answer' ? 'CV and short answer'
    : d?.applicationFormat === 'cv_only' ? 'CV' : 'cover letter and CV';
  const active = d?.runs.some((r) => r.status === 'running' || r.status === 'queued');
  const applying = d?.runs.some(
    (r) => (r.status === 'running' || r.status === 'queued') && r.steps.some((s) => s.kind === 'apply'),
  );
  const startApply = (mode: ApplyMode) => {
    const text =
      mode === 'submit'
        ? `Questr will apply using your profile and latest ${packageName}. Submit this application?`
        : 'Questr fills in the application form but does not submit it. You check and submit it in the browser. Go ahead?';
    if (window.confirm(text)) apply.mutate(mode);
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  return (
    <>
      <div className="drawer-backdrop" onClick={onClose} />
      <aside className="side-panel">
        <div className="panel-head">
          <div>
            <h2>{d ? jobTitle(d.job) : 'Loading…'}</h2>
            {d && (
              <p className="muted small">
                {d.job.location && `${d.job.location} · `}
                <a href={d.job.url} target="_blank" rel="noreferrer" className="muted">
                  {shortUrl(d.job.url)} <ExternalLink size={11} />
                </a>
              </p>
            )}
          </div>
          <button className="quiet icon" onClick={onClose} title="Close">
            <X size={16} />
          </button>
        </div>
        {detail.isError && <p className="error">{detail.error.message}</p>}
        {d && (
          <>
            <EarlierApplications earlier={d.earlierApplications} />
            <div className="panel-actions">
              {d.job.score != null && (
                <button
                  className={d.documents.length === 0 ? 'primary' : ''}
                  onClick={() => prepare.mutate()}
                  disabled={active || prepare.isPending}
                  title={`Write and review your ${packageName}`}
                >
                  <FileText size={14} /> {d.documents.length === 0 ? `Write ${packageName}` : `Rewrite ${packageName}`}
                </button>
              )}
              <JobMarks job={d.job} />
            </div>
            {d.job.score != null && d.job.status !== 'applied' && !d.earlierApplications.some((e) => e.sameJob) && (
              <div className="panel-actions">
                <button
                  className={d.documents.length > 0 ? 'primary' : ''}
                  onClick={() => startApply('submit')}
                  disabled={active || apply.isPending}
                  title="Prepare any missing documents and submit the application."
                >
                  <Send size={14} /> Apply with Questr
                </button>
                <button
                  onClick={() => startApply('fill_only')}
                  disabled={active || apply.isPending}
                  title="Fill in the form; you check and submit it in the browser"
                >
                  <SquarePen size={14} /> Fill in only
                </button>
                {applying && (
                  <Link className="button quiet" to="/browser">
                    <Globe size={14} /> Watch in the browser
                  </Link>
                )}
                {apply.error && <p className="error">{apply.error.message}</p>}
              </div>
            )}
            <div className="panel-actions">
              <button className="quiet" onClick={() => rerun.mutate()} disabled={active || rerun.isPending}>
                <RotateCcw size={14} /> Score again
              </button>
              <button
                onClick={() => navigate(`/assistant?job=${jobId}`)}
                title="Talk about this job with the Assistant"
              >
                <MessageSquare size={14} /> Ask the Assistant
              </button>
              <button
                className="quiet danger"
                disabled={active || remove.isPending}
                onClick={() => window.confirm('Delete this job with its documents and history?') && remove.mutate()}
              >
                <Trash2 size={14} /> Delete
              </button>
              {(rerun.error || remove.error || prepare.error) && (
                <p className="error">{(rerun.error ?? remove.error ?? prepare.error)?.message}</p>
              )}
            </div>
            {d.applications.length > 0 && (
              <section className="applications">
                <h3>Applications</h3>
                {d.applications.map((a) => (
                  <div key={a.id} className={`application ${a.outcome}`}>
                    <strong>{OUTCOME_LABEL[a.outcome]}</strong>{' '}
                    <span className="muted small">{timeAgo(a.createdAt)}</span>
                    <p className="small">{a.details}</p>
                    {a.url && (
                      <a href={a.url} target="_blank" rel="noreferrer" className="small">
                        {shortUrl(a.url)} <ExternalLink size={11} />
                      </a>
                    )}
                  </div>
                ))}
              </section>
            )}
            {d.emails.length > 0 && (
              <section className="applications">
                <h3>
                  Mail
                  {d.job.response && (
                    <span className={`pill response-${d.job.response}`}>{RESPONSE_LABEL[d.job.response] ?? d.job.response}</span>
                  )}
                </h3>
                <div className="email-list">
                  {d.emails.map((e) => (
                    <EmailRow key={e.id} email={e} />
                  ))}
                </div>
              </section>
            )}
            <ScoreSection detail={d} />
            {d.applicationFormat !== 'letter' && (
              <p className="small muted">
                {d.applicationFormat === 'short_answer'
                  ? 'The posting asks for a short answer. Questr uses it as text and attaches only your CV.'
                  : 'The posting asks for your CV only. Questr omits the letter and extra attachments.'}
              </p>
            )}
            <Documents documents={d.documents} />
            <Runs detail={d} />
            {d.description && (
              <details className="posting">
                <summary>Posting text</summary>
                <div className="posting-text">{d.description}</div>
              </details>
            )}
          </>
        )}
      </aside>
    </>
  );
}

function ScoreSection({ detail }: { detail: JobDetail }) {
  const { job, pros, cons } = detail;
  if (job.score == null) return <p className="muted">{job.scoreSummary ?? 'Not scored yet.'}</p>;
  return (
    <section className="panel-section">
      <div className="score-line">
        <ScoreBadge job={job} />
        <span>{job.scoreSummary}</span>
      </div>
      {detail.analysisOutdated && (
        <p className="small muted">The posting, CV or preferences changed. Use “Score again” to refresh this analysis.</p>
      )}
      <div className="pros-cons">
        {pros.length > 0 && (
          <ul className="pros">
            {pros.map((p) => (
              <li key={p}>{p}</li>
            ))}
          </ul>
        )}
        {cons.length > 0 && (
          <ul className="cons">
            {cons.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        )}
      </div>
      {detail.requirements.length > 0 && <RequirementList detail={detail} />}
      {!detail.analysisOutdated && detail.requirements.length === 0 && (
        <p className="small muted">Use “Score again” to compare the requirements with your master CV.</p>
      )}
    </section>
  );
}

const FIT_LABEL = { direct: 'Direct match', related: 'Transferable', unknown: 'Open question', conflict: 'Conflict' };
const PRIORITY_LABEL = { required: 'Required', core: 'Core task', bonus: 'Nice to have' };

function RequirementList({ detail }: { detail: JobDetail }) {
  const { requirements, job } = detail;
  const openCount = requirements.filter((row) => row.fit === 'unknown').length;
  const prompt = 'Help me strengthen this application. Start with the most important gap and ask me one specific question about my experience.';
  return (
    <details className="requirement-list">
      <summary>
        Requirements and CV evidence
        <span className="muted small">
          {requirements.length} reviewed{openCount > 0 && ` · ${openCount} open`}
        </span>
      </summary>
      <ol>
        {requirements.map((row) => (
          <li key={row.requirement}>
            <div className="requirement-meta">
              <span className={`fit-${row.fit}`}>{FIT_LABEL[row.fit]}</span>
              <span className="muted">{PRIORITY_LABEL[row.priority]}</span>
            </div>
            <strong>{row.requirement}</strong>
            {row.evidence && <blockquote><span className="muted">Master CV</span> {row.evidence}</blockquote>}
            <p>{row.note}</p>
          </li>
        ))}
      </ol>
      {requirements.some((row) => row.fit !== 'direct') && (
        <Link className="button" to={`/assistant?job=${job.id}&prompt=${encodeURIComponent(prompt)}`}>
          <MessageSquare size={14} /> Discuss gaps with the Assistant
        </Link>
      )}
    </details>
  );
}

const KINDS: DocumentKind[] = ['cover_letter', 'cv'];

function Documents({ documents }: { documents: DocumentInfo[] }) {
  const available = KINDS.filter((k) => documents.some((d) => d.kind === k));
  const [kind, setKind] = useState<DocumentKind | null>(null);
  const [version, setVersion] = useState<number | null>(null);
  const shownKind = kind && available.includes(kind) ? kind : available[0];
  if (!shownKind) return null;
  const versions = documents.filter((d) => d.kind === shownKind); // newest first
  const doc = versions.find((d) => d.id === version) ?? versions[0];

  return (
    <section className="panel-section">
      <div className="doc-bar">
        <div className="segmented">
          {available.map((k) => (
            <button
              key={k}
              className={k === shownKind ? 'selected' : ''}
              onClick={() => {
                setKind(k);
                setVersion(null);
              }}
            >
              {k === 'cover_letter' && documents.find((d) => d.kind === k)?.answer ? 'Short answer' : DOCUMENT_LABEL[k]}
            </button>
          ))}
        </div>
        {versions.length > 1 && (
          <select value={doc.id} onChange={(e) => setVersion(Number(e.target.value))}>
            {versions.map((v) => (
              <option key={v.id} value={v.id}>
                {v.answer ? 'Short answer' : DOCUMENT_LABEL[v.kind]} · v{v.version} · {timeAgo(v.createdAt)}
              </option>
            ))}
          </select>
        )}
        {!doc.answer && <a className="button quiet" href={pdfUrl(doc.id, doc.createdAt)} target="_blank" rel="noreferrer">
          <ExternalLink size={14} /> Open
        </a>}
      </div>
      {doc.answer ? <ShortAnswer key={`answer-${doc.id}`} text={doc.answer} /> : <div className="doc-pages">
        {Array.from({ length: doc.pages }, (_, i) => (
          <img key={`${doc.id}-${i}`} src={pageUrl(doc.id, i + 1, doc.createdAt)} alt={`${DOCUMENT_LABEL[doc.kind]}, page ${i + 1}`} />
        ))}
      </div>}
      {doc.review && (
        <details className="posting doc-review" key={`review-${doc.id}`}>
          <summary>AI review · text and layout checked</summary>
          <p>{doc.review.assessment}</p>
          <p>{doc.review.layout}</p>
        </details>
      )}
    </section>
  );
}

function ShortAnswer({ text }: { text: string }) {
  const [status, setStatus] = useState('');
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setStatus('Copied');
    } catch {
      setStatus('Select the answer above and copy it manually.');
    }
  }
  return (
    <div className="short-answer">
      <p>{text}</p>
      <button onClick={copy}><Copy size={14} /> Copy answer</button>
      <span className="small muted" role="status">{status}</span>
    </div>
  );
}

function Runs({ detail }: { detail: JobDetail }) {
  if (detail.runs.length === 0) return null;
  return (
    <section className="panel-section">
      <h3>Runs</h3>
      <div className="list">
        {detail.runs.map((run) => {
          const failed = run.steps.find((s) => s.status === 'failed');
          return (
            <Link key={run.id} className="list-row" to={`/activity/${run.id}`}>
              <div className="list-main">
                <StepChips steps={run.steps} score={detail.job.score} />
                {failed?.error && <span className="error small">{failed.error}</span>}
              </div>
              <RunStatusPill status={run.status} />
              <span className="muted small nowrap">{timeAgo(run.createdAt)}</span>
            </Link>
          );
        })}
      </div>
    </section>
  );
}

/** Whether the status column has something to say for this job. */
function hasStatus(job: JobSummary): boolean {
  if (['skipped', 'dismissed', 'archived', 'applied'].includes(job.status)) return true;
  if (sorting(job)) return true;
  return !!job.lastRunStatus && job.lastRunStatus !== 'done';
}
