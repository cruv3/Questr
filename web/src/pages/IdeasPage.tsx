import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Check,
  ChevronDown,
  ChevronRight,
  CircleHelp,
  Lightbulb,
  LoaderCircle,
  MessageSquare,
  RefreshCw,
  Send,
  Sparkles,
  Undo2,
  Wand2,
  X,
} from 'lucide-react';
import { Link, useNavigate } from 'react-router';
import { api } from '../api/client';
import type { AreaGrade } from '../api/generated/AreaGrade';
import type { Idea } from '../api/generated/Idea';
import type { IdeaArea } from '../api/generated/IdeaArea';
import type { IdeasView } from '../api/generated/IdeasView';
import { EmptyState, PageHeader } from '../components/Page';
import { timeAgo } from '../lib/format';
import { AREA_LABEL, PRIORITY_LABEL } from '../lib/labels';

const AREAS: IdeaArea[] = ['cv', 'preferences', 'search', 'writing'];
const STATUS_LABEL: Record<string, string> = {
  applied: 'Applied',
  discussed: 'Discussed with the Assistant',
  dismissed: 'Dismissed',
  resolved: 'Done',
};

export function IdeasPage() {
  const queryClient = useQueryClient();
  const ideas = useQuery({ queryKey: ['ideas'], queryFn: api.ideas });
  const review = useMutation({
    mutationFn: api.reviewIdeas,
    onSuccess: (view) => queryClient.setQueryData(['ideas'], view),
  });
  const v = ideas.data;
  const reviewing = !!v?.task && (v.task.status === 'queued' || v.task.status === 'running');

  return (
    <>
      <PageHeader
        title="Ideas"
        description="Questr looks at your profile, your search and the jobs you rated now and then, and suggests what would make your applications stronger."
        actions={
          <>
            {v && v.ideas.some((i) => i.status === 'open') && (
              <Link className="button primary" to="/ideas/improve">
                <Sparkles size={15} /> Go through them
              </Link>
            )}
            <button onClick={() => review.mutate()} disabled={!v || reviewing || review.isPending}>
              {reviewing ? <LoaderCircle size={15} className="spin" /> : <RefreshCw size={15} />}
              {reviewing ? 'Reviewing…' : 'Review now'}
            </button>
          </>
        }
      />
      {ideas.isError && <p className="error">{ideas.error.message}</p>}
      {review.isError && <p className="error">{review.error.message}</p>}
      {v && <Ideas view={v} reviewing={reviewing} />}
    </>
  );
}

function Ideas({ view, reviewing }: { view: IdeasView; reviewing: boolean }) {
  const open = view.ideas.filter((i) => i.status === 'open');
  const closed = view.ideas.filter((i) => i.status !== 'open');
  const task = view.task;
  const [filter, setFilter] = useState<IdeaArea | null>(null);
  // One idea open at a time; the most important one to start with.
  const [expanded, setExpanded] = useState<number | null>(open[0]?.id ?? null);
  const shown = filter ? open.filter((i) => i.area === filter) : open;

  return (
    <div className="ideas">
      {view.paused && reviewing && (
        <div className="paused-banner">Questr is paused. The review starts when you resume it on the Activity page.</div>
      )}
      {reviewing && !view.paused && (
        <p className="muted ideas-progress">
          <LoaderCircle size={14} className="spin" /> {task?.activity ?? 'Reviewing your profile'}…
        </p>
      )}
      {task?.status === 'failed' && !reviewing && <p className="error">The last review failed: {task.error}</p>}

      {view.reviewedAt === null ? (
        !reviewing && (
          <EmptyState icon={Lightbulb} title="No ideas yet">
            Questr reviews your profile on its own after the setup, and again when something changes. Click
            “Review now” to start one.
          </EmptyState>
        )
      ) : (
        <ReviewSummary view={view} open={open} filter={filter} onFilter={setFilter} />
      )}

      {shown.length > 0 && (
        <section className="idea-list">
          {shown.map((idea) => (
            <IdeaRow
              key={idea.id}
              idea={idea}
              expanded={expanded === idea.id}
              onToggle={() => setExpanded(expanded === idea.id ? null : idea.id)}
            />
          ))}
        </section>
      )}
      {view.reviewedAt !== null && open.length === 0 && !reviewing && (
        <p className="muted">No open ideas. Questr looks again when your profile or your ratings change.</p>
      )}

      {closed.length > 0 && <ClosedIdeas ideas={closed} />}
    </div>
  );
}

/** The latest review in one band: its summary, and the four areas as filters. */
function ReviewSummary({
  view,
  open,
  filter,
  onFilter,
}: {
  view: IdeasView;
  open: Idea[];
  filter: IdeaArea | null;
  onFilter: (area: IdeaArea | null) => void;
}) {
  const grades = new Map<IdeaArea, AreaGrade>(view.areas.map((g) => [g.area, g]));
  return (
    <section className="card review-band">
      <div className="review-band-text">
        {view.summary && <p>{view.summary}</p>}
        {view.reviewedAt !== null && <span className="muted small nowrap">Reviewed {timeAgo(view.reviewedAt)}</span>}
      </div>
      <div className="area-filters">
        <button className={`area-filter ${filter === null ? 'active' : ''}`} onClick={() => onFilter(null)}>
          All <span className="muted">{open.length}</span>
        </button>
        {AREAS.map((area) => {
          const g = grades.get(area);
          const count = open.filter((i) => i.area === area).length;
          return (
            <button
              key={area}
              className={`area-filter ${filter === area ? 'active' : ''}`}
              onClick={() => onFilter(filter === area ? null : area)}
              title={g?.summary}
            >
              {AREA_LABEL[area]}
              <Grade value={g?.grade ?? 0} />
              {count > 0 && <span className="muted">{count}</span>}
            </button>
          );
        })}
      </div>
    </section>
  );
}

function Grade({ value }: { value: number }) {
  return (
    <span className="grade" aria-label={`${value} of 5`}>
      {[1, 2, 3, 4, 5].map((n) => (
        <span key={n} className={n <= value ? 'on' : ''} />
      ))}
    </span>
  );
}

/** One idea: a line when folded; the reason, the change and the question when open. */
function IdeaRow({ idea, expanded, onToggle }: { idea: Idea; expanded: boolean; onToggle: () => void }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const [answer, setAnswer] = useState('');
  const update = (view: IdeasView) => queryClient.setQueryData(['ideas'], view);
  const apply = useMutation({ mutationFn: () => api.applyIdea(idea.id), onSuccess: update });
  const dismiss = useMutation({ mutationFn: () => api.dismissIdea(idea.id), onSuccess: update });
  const discuss = useMutation({
    mutationFn: () => api.discussIdea(idea.id, answer),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['ideas'] });
      queryClient.invalidateQueries({ queryKey: ['assistant'] });
      navigate('/assistant');
    },
  });
  const busy = apply.isPending || dismiss.isPending || discuss.isPending;
  const error = apply.error ?? dismiss.error ?? discuss.error;
  const applyLabel = idea.action?.type === 'addSearchTerms' ? 'Add to search' : 'Apply';

  return (
    <article className={`idea-row priority-${idea.priority} ${expanded ? 'expanded' : ''}`}>
      <div className="idea-line">
        <button className="idea-toggle" onClick={onToggle} aria-expanded={expanded}>
          {expanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
          <span className={`idea-dot priority-${idea.priority}`} title={PRIORITY_LABEL[idea.priority]} />
          <span className="idea-title">{idea.title}</span>
          <span className="idea-kind muted" title={idea.action ? 'Questr can make this change' : 'Questr needs your answer'}>
            {idea.action ? <Wand2 size={14} /> : <CircleHelp size={14} />}
          </span>
          <span className="pill">{AREA_LABEL[idea.area]}</span>
        </button>
        {!expanded && idea.action && (
          <button className="primary small-button" onClick={() => apply.mutate()} disabled={busy}>
            <Check size={14} /> {applyLabel}
          </button>
        )}
      </div>

      {expanded && (
        <div className="idea-body">
          <p className="muted">{idea.reason}</p>

          {idea.action?.type === 'edit' && (
            <div className="idea-change">
              {idea.action.find && <div className="idea-before">{idea.action.find}</div>}
              <div className="idea-after">{idea.action.replace}</div>
            </div>
          )}
          {idea.action?.type === 'addSearchTerms' && (
            <div className="idea-terms">
              {idea.action.terms.map((t) => (
                <span key={t} className="pill idea-term">
                  + {t}
                </span>
              ))}
            </div>
          )}

          {idea.question && (
            <div className="idea-question">
              <strong>{idea.question}</strong>
              <textarea
                rows={2}
                placeholder="Your answer… the Assistant puts it into your profile."
                value={answer}
                onChange={(e) => setAnswer(e.target.value)}
                disabled={busy}
              />
            </div>
          )}

          {error && <p className="error small">{error.message}</p>}
          <div className="card-actions">
            {idea.action && (
              <button className="primary" onClick={() => apply.mutate()} disabled={busy}>
                <Check size={15} /> {applyLabel}
              </button>
            )}
            {idea.question ? (
              <button
                className={idea.action ? '' : 'primary'}
                onClick={() => discuss.mutate()}
                disabled={busy || !answer.trim()}
              >
                <Send size={15} /> Send to the Assistant
              </button>
            ) : (
              <button onClick={() => discuss.mutate()} disabled={busy}>
                <MessageSquare size={15} /> Discuss
              </button>
            )}
            <button className="quiet" onClick={() => dismiss.mutate()} disabled={busy}>
              <X size={15} /> Not for me
            </button>
          </div>
        </div>
      )}
      {!expanded && error && <p className="error small idea-line-error">{error.message}</p>}
    </article>
  );
}

function ClosedIdeas({ ideas }: { ideas: Idea[] }) {
  const queryClient = useQueryClient();
  const [show, setShow] = useState(false);
  const undo = useMutation({
    mutationFn: (id: number) => api.undoIdea(id),
    onSuccess: (view) => queryClient.setQueryData(['ideas'], view),
  });
  return (
    <section className="closed-ideas">
      <button className="link" onClick={() => setShow(!show)}>
        {show ? 'Hide' : 'Show'} recent ({ideas.length})
      </button>
      {undo.isError && <p className="error small">{undo.error.message}</p>}
      {show && (
        <div className="list">
          {ideas.map((idea) => (
            <div key={idea.id} className="list-row closed-idea">
              <div className="list-main">
                <span>{idea.title}</span>
                <span className="muted small">
                  {STATUS_LABEL[idea.status] ?? idea.status}
                  {idea.resolvedAt !== null && ` · ${timeAgo(idea.resolvedAt)}`}
                </span>
              </div>
              {idea.canUndo && (
                <button className="quiet" onClick={() => undo.mutate(idea.id)} disabled={undo.isPending}>
                  <Undo2 size={14} /> Undo
                </button>
              )}
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
