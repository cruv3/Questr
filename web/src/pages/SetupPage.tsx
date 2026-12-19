import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type DragEvent,
  type FormEvent,
  type PointerEvent,
  type ReactNode,
} from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  ArrowLeft,
  ArrowRight,
  Check,
  CircleHelp,
  ExternalLink,
  FileText,
  Heart,
  LoaderCircle,
  MessageSquare,
  Minus,
  Play,
  Plus,
  RotateCcw,
  Search,
  Sparkles,
  ThumbsDown,
  Upload,
  Wand2,
  X,
} from 'lucide-react';
import { Link, Navigate, useNavigate } from 'react-router';
import { api, pageUrl, pdfUrl } from '../api/client';
import type { ChatView } from '../api/generated/ChatView';
import type { DocumentKind } from '../api/generated/DocumentKind';
import type { JobDetail } from '../api/generated/JobDetail';
import type { JobRating } from '../api/generated/JobRating';
import type { JobRule } from '../api/generated/JobRule';
import type { JobSummary } from '../api/generated/JobSummary';
import type { SetupStep } from '../api/generated/SetupStep';
import type { SetupView } from '../api/generated/SetupView';
import type { SwipeCard } from '../api/generated/SwipeCard';
import { CodexSignIn } from '../components/CodexSignIn';
import { PageHeader } from '../components/Page';
import { ScoreBadge } from '../components/Pipeline';
import { DISLIKE_REASONS, DOCUMENT_LABEL, jobTitle } from '../lib/labels';
import { Chat } from './AssistantPage';
import { PlanEditor } from './SourcesPage';

/** The start page: the setup until it is finished, then the activity. */
export function HomeRedirect() {
  const setup = useQuery({ queryKey: ['setup'], queryFn: api.setup });
  if (setup.isPending) return null;
  return <Navigate to={setup.data && !setup.data.finished ? '/setup' : '/activity'} replace />;
}

const STEPS: { key: SetupStep; label: string }[] = [
  { key: 'profile', label: 'Profile & search' },
  { key: 'jobs', label: 'Rate jobs' },
  { key: 'documents', label: 'CV & letter' },
  { key: 'done', label: 'Done' },
];

export function SetupPage() {
  const queryClient = useQueryClient();
  const setup = useQuery({ queryKey: ['setup'], queryFn: api.setup });
  const [chatOpen, setChatOpen] = useState(true);
  const patch = useMutation({
    mutationFn: api.patchSetup,
    onSuccess: (view) => queryClient.setQueryData(['setup'], view),
  });
  const v = setup.data;
  const status = useQuery({ queryKey: ['status'], queryFn: api.status, refetchInterval: 5000 });
  const signedOut = status.data !== undefined && !status.data.codexLoggedIn;
  const chat = useQuery({
    queryKey: ['chat', v?.chatId],
    queryFn: () => api.chat(v!.chatId),
    enabled: v !== undefined,
  });

  const go = (step: SetupStep) => {
    patch.mutate({ step });
    window.scrollTo({ top: 0 });
  };

  return (
    <div className={`setup-page ${chatOpen && !signedOut ? 'with-chat' : ''}`}>
      <div className="setup-main">
        <PageHeader
          title="Setup"
          description="Teach Questr what you want, one step at a time. You can come back and change anything later."
          actions={
            !signedOut && (
              <button className="quiet" onClick={() => setChatOpen(!chatOpen)}>
                <MessageSquare size={15} /> {chatOpen ? 'Hide chat' : 'Ask Questr'}
              </button>
            )
          }
        />
        {setup.isError && <p className="error">{setup.error.message}</p>}
        {patch.isError && <p className="error">{patch.error.message}</p>}
        {v && signedOut && (
          <>
            <Stepper view={v} onSelect={go} />
            <CodexSignIn />
          </>
        )}
        {v && !signedOut && (
          <>
            <Stepper view={v} onSelect={go} />
            <WorkingBanner chat={chat.data} />
            {v.paused && v.step !== 'done' && <PausedBanner />}
            {v.step === 'profile' && <ProfileStep view={v} chat={chat.data} onNext={() => go('jobs')} />}
            {v.step === 'jobs' && (
              <JobsStep view={v} chat={chat.data} onBack={() => go('profile')} onNext={() => go('documents')} />
            )}
            {v.step === 'documents' && <DocumentsStep view={v} onBack={() => go('jobs')} onNext={() => go('done')} />}
            {v.step === 'done' && <DoneStep view={v} onBack={() => go('documents')} onFirst={() => go('profile')} />}
          </>
        )}
      </div>
      {chatOpen && v && !signedOut && (
        <aside className="setup-chat">
          <div className="setup-chat-head">
            <strong>Ask Questr</strong>
            <button className="quiet icon" onClick={() => setChatOpen(false)} title="Hide">
              <X size={15} />
            </button>
          </div>
          {chat.data && (
            <Chat
              key={chat.data.id}
              view={chat.data}
              placeholder="Ask or tell Questr something…"
              welcome={
                <p className="muted small setup-chat-welcome">
                  Questr works here while you go through the steps. Results show up on the left. Ask anything, or tell
                  it what you want in your own words.
                </p>
              }
            />
          )}
        </aside>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- frame

function stepDone(view: SetupView, step: SetupStep): boolean {
  switch (step) {
    case 'profile':
      return view.missing.length === 0;
    case 'jobs':
      return view.rules.length > 0;
    case 'documents':
      return view.cvApproved && view.letterApproved;
    case 'done':
      return view.finished;
  }
}

function Stepper({ view, onSelect }: { view: SetupView; onSelect: (step: SetupStep) => void }) {
  return (
    <ol className="stepper">
      {STEPS.map((s, i) => {
        const current = s.key === view.step;
        const done = !current && stepDone(view, s.key);
        return (
          <li key={s.key} className={[current && 'current', done && 'done'].filter(Boolean).join(' ')}>
            <button className="quiet" onClick={() => onSelect(s.key)}>
              <span className="stepper-dot">{done ? <Check size={13} /> : i + 1}</span>
              {s.label}
            </button>
          </li>
        );
      })}
    </ol>
  );
}

/** What the agent beside the page is doing. */
function WorkingBanner({ chat }: { chat?: ChatView }) {
  if (!chat?.busy) return null;
  return (
    <div className="setup-banner working" role="status" aria-live="polite">
      <LoaderCircle size={15} className="spin" />
      <span>Questr is working{chat.activity ? `: ${chat.activity}` : ''}…</span>
    </div>
  );
}

function PausedBanner() {
  const queryClient = useQueryClient();
  const resume = useMutation({
    mutationFn: api.resume,
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['setup'] });
      queryClient.invalidateQueries({ queryKey: ['activity'] });
    },
  });
  return (
    <div className="setup-banner">
      <span>Questr is paused: no searches, no scoring and no documents until you resume.</span>
      <button className="quiet" onClick={() => resume.mutate()} disabled={resume.isPending}>
        <Play size={14} /> Resume
      </button>
      {resume.isError && <span className="error small">{resume.error.message}</span>}
    </div>
  );
}

function StepNav({
  onBack,
  onNext,
  nextLabel,
  hint,
}: {
  onBack?: () => void;
  onNext?: () => void;
  nextLabel: string;
  hint?: ReactNode;
}) {
  return (
    <div className="step-nav">
      {onBack ? (
        <button className="quiet" onClick={onBack}>
          <ArrowLeft size={14} /> Back
        </button>
      ) : (
        <span />
      )}
      <span className="muted small">{hint}</span>
      {onNext && (
        <button className="primary" onClick={onNext}>
          {nextLabel} <ArrowRight size={14} />
        </button>
      )}
    </div>
  );
}

// ---------------------------------------------------------------- 1. profile and search

function ProfileStep({ view, chat, onNext }: { view: SetupView; chat?: ChatView; onNext: () => void }) {
  const profile = useQuery({ queryKey: ['profile'], queryFn: api.profile });
  const sources = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const p = profile.data;
  const hasCv = !!p?.masterCv.trim();
  const hasPlan = (sources.data?.plan.terms.length ?? 0) > 0;

  return (
    <div className="setup-step">
      <section className="card">
        <div className="card-head">
          <div>
            <h2>Your CV</h2>
            <p className="muted">
              Questr writes every application from it, so it should have all your jobs and skills.
            </p>
          </div>
          {hasCv && (
            <Link className="button quiet" to="/profile">
              View and edit
            </Link>
          )}
        </div>
        {p && hasCv && <CvSummary name={p.name} contact={[p.email, p.phone, p.address]} cv={p.masterCv} />}
        <CvUpload chatId={view.chatId} busy={!!chat?.busy} replace={hasCv} />
      </section>

      <Preferences key={view.preferences} text={view.preferences} />

      {sources.data && (
        <>
          {!hasPlan && <BuildSearch busy={!!chat?.busy} disabled={!hasCv && !view.preferences.trim()} />}
          <PlanEditor key={JSON.stringify(sources.data.plan)} view={sources.data} compact />
          <SourceToggles />
        </>
      )}

      <StepNav
        onNext={onNext}
        nextLabel="Next: rate jobs"
        hint={
          !hasCv
            ? 'Add your CV first: everything else builds on it.'
            : !hasPlan
              ? 'Set up the search to find jobs.'
              : view.missing.includes('source')
                ? 'Turn on at least one job site.'
                : undefined
        }
      />
    </div>
  );
}

function CvSummary({ name, contact, cv }: { name: string; contact: string[]; cv: string }) {
  // Jobs and degrees are usually third-level headings; sections second.
  const lines = cv.split('\n');
  const entries = lines.filter((l) => /^###\s/.test(l));
  const headings = (entries.length > 0 ? entries : lines.filter((l) => /^##\s/.test(l)))
    .map((l) => l.replace(/^#+\s*/, '').trim())
    .slice(0, 8);
  const words = cv.split(/\s+/).filter(Boolean).length;
  return (
    <div className="cv-summary">
      <div>
        <strong>{name || 'No name yet'}</strong>
        <div className="muted small">{contact.filter((c) => c.trim()).join(' · ') || 'No contact details yet'}</div>
      </div>
      <div className="cv-chips">
        {headings.map((h) => (
          <span key={h} className="pill">
            {h}
          </span>
        ))}
        <span className="muted small">{words} words</span>
      </div>
    </div>
  );
}

const ACCEPT = '.pdf,.txt,.md,application/pdf,text/plain,text/markdown';

function CvUpload({ chatId, busy, replace }: { chatId: number; busy: boolean; replace: boolean }) {
  const queryClient = useQueryClient();
  const input = useRef<HTMLInputElement>(null);
  const [over, setOver] = useState(false);
  const send = useMutation({
    mutationFn: (file: File) =>
      api.sendMessage(chatId, { text: replace ? 'Here is my new CV.' : 'Here is my CV.', file }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['chat', chatId] }),
  });
  const onDrop = (e: DragEvent) => {
    e.preventDefault();
    setOver(false);
    const file = e.dataTransfer.files[0];
    if (file) send.mutate(file);
  };
  const reading = send.isPending || (send.isSuccess && busy);

  return (
    <>
      <div
        className={`dropzone ${over ? 'over' : ''} ${replace ? 'small' : ''}`}
        onDragOver={(e) => {
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={onDrop}
        onClick={() => !reading && input.current?.click()}
        role="button"
        tabIndex={0}
      >
        {reading ? (
          <>
            <LoaderCircle size={18} className="spin" /> Questr is reading your CV…
          </>
        ) : (
          <>
            <Upload size={replace ? 15 : 22} />
            {replace
              ? 'Replace with a newer CV (PDF or text)'
              : 'Drop your CV here, or click to choose a file (PDF or text)'}
          </>
        )}
        <input
          ref={input}
          type="file"
          accept={ACCEPT}
          hidden
          onChange={(e) => {
            const file = e.target.files?.[0];
            if (file) send.mutate(file);
            e.target.value = '';
          }}
        />
      </div>
      {!replace && (
        <p className="muted small">No CV at hand? Tell Questr about your work in the chat on the right instead.</p>
      )}
      {send.isError && <p className="error small">{send.error.message}</p>}
    </>
  );
}

function Preferences({ text }: { text: string }) {
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState(text);
  const save = useMutation({
    mutationFn: () => api.patchSetup({ preferences: draft }),
    onSuccess: (view) => {
      queryClient.setQueryData(['setup'], view);
      queryClient.invalidateQueries({ queryKey: ['profile'] });
    },
  });
  return (
    <section className="card">
      <h2>What you look for</h2>
      <p className="muted">
        In your own words: roles, places, remote, salary, and what you never want. Scoring reads this.
      </p>
      <textarea
        className="setup-textarea"
        rows={5}
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        placeholder="Backend or fullstack roles with React and C#. Around Amberg or remote. At least €60,000. No temp agencies, no shift work."
      />
      {save.isError && <p className="error small">{save.error.message}</p>}
      {draft !== text && (
        <div className="save-bar">
          <button className="quiet" onClick={() => setDraft(text)}>
            Discard
          </button>
          <button className="primary" onClick={() => save.mutate()} disabled={save.isPending}>
            Save
          </button>
        </div>
      )}
    </section>
  );
}

function BuildSearch({ busy, disabled }: { busy: boolean; disabled: boolean }) {
  const build = useMutation({ mutationFn: api.buildSearch });
  return (
    <div className="setup-callout">
      <Wand2 size={16} />
      <span>No search yet. Questr can build it from your profile, then you adjust it below.</span>
      <button className="primary" onClick={() => build.mutate()} disabled={disabled || busy || build.isPending}>
        {busy && build.isSuccess ? <LoaderCircle size={14} className="spin" /> : <Sparkles size={14} />} Build from my
        profile
      </button>
      {build.isError && <span className="error small">{build.error.message}</span>}
    </div>
  );
}

function SourceToggles() {
  const queryClient = useQueryClient();
  const sources = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: number; enabled: boolean }) => api.updateSource(id, { enabled }),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['sources'] });
      queryClient.invalidateQueries({ queryKey: ['setup'] });
    },
  });
  const add = useMutation({
    mutationFn: (preset: string) => api.addSource({ preset }),
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['sources'] });
      queryClient.invalidateQueries({ queryKey: ['setup'] });
    },
  });
  const list = sources.data?.sources ?? [];
  const anyOn = list.some((s) => s.enabled && s.kind !== 'email');
  // The first known sites are the ones that work without a login or tokens.
  const suggested = (sources.data?.presets ?? []).slice(0, anyOn ? 0 : 4);
  return (
    <section className={`card ${anyOn ? '' : 'needs'}`}>
      <div className="card-head">
        <div>
          <h2>Where to search</h2>
          <p className="muted">
            {anyOn
              ? 'Turn off a site that brings you nothing useful. Its jobs stay.'
              : 'Questr needs at least one job site. Add one or more with a click:'}
          </p>
        </div>
        <Link className="button quiet" to="/sources">
          {anyOn ? 'Add a site' : 'More sites'}
        </Link>
      </div>
      {suggested.length > 0 && (
        <div className="presets">
          {suggested.map((p) => (
            <div className="preset" key={p.key}>
              <div className="list-main">
                <strong>{p.name}</strong>
                <span className="muted small">{p.description}</span>
              </div>
              <button className="primary" disabled={add.isPending} onClick={() => add.mutate(p.key)}>
                <Plus size={14} /> Add
              </button>
            </div>
          ))}
        </div>
      )}
      {add.isError && <p className="error small">{add.error.message}</p>}
      <div className="site-rows">
        {list.map((s) => (
          <div key={s.id} className={`site-row ${s.enabled ? '' : 'off'}`}>
            <span className="site-name">{s.name}</span>
            <span className="muted small">
              {s.status !== 'active' ? s.status : `${s.jobs} job${s.jobs === 1 ? '' : 's'} found`}
            </span>
            <button
              className="source-toggle"
              role="switch"
              aria-checked={s.enabled}
              aria-label={`Search ${s.name}`}
              title={s.enabled ? 'On: click to turn off' : 'Off: click to turn on'}
              disabled={toggle.isPending}
              onClick={() => toggle.mutate({ id: s.id, enabled: !s.enabled })}
            >
              <span />
            </button>
          </div>
        ))}
      </div>
      {toggle.isError && <p className="error small">{toggle.error.message}</p>}
    </section>
  );
}

// ---------------------------------------------------------------- 2. rate jobs

const LIKE_REASONS = ['Great role', 'Good tech', 'Good place', 'Remote', 'Good company', 'Salary'];

type Last = { jobId: number; title: string; rating: JobRating; reasons: string[] };

function JobsStep({
  view,
  chat,
  onBack,
  onNext,
}: {
  view: SetupView;
  chat?: ChatView;
  onBack: () => void;
  onNext: () => void;
}) {
  const queryClient = useQueryClient();
  // Rated here but maybe not yet gone from the server's deck.
  const [gone, setGone] = useState<Set<number>>(new Set());
  const [last, setLast] = useState<Last | null>(null);
  const refresh = () => queryClient.invalidateQueries({ queryKey: ['setup'] });
  const rate = useMutation({ mutationFn: api.rateJob, onSuccess: refresh });
  const unrate = useMutation({ mutationFn: api.unrateJob, onSuccess: refresh });
  const learn = useMutation({
    mutationFn: api.learnFromRatings,
    onSuccess: () => {
      refresh();
      queryClient.invalidateQueries({ queryKey: ['chat', view.chatId] });
    },
  });

  const deck = view.deck.filter((c) => !gone.has(c.job.id));
  const counts = { like: 0, maybe: 0, dislike: 0 };
  for (const r of view.rated) counts[r.rating] += 1;

  const onRate = useCallback(
    (card: SwipeCard, rating: JobRating) => {
      setGone((g) => new Set(g).add(card.job.id));
      setLast({ jobId: card.job.id, title: jobTitle(card.job), rating, reasons: [] });
      rate.mutate({ jobId: card.job.id, rating, reasons: [] });
    },
    [rate],
  );
  const takeBack = useCallback(
    (jobId: number) => {
      setGone((g) => {
        const next = new Set(g);
        next.delete(jobId);
        return next;
      });
      setLast((l) => (l?.jobId === jobId ? null : l));
      unrate.mutate(jobId);
    },
    [unrate],
  );
  const toggleReason = (reason: string) => {
    if (!last) return;
    const reasons = last.reasons.includes(reason)
      ? last.reasons.filter((r) => r !== reason)
      : [...last.reasons, reason];
    setLast({ ...last, reasons });
    rate.mutate({ jobId: last.jobId, rating: last.rating, reasons });
  };

  const learning = learn.isPending || (learn.isSuccess && !!chat?.busy);
  const enough = view.newRatings >= 5;

  return (
    <div className="setup-step">
      <p className="muted setup-intro">
        Swipe right for jobs you would apply to, left for jobs you would not. Up if you are not sure. After a few, let
        Questr learn what you want. Keys: ← → ↑, and Z to undo.
      </p>
      <div className="swipe-layout">
        <div className="swipe-column">
          {deck.length > 0 ? (
            <SwipeDeck
              cards={deck}
              left={view.unrated - (view.deck.length - deck.length)}
              onRate={onRate}
              onUndo={last ? () => takeBack(last.jobId) : undefined}
            />
          ) : (
            <EmptyDeck rated={view.rated.length} />
          )}
          {last && <ReasonBar last={last} onToggle={toggleReason} onUndo={() => takeBack(last.jobId)} />}
          {(rate.isError || unrate.isError) && <p className="error small">{(rate.error ?? unrate.error)?.message}</p>}
        </div>

        <div className="swipe-side">
          <section className="card">
            <h2>Your ratings</h2>
            <div className="rating-counts">
              <span className="like">
                <Heart size={14} /> {counts.like}
              </span>
              <span className="maybe">
                <CircleHelp size={14} /> {counts.maybe}
              </span>
              <span className="dislike">
                <ThumbsDown size={14} /> {counts.dislike}
              </span>
            </div>
            <button
              className={enough ? 'primary learn' : 'learn'}
              onClick={() => learn.mutate()}
              disabled={view.newRatings === 0 || learning || !!chat?.busy}
            >
              {learning ? <LoaderCircle size={14} className="spin" /> : <Sparkles size={14} />}
              {learning
                ? 'Learning…'
                : view.newRatings === 0
                  ? 'Rate jobs to learn from'
                  : `Learn from ${view.newRatings} new rating${view.newRatings === 1 ? '' : 's'}`}
            </button>
            {!enough && view.newRatings > 0 && <p className="muted small">Five or more give better rules.</p>}
            {learn.isError && <p className="error small">{learn.error.message}</p>}
          </section>

          <RulesCard rules={view.rules} />

          {view.rated.length > 0 && <RatedList rated={view.rated} onTakeBack={takeBack} />}
        </div>
      </div>
      <StepNav
        onBack={onBack}
        onNext={onNext}
        nextLabel="Next: CV & letter"
        hint={view.rules.length === 0 ? 'Rate some jobs and let Questr learn first.' : undefined}
      />
    </div>
  );
}

const SWIPE_DISTANCE = 110;

function SwipeDeck({
  cards,
  left,
  onRate,
  onUndo,
}: {
  cards: SwipeCard[];
  left: number;
  onRate: (card: SwipeCard, rating: JobRating) => void;
  onUndo?: () => void;
}) {
  const [drag, setDrag] = useState<{ x: number; y: number } | null>(null);
  const [leaving, setLeaving] = useState<{ id: number; rating: JobRating } | null>(null);
  const start = useRef<{ x: number; y: number } | null>(null);
  const top = cards[0];

  const decide = useCallback(
    (rating: JobRating) => {
      if (!top || leaving) return;
      setLeaving({ id: top.job.id, rating });
      setDrag(null);
      window.setTimeout(() => {
        setLeaving(null);
        onRate(top, rating);
      }, 220);
    },
    [top, leaving, onRate],
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (target.closest('input, textarea, select, [contenteditable]')) return;
      if (e.key === 'ArrowRight') decide('like');
      else if (e.key === 'ArrowLeft') decide('dislike');
      else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') decide('maybe');
      else if ((e.key === 'z' || e.key === 'Backspace') && onUndo) onUndo();
      else return;
      e.preventDefault();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [decide, onUndo]);

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest('a, button')) return;
    start.current = { x: e.clientX, y: e.clientY };
    e.currentTarget.setPointerCapture(e.pointerId);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    setDrag({ x: e.clientX - start.current.x, y: e.clientY - start.current.y });
  };
  const onPointerUp = () => {
    if (!start.current) return;
    start.current = null;
    const d = drag;
    if (!d) return;
    if (d.x > SWIPE_DISTANCE) decide('like');
    else if (d.x < -SWIPE_DISTANCE) decide('dislike');
    else if (d.y < -SWIPE_DISTANCE) decide('maybe');
    else setDrag(null);
  };

  const hint: JobRating | null = drag
    ? drag.x > 40
      ? 'like'
      : drag.x < -40
        ? 'dislike'
        : drag.y < -40
          ? 'maybe'
          : null
    : null;
  const strength = drag ? Math.min(1, Math.max(Math.abs(drag.x), -drag.y) / SWIPE_DISTANCE) : 0;

  return (
    <>
      <div className="swipe-deck">
        {cards
          .slice(0, 3)
          .reverse()
          .map((card) => {
            const depth = cards.indexOf(card);
            const isTop = depth === 0;
            let style: CSSProperties = {
              transform: `translateY(${depth * 10}px) scale(${1 - depth * 0.04})`,
              zIndex: 10 - depth,
            };
            let className = 'swipe-card';
            if (isTop && leaving?.id === card.job.id) {
              const dx = leaving.rating === 'like' ? 700 : leaving.rating === 'dislike' ? -700 : 0;
              const dy = leaving.rating === 'maybe' ? -700 : 40;
              style = { ...style, transform: `translate(${dx}px, ${dy}px) rotate(${dx / 25}deg)`, opacity: 0 };
              className += ' leaving';
            } else if (isTop && drag) {
              style = { ...style, transform: `translate(${drag.x}px, ${drag.y}px) rotate(${drag.x / 22}deg)` };
              className += ' dragging';
            }
            return (
              <div
                key={card.job.id}
                className={className}
                style={style}
                onPointerDown={isTop ? onPointerDown : undefined}
                onPointerMove={isTop ? onPointerMove : undefined}
                onPointerUp={isTop ? onPointerUp : undefined}
                onPointerCancel={isTop ? () => ((start.current = null), setDrag(null)) : undefined}
              >
                {isTop && hint && (
                  <span className={`swipe-stamp ${hint}`} style={{ opacity: strength }}>
                    {hint === 'like' ? 'Yes' : hint === 'dislike' ? 'No' : 'Not sure'}
                  </span>
                )}
                <JobCard card={card} />
              </div>
            );
          })}
      </div>
      <div className="swipe-buttons">
        <button className="swipe-btn dislike" onClick={() => decide('dislike')} title="Not for me (←)">
          <X size={22} />
        </button>
        <button className="swipe-btn maybe" onClick={() => decide('maybe')} title="Not sure (↑)">
          <CircleHelp size={20} />
        </button>
        <button className="swipe-btn like" onClick={() => decide('like')} title="I would apply (→)">
          <Heart size={22} />
        </button>
      </div>
      <p className="muted small center">{left} to go</p>
    </>
  );
}

function JobCard({ card }: { card: SwipeCard }) {
  const j = card.job;
  return (
    <div className="job-card">
      <div className="job-card-head">
        <div className="job-card-title">
          <h3>{j.title ?? 'Untitled job'}</h3>
          <div className="muted">{[j.company, j.location].filter(Boolean).join(' · ')}</div>
        </div>
        {j.score != null ? <ScoreBadge job={j} /> : <span className="pill">Not scored</span>}
      </div>
      <div className="job-card-body">
        {j.scoreSummary && <p className="job-card-summary">{j.scoreSummary}</p>}
        {(card.pros.length > 0 || card.cons.length > 0) && (
          <ul className="job-card-points">
            {card.pros.slice(0, 3).map((p) => (
              <li key={`p${p}`} className="pro">
                <Plus size={13} /> {p}
              </li>
            ))}
            {card.cons.slice(0, 3).map((c) => (
              <li key={`c${c}`} className="con">
                <Minus size={13} /> {c}
              </li>
            ))}
          </ul>
        )}
        {!j.scoreSummary && card.excerpt && <p className="job-card-excerpt muted">{card.excerpt}</p>}
      </div>
      <div className="job-card-foot">
        {card.source && <span className="pill">{card.source}</span>}
        <a href={j.url} target="_blank" rel="noreferrer" className="small">
          <ExternalLink size={12} /> Open posting
        </a>
      </div>
    </div>
  );
}

function ReasonBar({ last, onToggle, onUndo }: { last: Last; onToggle: (r: string) => void; onUndo: () => void }) {
  const reasons = last.rating === 'dislike' ? DISLIKE_REASONS : last.rating === 'like' ? LIKE_REASONS : [];
  const verb = last.rating === 'dislike' ? 'Why not?' : last.rating === 'like' ? 'What do you like?' : 'Not sure';
  return (
    <div className="reason-bar">
      <div className="reason-head">
        <span className={`rating-icon ${last.rating}`}>
          <RatingIcon rating={last.rating} />
        </span>
        <span className="reason-title" title={last.title}>
          {last.title}
        </span>
        <button className="quiet small-button" onClick={onUndo} title="Take back (Z)">
          <RotateCcw size={13} /> Undo
        </button>
      </div>
      {reasons.length > 0 && (
        <div className="reason-chips">
          <span className="muted small">{verb} (optional)</span>
          {reasons.map((r) => (
            <button
              key={r}
              className={`chip-button ${last.reasons.includes(r) ? 'selected' : ''}`}
              onClick={() => onToggle(r)}
            >
              {r}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function RatingIcon({ rating }: { rating: JobRating }) {
  if (rating === 'like') return <Heart size={14} />;
  if (rating === 'dislike') return <ThumbsDown size={14} />;
  return <CircleHelp size={14} />;
}

function EmptyDeck({ rated }: { rated: number }) {
  const sources = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const scan = useMutation({ mutationFn: () => api.scanNow() });
  const scanning = sources.data?.scanning || scan.isPending;
  return (
    <div className="swipe-empty card">
      <Search size={26} />
      <h2>{rated > 0 ? 'No more jobs to rate' : 'No jobs to rate yet'}</h2>
      <p className="muted">
        {rated > 0
          ? 'Let Questr learn from your ratings, or search for more jobs.'
          : 'Search for jobs first. New jobs show up here as soon as they are found.'}
      </p>
      <button className="primary" onClick={() => scan.mutate()} disabled={scanning}>
        {scanning ? <LoaderCircle size={14} className="spin" /> : <Search size={14} />}
        {scanning ? 'Searching…' : 'Search now'}
      </button>
      {scan.isError && <p className="error small">{scan.error.message}</p>}
    </div>
  );
}

function RulesCard({ rules }: { rules: JobRule[] }) {
  const queryClient = useQueryClient();
  const [text, setText] = useState('');
  const save = useMutation({
    mutationFn: api.saveRules,
    onSuccess: (view) => {
      queryClient.setQueryData(['setup'], view);
      queryClient.invalidateQueries({ queryKey: ['profile'] });
    },
  });
  const add = (avoid: boolean) => (e?: FormEvent) => {
    e?.preventDefault();
    const t = text.trim();
    if (!t) return;
    save.mutate([...rules, { text: t, avoid }], { onSuccess: () => setText('') });
  };
  const prefer = rules.filter((r) => !r.avoid);
  const avoid = rules.filter((r) => r.avoid);
  const row = (rule: JobRule) => (
    <li key={`${rule.avoid}${rule.text}`} className={rule.avoid ? 'avoid' : 'prefer'}>
      {rule.avoid ? <Minus size={13} /> : <Plus size={13} />}
      <span>{rule.text}</span>
      <button
        className="quiet icon"
        title="Remove"
        disabled={save.isPending}
        onClick={() => save.mutate(rules.filter((r) => r !== rule))}
      >
        <X size={12} />
      </button>
    </li>
  );

  return (
    <section className="card">
      <h2>What Questr learned</h2>
      {rules.length === 0 ? (
        <p className="muted small">Nothing yet. Rate a few jobs, then press “Learn”.</p>
      ) : (
        <>
          {prefer.length > 0 && (
            <>
              <h4 className="rules-head">You want</h4>
              <ul className="rules">{prefer.map(row)}</ul>
            </>
          )}
          {avoid.length > 0 && (
            <>
              <h4 className="rules-head">You avoid</h4>
              <ul className="rules">{avoid.map(row)}</ul>
            </>
          )}
        </>
      )}
      <form className="rule-add" onSubmit={add(false)}>
        <input value={text} onChange={(e) => setText(e.target.value)} placeholder="Add a rule…" />
        <button type="submit" className="quiet icon" title="I want this" disabled={!text.trim()}>
          <Plus size={14} />
        </button>
        <button type="button" className="quiet icon" title="I avoid this" disabled={!text.trim()} onClick={add(true)}>
          <Minus size={14} />
        </button>
      </form>
      {save.isError && <p className="error small">{save.error.message}</p>}
    </section>
  );
}

function RatedList({ rated, onTakeBack }: { rated: SetupView['rated']; onTakeBack: (jobId: number) => void }) {
  const [all, setAll] = useState(false);
  const shown = all ? rated : rated.slice(0, 6);
  return (
    <section className="card">
      <h2>Rated</h2>
      <ul className="rated-list">
        {shown.map((r) => (
          <li key={r.job.id}>
            <span className={`rating-icon ${r.rating}`}>
              <RatingIcon rating={r.rating} />
            </span>
            <span className="rated-title" title={jobTitle(r.job)}>
              {jobTitle(r.job)}
              {r.reasons.length > 0 && <span className="muted small"> · {r.reasons.join(', ')}</span>}
            </span>
            <button className="quiet icon" title="Take back" onClick={() => onTakeBack(r.job.id)}>
              <RotateCcw size={12} />
            </button>
          </li>
        ))}
      </ul>
      {rated.length > 6 && (
        <button className="link small" onClick={() => setAll(!all)}>
          {all ? 'Show less' : `Show all ${rated.length}`}
        </button>
      )}
    </section>
  );
}

// ---------------------------------------------------------------- 3. CV and cover letter

const FEEDBACK_CHIPS = ['Too formal', 'Too casual', 'Too long', 'Too short', 'Too generic', 'Wrong focus'];

function DocumentsStep({ view, onBack, onNext }: { view: SetupView; onBack: () => void; onNext: () => void }) {
  const queryClient = useQueryClient();
  const jobs = useQuery({ queryKey: ['jobs'], queryFn: api.jobs });
  const liked = new Set(view.rated.filter((r) => r.rating === 'like').map((r) => r.job.id));
  // Liked jobs first, then the best scored ones.
  const candidates: JobSummary[] = (jobs.data ?? [])
    .filter((j) => j.score != null && j.status !== 'dismissed' && j.status !== 'skipped')
    .sort((a, b) => Number(liked.has(b.id)) - Number(liked.has(a.id)) || (b.score ?? 0) - (a.score ?? 0))
    .slice(0, 30);
  const jobId = view.sampleJobId ?? candidates[0]?.id ?? null;
  const pick = useMutation({
    mutationFn: (id: number) => api.patchSetup({ sampleJobId: id }),
    onSuccess: (v) => queryClient.setQueryData(['setup'], v),
  });

  return (
    <div className="setup-step">
      <p className="muted setup-intro">
        See how Questr writes for you. Pick a job you like. Questr drafts your CV and any requested application text. Say what to
        change until the application feels like you. What holds for every application goes into your profile.
      </p>
      {jobs.data && candidates.length === 0 && (
        <div className="setup-callout">
          <CircleHelp size={16} />
          <span>No scored job yet. Rate a few jobs first, or wait until Questr has scored some.</span>
        </div>
      )}
      {candidates.length > 0 && jobId !== null && (
        <>
          <label className="sample-pick">
            Sample job
            <select value={jobId} onChange={(e) => pick.mutate(Number(e.target.value))}>
              {candidates.map((j) => (
                <option key={j.id} value={j.id}>
                  {liked.has(j.id) ? '♥ ' : ''}
                  {jobTitle(j)} · {j.score}
                </option>
              ))}
            </select>
          </label>
          <SampleDocuments key={jobId} view={view} jobId={jobId} />
        </>
      )}
      <StepNav
        onBack={onBack}
        onNext={onNext}
        nextLabel="Next: finish"
        hint={!(view.cvApproved && view.letterApproved) ? 'Approve the requested documents when they fit.' : undefined}
      />
    </div>
  );
}

function SampleDocuments({ view, jobId }: { view: SetupView; jobId: number }) {
  const queryClient = useQueryClient();
  const detail = useQuery({ queryKey: ['job', jobId], queryFn: () => api.job(jobId) });
  const [selectedTab, setTab] = useState<DocumentKind>('cv');
  const write = useMutation({
    mutationFn: async () => {
      if (view.sampleJobId !== jobId) await api.patchSetup({ sampleJobId: jobId });
      return api.prepareJob(jobId);
    },
    onSuccess: () => {
      queryClient.invalidateQueries({ queryKey: ['job', jobId] });
      queryClient.invalidateQueries({ queryKey: ['setup'] });
    },
  });
  const d = detail.data;
  if (!d) return detail.isError ? <p className="error">{detail.error.message}</p> : null;

  const newest = (kind: DocumentKind) => d.documents.find((doc) => doc.kind === kind);
  const tab = d.applicationFormat === 'cv_only' ? 'cv' : selectedTab;
  const labels = { ...DOCUMENT_LABEL, cover_letter: d.applicationFormat === 'short_answer' ? 'Short answer' : 'Cover letter' };
  const cv = newest('cv');
  const response = newest('cover_letter');
  const letter = d.applicationFormat !== 'cv_only' && Boolean(response?.answer) === (d.applicationFormat === 'short_answer')
    ? response : undefined;
  const working = writingKinds(d);
  const nothing = !cv && !letter && working.size === 0;
  const lastStep = d.runs.flatMap((run) => run.steps).find((step) => step.kind === tab);
  const failure = lastStep?.status === 'failed' ? lastStep.error : null;

  if (nothing) {
    return (
      <div className="card sample-empty">
        <FileText size={26} />
        <h2>{jobTitle(d.job)}</h2>
        {failure && <p className="error">{failure}</p>}
        <p className="muted">Questr writes and reviews the documents requested in this posting. It takes a few minutes.</p>
        <button className="primary" onClick={() => write.mutate()} disabled={write.isPending || view.paused}>
          <Sparkles size={14} /> Write samples
        </button>
        {view.paused && <p className="muted small">Resume Questr first (above).</p>}
        {write.isError && <p className="error small">{write.error.message}</p>}
      </div>
    );
  }

  const doc = tab === 'cv' ? cv : letter;
  const approved = tab === 'cv' ? view.cvApproved : view.letterApproved;
  return (
    <div className="sample-docs">
      <div className="job-tabs">
        {(['cv', 'cover_letter'] as DocumentKind[]).filter((k) => k === 'cv' || d.applicationFormat !== 'cv_only').map((k) => {
          const ok = k === 'cv' ? view.cvApproved : view.letterApproved;
          return (
            <button key={k} className={k === tab ? 'selected' : ''} onClick={() => setTab(k)}>
              {ok && <Check size={13} className="ok-text" />} {labels[k]}
              {working.has(k) && <LoaderCircle size={13} className="spin" />}
            </button>
          );
        })}
      </div>
      <div className="sample-body">
        <div className="sample-pdf">
          {doc ? (
            <>
              {doc.answer ? <div className="short-answer"><p>{doc.answer}</p></div> : <div className="sample-pages">
                {Array.from({ length: doc.pages }, (_, i) => (
                  <img key={i} src={pageUrl(doc.id, i + 1, doc.createdAt)} alt={`${labels[tab]}, page ${i + 1}`} />
                ))}
              </div>}
              {!doc.answer && <a className="button quiet sample-open" href={pdfUrl(doc.id, doc.createdAt)} target="_blank" rel="noreferrer">
                <ExternalLink size={13} /> PDF
              </a>}
              {failure && <p className="error">Showing the previous version. {failure}</p>}
              {working.has(tab) && (
                <div className="sample-overlay">
                  <LoaderCircle size={18} className="spin" /> Writing a new version…
                </div>
              )}
            </>
          ) : working.has(tab) ? (
            <div className="sample-overlay static">
              <LoaderCircle size={18} className="spin" /> Writing the {labels[tab].toLowerCase()}…
            </div>
          ) : (
            <div className="card">
              <p>{failure || 'This document is missing.'}</p>
              <button onClick={() => write.mutate()} disabled={working.size > 0 || write.isPending || view.paused}>
                Write samples again
              </button>
              {write.isError && <p className="error">{write.error.message}</p>}
            </div>
          )}
        </div>
        {doc && (
          <Feedback
            key={`${tab}${doc.id}`}
            jobId={jobId}
            kind={tab}
            label={labels[tab]}
            version={doc.version}
            approved={approved}
            busy={working.has(tab)}
          />
        )}
      </div>
    </div>
  );
}

/** Documents a queued or running run of the job is writing. */
function writingKinds(d: JobDetail): Set<DocumentKind> {
  const out = new Set<DocumentKind>();
  for (const run of d.runs) {
    if (run.status !== 'queued' && run.status !== 'running') continue;
    for (const step of run.steps) {
      if (
        (step.kind === 'cover_letter' || step.kind === 'cv') &&
        (step.status === 'pending' || step.status === 'running')
      )
        out.add(step.kind);
    }
  }
  return out;
}

function Feedback({
  label,
  jobId,
  kind,
  version,
  approved,
  busy,
}: {
  jobId: number;
  kind: DocumentKind;
  label: string;
  version: number;
  approved: boolean;
  busy: boolean;
}) {
  const queryClient = useQueryClient();
  const [chips, setChips] = useState<string[]>([]);
  const [text, setText] = useState('');
  const send = useMutation({
    mutationFn: () =>
      api.documentFeedback({ jobId, kind, text: [chips.join(', '), text.trim()].filter(Boolean).join('. ') }),
    onSuccess: () => {
      setChips([]);
      setText('');
      queryClient.invalidateQueries({ queryKey: ['setup'] });
    },
  });
  const approve = useMutation({
    mutationFn: (value: boolean) => api.patchSetup(kind === 'cv' ? { cvApproved: value } : { letterApproved: value }),
    onSuccess: (v) => queryClient.setQueryData(['setup'], v),
  });
  const canSend = (chips.length > 0 || text.trim() !== '') && !send.isPending && !busy;

  return (
    <div className="feedback card">
      <div className="feedback-head">
        <h2>{label}</h2>
        <span className="muted small">Version {version}</span>
      </div>
      {approved ? (
        <div className="approved">
          <Check size={16} /> Looks good
          <button className="link small" onClick={() => approve.mutate(false)}>
            Change
          </button>
        </div>
      ) : (
        <button className="primary" onClick={() => approve.mutate(true)} disabled={busy || approve.isPending}>
          <Check size={14} /> Looks good
        </button>
      )}
      <div className="feedback-change">
        <span className="field-label">Or say what to change</span>
        <div className="reason-chips">
          {FEEDBACK_CHIPS.map((c) => (
            <button
              key={c}
              className={`chip-button ${chips.includes(c) ? 'selected' : ''}`}
              onClick={() => setChips(chips.includes(c) ? chips.filter((x) => x !== c) : [...chips, c])}
            >
              {c}
            </button>
          ))}
        </div>
        <textarea
          className="setup-textarea"
          rows={3}
          value={text}
          onChange={(e) => setText(e.target.value)}
          placeholder={kind === 'cv' ? 'Put my React projects first…' : 'Start less formally, mention my own company…'}
        />
        <button onClick={() => send.mutate()} disabled={!canSend}>
          {busy ? <LoaderCircle size={14} className="spin" /> : <RotateCcw size={14} />} Rewrite
        </button>
      </div>
      {(send.isError || approve.isError) && <p className="error small">{(send.error ?? approve.error)?.message}</p>}
    </div>
  );
}

// ---------------------------------------------------------------- 4. done

function CheckList({ rows }: { rows: { ok: boolean; label: string; value: ReactNode }[] }) {
  return (
    <ul className="done-list">
      {rows.map((r) => (
        <li key={r.label} className={r.ok ? 'ok' : ''}>
          <span className="done-icon">{r.ok ? <Check size={14} /> : <CircleHelp size={14} />}</span>
          <span className="done-label">{r.label}</span>
          <span className="done-value">{r.value}</span>
        </li>
      ))}
    </ul>
  );
}

function DoneStep({ view, onBack, onFirst }: { view: SetupView; onBack: () => void; onFirst: () => void }) {
  const queryClient = useQueryClient();
  const navigate = useNavigate();
  const profile = useQuery({ queryKey: ['profile'], queryFn: api.profile });
  const sources = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const finish = useMutation({
    mutationFn: async () => {
      if (view.paused) await api.resume();
      return api.patchSetup({ finished: true });
    },
    onSuccess: (v) => {
      queryClient.setQueryData(['setup'], v);
      queryClient.invalidateQueries({ queryKey: ['activity'] });
      navigate('/jobs');
    },
  });
  const mail = useQuery({ queryKey: ['mail'], queryFn: api.mail });
  const plan = sources.data?.plan;
  const active = sources.data?.sources.filter((s) => s.enabled).map((s) => s.name) ?? [];
  const loginSites = sources.data?.sources.filter((s) => s.enabled && s.kind === 'browser').map((s) => s.name) ?? [];
  const places = plan?.places.map((p) => (p.remote ? 'Remote' : `${p.location} +${p.radiusKm} km`)) ?? [];

  const ready = view.missing.length === 0;
  const learned = view.rules.length > 0;
  const approved = view.cvApproved && view.letterApproved;
  /** What Questr needs to work at all. */
  const needed: { ok: boolean; label: string; value: ReactNode }[] = [
    {
      ok: !view.missing.includes('cv'),
      label: 'Profile',
      value: view.missing.includes('cv') ? 'No CV yet' : profile.data?.name || 'CV added',
    },
    {
      ok: !view.missing.includes('searchTerms'),
      label: 'Search',
      value: plan && plan.terms.length > 0 ? `${plan.terms.join(', ')} · ${places.join(', ')}` : 'No search terms yet',
    },
    {
      ok: !view.missing.includes('source'),
      label: 'Sites',
      value: active.length > 0 ? active.join(', ') : 'No job site is on',
    },
  ];
  /** What makes the results better, but is not needed to start. */
  const better: { ok: boolean; label: string; value: ReactNode }[] = [
    {
      ok: learned,
      label: 'Learned',
      value: learned
        ? `${view.rules.filter((r) => !r.avoid).length} things you want, ${view.rules.filter((r) => r.avoid).length} you avoid`
        : 'Not yet: rate a few jobs so scores fit you better',
    },
    {
      ok: approved,
      label: 'Writing',
      value: approved
        ? 'Requested documents approved'
        : view.cvApproved || view.letterApproved
          ? 'One of the two approved'
          : 'Not checked yet: Questr writes in its default style',
    },
  ];

  const extras: { ok: boolean; label: string; value: ReactNode }[] = [
    {
      ok: !!mail.data?.account,
      label: 'Mailbox',
      value: mail.data?.account ? (
        'Connected: Questr reads replies and can apply by email'
      ) : (
        <>
          Not connected. Needed to apply by email and to see replies. <Link to="/sources">Connect on Sources</Link>
        </>
      ),
    },
  ];
  if (loginSites.length > 0) {
    extras.push({
      ok: false,
      label: 'Logins',
      value: (
        <>
          {loginSites.join(', ')} search{loginSites.length === 1 ? 'es' : ''} with your account. Log in once on the{' '}
          <Link to="/browser">Browser</Link> page.
        </>
      ),
    });
  }

  return (
    <div className="setup-step">
      <section className={`card ${ready ? '' : 'needs'}`}>
        <h2>{!ready ? 'Not ready yet' : view.finished ? 'Setup is done' : 'Ready to go'}</h2>
        <p className="muted">
          {ready
            ? 'Questr now searches on its schedule, scores new jobs and writes applications when you ask. You can come back here any time.'
            : 'Questr cannot find jobs until these are set up. Go back to the first step to add them.'}
        </p>
        <CheckList rows={needed} />
        {!ready && (
          <button className="primary" onClick={onFirst}>
            <ArrowLeft size={14} /> Back to Profile & search
          </button>
        )}
        {ready && (
          <>
            <h3 className="checklist-title">Makes results better</h3>
            <CheckList rows={better} />
          </>
        )}
        {view.paused && ready && <p className="muted small">Finishing also resumes Questr.</p>}
        {finish.isError && <p className="error small">{finish.error.message}</p>}
      </section>
      <section className="card">
        <h2>Optional</h2>
        <p className="muted">Questr works without these. You can set them up later.</p>
        <CheckList rows={extras} />
      </section>
      <section className="card">
        <h2>How you use Questr from now on</h2>
        <ul className="next-list">
          <li>
            <strong>Needs you</strong>: questions, logins and replies that wait for you. Look here first.
          </li>
          <li>
            <strong>Jobs</strong>: every job Questr found, best matches first. Open one to write the application or let
            Questr apply.
          </li>
          <li>
            <strong>Activity</strong>: what the agents are doing right now, with a live log.
          </li>
          <li>
            <strong>Assistant</strong>: ask anything or change your profile in your own words.
          </li>
        </ul>
        <p className="muted small">Questr never sends an application or an email without your go.</p>
      </section>
      <StepNav
        onBack={onBack}
        onNext={ready ? () => finish.mutate() : undefined}
        nextLabel={view.finished ? 'Go to jobs' : 'Finish and start Questr'}
        hint={ready ? undefined : 'Finish becomes possible once CV, search terms and a job site are set up.'}
      />
    </div>
  );
}
