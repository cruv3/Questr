import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ArrowRight,
  Check,
  CircleCheck,
  CircleHelp,
  LoaderCircle,
  MessageSquare,
  RefreshCw,
  Send,
  SkipForward,
  Sparkles,
  Undo2,
  Wand2,
  X,
} from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { Idea } from '../api/generated/Idea';
import type { IdeasView } from '../api/generated/IdeasView';
import { EmptyState, PageHeader } from '../components/Page';
import { AREA_LABEL, PRIORITY_LABEL } from '../lib/labels';

type Outcome = 'applied' | 'answered' | 'skipped' | 'dismissed';

const OUTCOME_LABEL: Record<Outcome, string> = {
  applied: 'Applied',
  answered: 'Answered',
  skipped: 'Skipped',
  dismissed: 'Not for me',
};

/** The improvement wizard: the open ideas one at a time, most important first. */
export function ImprovePage() {
  const queryClient = useQueryClient();
  const ideas = useQuery({ queryKey: ['ideas'], queryFn: api.ideas });
  const review = useMutation({
    mutationFn: api.reviewIdeas,
    onSuccess: (view) => queryClient.setQueryData(['ideas'], view),
  });
  // The ideas to go through, fixed when the wizard starts.
  const [steps, setSteps] = useState<Idea[] | null>(null);
  const [index, setIndex] = useState(0);
  const [outcomes, setOutcomes] = useState<Record<number, Outcome>>({});
  // All answers go to one chat with the Assistant.
  const [chatId, setChatId] = useState<number | null>(null);

  const v = ideas.data;
  const reviewing = !!v?.task && (v.task.status === 'queued' || v.task.status === 'running');
  const open = v?.ideas.filter((i) => i.status === 'open') ?? [];

  // Start as soon as there are open ideas and no review runs.
  if (steps === null && v && !reviewing && open.length > 0) {
    setSteps(open);
    setIndex(0);
  }

  const next = (idea: Idea, outcome: Outcome) => {
    setOutcomes((o) => ({ ...o, [idea.id]: outcome }));
    setIndex((i) => i + 1);
  };
  const restart = () => {
    setSteps(null);
    setOutcomes({});
    setIndex(0);
  };

  const idea = steps?.[index];
  const finished = steps !== null && index >= steps.length;

  return (
    <>
      <PageHeader
        title="Improve with the Assistant"
        description="Questr's ideas for your profile and your search, one at a time. Apply a change, answer a question, or skip it."
        actions={
          <Link className="button" to="/ideas">
            All ideas
          </Link>
        }
      />
      {ideas.isError && <p className="error">{ideas.error.message}</p>}
      {review.isError && <p className="error">{review.error.message}</p>}

      {v && steps === null && (
        <div className="improve">
          {reviewing ? (
            <section className="card improve-card improve-waiting">
              <LoaderCircle size={22} className="spin" />
              <div>
                <strong>Questr is looking at your profile</strong>
                <p className="muted">{v.task?.activity ?? 'Reviewing'}… This takes a few minutes. The ideas show up here.</p>
                {v.paused && <p className="muted small">Questr is paused. Resume it on the Activity page first.</p>}
              </div>
            </section>
          ) : (
            <>
              <EmptyState icon={Sparkles} title={v.reviewedAt === null ? 'No ideas yet' : 'Nothing open right now'}>
                {v.reviewedAt === null
                  ? 'Let Questr review your profile, your search and the jobs you rated. It suggests what would make your applications stronger.'
                  : 'Every idea is done. Questr can look again, for example after you changed your profile.'}
              </EmptyState>
              <div className="improve-actions centered">
                <button className="primary" onClick={() => review.mutate()} disabled={review.isPending}>
                  <RefreshCw size={15} /> Review now
                </button>
              </div>
            </>
          )}
        </div>
      )}

      {steps !== null && idea && (
        <div className="improve">
          <Progress steps={steps} index={index} outcomes={outcomes} />
          <Step key={idea.id} idea={idea} chatId={chatId} onChat={setChatId} onNext={(o) => next(idea, o)} />
        </div>
      )}

      {finished && steps && (
        <div className="improve">
          <Progress steps={steps} index={index} outcomes={outcomes} />
          <Summary steps={steps} outcomes={outcomes} chatId={chatId} onRestart={restart} />
        </div>
      )}
    </>
  );
}

function Progress({ steps, index, outcomes }: { steps: Idea[]; index: number; outcomes: Record<number, Outcome> }) {
  return (
    <div className="improve-progress" aria-label={`Idea ${Math.min(index + 1, steps.length)} of ${steps.length}`}>
      <span className="muted small nowrap">
        {index < steps.length ? `Idea ${index + 1} of ${steps.length}` : 'Done'}
      </span>
      <div className="improve-bar">
        {steps.map((s, i) => (
          <span
            key={s.id}
            className={[i === index ? 'current' : '', outcomes[s.id] ?? ''].join(' ')}
            title={outcomes[s.id] ? `${s.title}: ${OUTCOME_LABEL[outcomes[s.id]]}` : s.title}
          />
        ))}
      </div>
    </div>
  );
}

/** One idea: why, the change Questr can make, the question it has. */
function Step({
  idea,
  chatId,
  onChat,
  onNext,
}: {
  idea: Idea;
  chatId: number | null;
  onChat: (id: number) => void;
  onNext: (outcome: Outcome) => void;
}) {
  const queryClient = useQueryClient();
  const [answer, setAnswer] = useState('');
  const update = (view: IdeasView) => queryClient.setQueryData(['ideas'], view);
  const apply = useMutation({
    mutationFn: () => api.applyIdea(idea.id),
    onSuccess: (view) => {
      update(view);
      onNext('applied');
    },
  });
  const dismiss = useMutation({
    mutationFn: () => api.dismissIdea(idea.id),
    onSuccess: (view) => {
      update(view);
      onNext('dismissed');
    },
  });
  const send = useMutation({
    mutationFn: () => api.discussIdea(idea.id, answer.trim(), chatId ?? undefined),
    onSuccess: (res) => {
      onChat(res.chatId);
      queryClient.invalidateQueries({ queryKey: ['ideas'] });
      onNext('answered');
    },
  });
  const busy = apply.isPending || dismiss.isPending || send.isPending;
  const error = apply.error ?? dismiss.error ?? send.error;
  const applyLabel = idea.action?.type === 'addSearchTerms' ? 'Add to search' : 'Apply';

  return (
    <article className={`card improve-card priority-${idea.priority}`}>
      <div className="improve-meta">
        <span className={`idea-dot priority-${idea.priority}`} />
        <span className="muted small">{PRIORITY_LABEL[idea.priority]}</span>
        <span className="pill">{AREA_LABEL[idea.area]}</span>
        <span className="muted small improve-kind">
          {idea.action ? (
            <>
              <Wand2 size={13} /> Questr can make this change
            </>
          ) : (
            <>
              <CircleHelp size={13} /> Questr needs your answer
            </>
          )}
        </span>
      </div>
      <h2>{idea.title}</h2>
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
            rows={3}
            autoFocus={!idea.action}
            placeholder="Your answer… the Assistant puts it into your profile."
            value={answer}
            onChange={(e) => setAnswer(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && answer.trim() && !busy) send.mutate();
            }}
            disabled={busy}
          />
        </div>
      )}

      {error && <p className="error small">{error.message}</p>}
      <div className="improve-actions">
        {idea.action && (
          <button className="primary" onClick={() => apply.mutate()} disabled={busy}>
            {apply.isPending ? <LoaderCircle size={15} className="spin" /> : <Check size={15} />} {applyLabel}
          </button>
        )}
        {idea.question && (
          <button
            className={idea.action ? '' : 'primary'}
            onClick={() => send.mutate()}
            disabled={busy || !answer.trim()}
            title="Ctrl+Enter"
          >
            {send.isPending ? <LoaderCircle size={15} className="spin" /> : <Send size={15} />} Send answer
          </button>
        )}
        <span className="spacer" />
        <button className="quiet" onClick={() => onNext('skipped')} disabled={busy} title="Keep it for later">
          <SkipForward size={15} /> Skip
        </button>
        <button className="quiet" onClick={() => dismiss.mutate()} disabled={busy}>
          <X size={15} /> Not for me
        </button>
      </div>
    </article>
  );
}

/** What was done, and what the Assistant made of the answers. */
function Summary({
  steps,
  outcomes,
  chatId,
  onRestart,
}: {
  steps: Idea[];
  outcomes: Record<number, Outcome>;
  chatId: number | null;
  onRestart: () => void;
}) {
  const queryClient = useQueryClient();
  const chat = useQuery({
    queryKey: ['chat', chatId],
    queryFn: () => api.chat(chatId!),
    enabled: chatId !== null,
  });
  const changes = chat.data?.entries.filter((e) => e.kind === 'change') ?? [];
  const undo = useMutation({
    mutationFn: (changeId: number) => api.undoChange(changeId),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['chat', chatId] }),
  });
  const skipped = steps.filter((s) => outcomes[s.id] === 'skipped').length;

  return (
    <section className="card improve-card">
      <div className="improve-done">
        <CircleCheck size={22} />
        <h2>All ideas gone through</h2>
      </div>
      <ul className="improve-results">
        {steps.map((s) => (
          <li key={s.id}>
            <span className={`pill improve-${outcomes[s.id] ?? 'skipped'}`}>{OUTCOME_LABEL[outcomes[s.id] ?? 'skipped']}</span>
            <span>{s.title}</span>
          </li>
        ))}
      </ul>

      {chatId !== null && (
        <div className="improve-chat">
          {chat.data?.busy ? (
            <p className="muted">
              <LoaderCircle size={14} className="spin" /> The Assistant is putting your answers into your profile…
            </p>
          ) : (
            changes.length === 0 && <p className="muted">The Assistant has read your answers.</p>
          )}
          {changes.map((c) => (
            <div key={c.id} className={`chat-change ${c.change?.undone ? 'undone' : ''}`}>
              <div className="chat-change-head">
                <span className="chat-change-label">Profile changed</span>
                <span className="chat-change-summary">{c.text}</span>
                {c.change &&
                  (c.change.undone ? (
                    <span className="pill">Undone</span>
                  ) : (
                    <button className="quiet" onClick={() => undo.mutate(c.change!.id)} disabled={undo.isPending}>
                      <Undo2 size={14} /> Undo
                    </button>
                  ))}
              </div>
            </div>
          ))}
          {undo.isError && <p className="error small">{undo.error.message}</p>}
        </div>
      )}

      <div className="improve-actions">
        {chatId !== null && (
          <Link className="button" to="/assistant">
            <MessageSquare size={15} /> Open the chat
          </Link>
        )}
        {skipped > 0 && (
          <button onClick={onRestart}>
            <ArrowRight size={15} /> Go through the skipped ones
          </button>
        )}
        <span className="spacer" />
        <Link className="button primary" to="/ideas">
          Done
        </Link>
      </div>
    </section>
  );
}
