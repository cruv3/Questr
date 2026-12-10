import { useState } from 'react';
import { useMutation, useQuery } from '@tanstack/react-query';
import { ChevronLeft, ExternalLink, FileText, RotateCcw, Square } from 'lucide-react';
import { Link, useParams } from 'react-router';
import { api, pdfUrl } from '../api/client';
import type { StepView } from '../api/generated/StepView';
import { RunStatusPill, StepIcon } from '../components/Pipeline';
import { SteerBox, Terminal } from '../components/Terminal';
import { formatDuration, formatTokens } from '../lib/format';
import { DOCUMENT_LABEL, STEP_LABEL, jobTitle } from '../lib/labels';
import { useNow } from '../lib/useNow';

/** One pipeline run: its steps, the live log of a step, and steering. */
export function WorkerPage() {
  const runId = Number(useParams().runId);
  const card = useQuery({ queryKey: ['run', runId], queryFn: () => api.run(runId) });
  const jobId = card.data?.job.id;
  const job = useQuery({
    queryKey: ['job', jobId],
    queryFn: () => api.job(jobId!),
    enabled: jobId !== undefined,
  });
  const [picked, setPicked] = useState<number | null>(null);
  const stop = useMutation({ mutationFn: () => api.stopRun(runId) });
  const retry = useMutation({ mutationFn: () => api.retryRun(runId) });

  if (card.isError) return <p className="error">{card.error.message}</p>;
  if (!card.data) return <p className="muted">Loading…</p>;
  const { run, job: summary } = card.data;
  const step = run.steps.find((s) => s.id === picked) ?? defaultStep(run.steps);
  const stepIds = new Set(run.steps.map((s) => s.id));
  const documents = (job.data?.documents ?? []).filter((d) => d.stepId !== null && stepIds.has(d.stepId));

  return (
    <>
      <Link to="/activity" className="back">
        <ChevronLeft size={16} /> Activity
      </Link>
      <header className="page-header">
        <div>
          <h1>{jobTitle(summary)}</h1>
          <p className="muted">
            Run {run.id} · <RunStatusPill status={run.status} />{' '}
            <a href={summary.url} target="_blank" rel="noreferrer" className="muted">
              posting <ExternalLink size={12} />
            </a>
          </p>
        </div>
        <div className="page-actions">
          <Link className="button quiet" to={`/jobs?job=${summary.id}`}>
            Open job
          </Link>
          {(run.status === 'running' || run.status === 'queued') && (
            <button className="danger" onClick={() => stop.mutate()} disabled={stop.isPending}>
              <Square size={13} /> Stop
            </button>
          )}
          {(run.status === 'failed' || run.status === 'cancelled') && (
            <button onClick={() => retry.mutate()} disabled={retry.isPending}>
              <RotateCcw size={14} /> Retry
            </button>
          )}
        </div>
      </header>

      <div className="step-tabs">
        {run.steps.map((s) => (
          <button key={s.id} className={s.id === step?.id ? 'selected' : ''} onClick={() => setPicked(s.id)}>
            <StepIcon step={s} /> {STEP_LABEL[s.kind]}
          </button>
        ))}
      </div>

      {step && <StepPanel step={step} />}

      {documents.length > 0 && (
        <section className="section">
          <h2>Documents of this run</h2>
          <div className="doc-links">
            {documents.map((d) => (
              <a key={d.id} className="button" href={pdfUrl(d.id, d.createdAt)} target="_blank" rel="noreferrer">
                <FileText size={14} /> {DOCUMENT_LABEL[d.kind]} v{d.version}
              </a>
            ))}
          </div>
        </section>
      )}
    </>
  );
}

function StepPanel({ step }: { step: StepView }) {
  const now = useNow();
  const elapsed = step.startedAt ? (step.finishedAt ?? now) - step.startedAt : null;
  const running = step.status === 'running';
  return (
    <section className="step-panel">
      <div className="step-meta muted small">
        {running && <span>Now: {step.activity ?? 'Starting'}</span>}
        {step.status === 'pending' && <span>Waiting for earlier steps.</span>}
        {elapsed !== null && <span>{formatDuration(elapsed)}</span>}
        {step.inputTokens > 0 && (
          <span title={`${step.cachedInputTokens} of the input tokens came from the cache`}>
            {formatTokens(step.inputTokens)} in · {formatTokens(step.outputTokens)} out
          </span>
        )}
      </div>
      {step.error && <p className="error">{step.error}</p>}
      <Terminal key={step.id} stepId={step.id} />
      <SteerBox key={`steer-${step.id}`} stepId={step.id} disabled={!running} />
    </section>
  );
}

/** The running step, else the failed one, else the last that started. */
function defaultStep(steps: StepView[]): StepView | undefined {
  return (
    steps.find((s) => s.status === 'running') ??
    steps.find((s) => s.status === 'failed') ??
    [...steps].reverse().find((s) => s.startedAt !== null) ??
    steps[0]
  );
}
