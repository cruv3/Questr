import { Ban, Circle, CircleCheck, CircleMinus, CircleX, LoaderCircle } from 'lucide-react';
import type { JobSummary } from '../api/generated/JobSummary';
import type { RunStatus } from '../api/generated/RunStatus';
import type { StepView } from '../api/generated/StepView';
import { RUN_LABEL, STEP_LABEL } from '../lib/labels';

export function StepIcon({ step }: { step: StepView }) {
  switch (step.status) {
    case 'done':
      return <CircleCheck size={15} className="ok-text" />;
    case 'running':
      return <LoaderCircle size={15} className="spin accent-text" />;
    case 'failed':
      return <CircleX size={15} className="error" />;
    case 'cancelled':
      return <Ban size={15} className="muted" />;
    case 'skipped':
      return <CircleMinus size={15} className="muted" />;
    default:
      return <Circle size={15} className="muted" />;
  }
}

/** One chip per step: ✓ Score 84   ⟳ Cover letter   ○ CV */
export function StepChips({ steps, score }: { steps: StepView[]; score?: number | null }) {
  return (
    <div className="step-chips">
      {steps.map((step) => (
        <span
          key={step.id}
          className={`step-chip ${step.status}`}
          title={step.status === 'skipped' ? (step.activity ?? 'Skipped') : undefined}
        >
          <StepIcon step={step} />
          {STEP_LABEL[step.kind]}
          {step.kind === 'score' && step.status === 'done' && score != null && <strong>{score}</strong>}
        </span>
      ))}
    </div>
  );
}

export function RunStatusPill({ status }: { status: RunStatus }) {
  return <span className={`pill run-${status}`}>{RUN_LABEL[status]}</span>;
}

export function ScoreBadge({ job }: { job: Pick<JobSummary, 'score'> }) {
  if (job.score == null) return <span className="score empty">–</span>;
  const level = job.score >= 80 ? 'high' : job.score >= 60 ? 'mid' : 'low';
  return <span className={`score ${level}`}>{job.score}</span>;
}
