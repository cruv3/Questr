import { useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Briefcase, ExternalLink, MessageSquare, Plus, RotateCcw, Trash2, X } from 'lucide-react';
import { Link, useNavigate, useSearchParams } from 'react-router';
import { api, pdfUrl } from '../api/client';
import type { DocumentInfo } from '../api/generated/DocumentInfo';
import type { DocumentKind } from '../api/generated/DocumentKind';
import type { JobDetail } from '../api/generated/JobDetail';
import { EmptyState, PageHeader } from '../components/Page';
import { RunStatusPill, ScoreBadge, StepChips } from '../components/Pipeline';
import { timeAgo } from '../lib/format';
import { DOCUMENT_LABEL, jobTitle, shortUrl } from '../lib/labels';

export function JobsPage() {
  const jobs = useQuery({ queryKey: ['jobs'], queryFn: api.jobs });
  const [params, setParams] = useSearchParams();
  const selected = params.get('job') ? Number(params.get('job')) : null;
  const select = (id: number | null) => setParams(id === null ? {} : { job: String(id) });
  const [showSkipped, setShowSkipped] = useState(false);
  // Found by the search and not sorted yet, or sorted out: hidden by default.
  const waiting = jobs.data?.filter((j) => j.status === 'new' || j.status === 'triaging').length ?? 0;
  const skipped = jobs.data?.filter((j) => j.status === 'skipped').length ?? 0;
  const shown = jobs.data?.filter(
    (j) => !(j.status === 'new' || j.status === 'triaging') && (showSkipped || j.status !== 'skipped'),
  );

  return (
    <div className={selected !== null ? 'with-panel' : undefined}>
      <div className="panel-main">
        <PageHeader title="Jobs" description="Every job, scored against your profile." />
        <AddJob onAdded={select} />
        {jobs.isError && <p className="error">{jobs.error.message}</p>}
        {jobs.data?.length === 0 && (
          <EmptyState icon={Briefcase} title="No jobs yet">
            Paste the link of a job posting above, or set up the job search on the <Link to="/sources">Sources</Link>{' '}
            page. Questr reads each job, scores it against your profile, and writes a cover letter and a CV for the
            good ones.
          </EmptyState>
        )}
        {(waiting > 0 || skipped > 0) && (
          <p className="muted small list-note">
            {waiting > 0 && <>{waiting} found by the search wait to be sorted. </>}
            {skipped > 0 && (
              <button className="link" onClick={() => setShowSkipped(!showSkipped)}>
                {showSkipped ? 'Hide' : 'Show'} {skipped} sorted out
              </button>
            )}
          </p>
        )}
        {shown && shown.length > 0 && (
          <table className="table">
            <thead>
              <tr>
                <th>Position</th>
                <th>Score</th>
                <th>Pipeline</th>
                <th>Added</th>
              </tr>
            </thead>
            <tbody>
              {shown.map((job) => (
                <tr
                  key={job.id}
                  className={[job.id === selected ? 'selected' : '', job.status === 'skipped' ? 'dim' : ''].join(' ')}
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
                    {job.lastRunStatus ? (
                      <RunStatusPill status={job.lastRunStatus} />
                    ) : (
                      job.status === 'skipped' && <span className="pill">Sorted out</span>
                    )}
                  </td>
                  <td className="muted small nowrap">{timeAgo(job.createdAt)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>
      {selected !== null && <JobPanel jobId={selected} onClose={() => select(null)} />}
    </div>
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
  const detail = useQuery({ queryKey: ['job', jobId], queryFn: () => api.job(jobId) });
  const rerun = useMutation({
    mutationFn: () => api.rerunJob(jobId),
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
  const active = d?.runs.some((r) => r.status === 'running' || r.status === 'queued');

  return (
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
          <div className="panel-actions">
            <button onClick={() => rerun.mutate()} disabled={active || rerun.isPending}>
              <RotateCcw size={14} /> Run again
            </button>
            <button onClick={() => navigate(`/assistant?job=${jobId}`)} title="Talk about this job with the Assistant">
              <MessageSquare size={14} /> Ask the Assistant
            </button>
            <button
              className="quiet danger"
              disabled={active || remove.isPending}
              onClick={() => window.confirm('Delete this job with its documents and history?') && remove.mutate()}
            >
              <Trash2 size={14} /> Delete
            </button>
            {(rerun.error || remove.error) && <p className="error">{(rerun.error ?? remove.error)?.message}</p>}
          </div>
          <ScoreSection detail={d} />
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
  );
}

function ScoreSection({ detail }: { detail: JobDetail }) {
  const { job, pros, cons } = detail;
  if (job.score == null) return <p className="muted">Not scored yet.</p>;
  return (
    <section className="panel-section">
      <div className="score-line">
        <ScoreBadge job={job} />
        <span>{job.scoreSummary}</span>
      </div>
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
    </section>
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
              {DOCUMENT_LABEL[k]}
            </button>
          ))}
        </div>
        {versions.length > 1 && (
          <select value={doc.id} onChange={(e) => setVersion(Number(e.target.value))}>
            {versions.map((v) => (
              <option key={v.id} value={v.id}>
                Version {v.version} · {timeAgo(v.createdAt)}
              </option>
            ))}
          </select>
        )}
        <a className="button quiet" href={pdfUrl(doc.id)} target="_blank" rel="noreferrer">
          <ExternalLink size={14} /> Open
        </a>
      </div>
      <iframe className="pdf" src={`${pdfUrl(doc.id)}#view=FitH`} title={`${DOCUMENT_LABEL[doc.kind]} PDF`} />
    </section>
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
