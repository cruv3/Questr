import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Activity,
  Bell,
  Briefcase,
  Globe,
  Lightbulb,
  LoaderCircle,
  Play,
  LogIn,
  MessageSquare,
  Radar,
  ScrollText,
  Settings,
  Sparkles,
  User,
  type LucideIcon,
} from 'lucide-react';
import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Link, NavLink, Outlet, useLocation } from 'react-router';
import { api } from '../api/client';
import { useLiveEvents } from '../api/events';
import { CodexUsage } from '../components/CodexUsage';
import { ErrorBoundary } from '../components/ErrorBoundary';
import { formatBytes, formatDuration, nowSeconds } from '../lib/format';
import { useLogsSeen } from '../lib/logsSeen';
import { siteChecks } from '../lib/siteChecks';
import { Logo } from './Logo';

type NavEntry = { to: string; label: string; icon: LucideIcon; attention?: boolean; problem?: boolean };

const SETUP: NavEntry = { to: '/setup', label: 'Setup', icon: Sparkles };

/** Grouped so a new user sees what is for every day and what is set up once. */
const NAV: { title: string; items: NavEntry[] }[] = [
  {
    title: 'Every day',
    items: [
      { to: '/needs-you', label: 'Needs you', icon: Bell, attention: true },
      { to: '/jobs', label: 'Jobs', icon: Briefcase },
      { to: '/activity', label: 'Activity', icon: Activity },
    ],
  },
  {
    title: 'Tools',
    items: [
      { to: '/assistant', label: 'Assistant', icon: MessageSquare },
      { to: '/browser', label: 'Browser', icon: Globe },
    ],
  },
  {
    title: 'Set up',
    items: [
      SETUP,
      { to: '/profile', label: 'Profile', icon: User },
      { to: '/sources', label: 'Sources', icon: Radar },
      { to: '/ideas', label: 'Ideas', icon: Lightbulb },
      { to: '/settings', label: 'Settings', icon: Settings },
      { to: '/logs', label: 'Logs', icon: ScrollText, problem: true },
    ],
  },
];

export function AppLayout() {
  useLiveEvents();
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const setup = useQuery({ queryKey: ['setup'], queryFn: api.setup });
  const ideas = useQuery({ queryKey: ['ideas'], queryFn: api.ideas });
  const requests = useQuery({ queryKey: ['requests'], queryFn: api.requests });
  const failed = useQuery({ queryKey: ['run', 'failed'], queryFn: api.failedRuns });
  const mail = useQuery({ queryKey: ['mail', 'open'], queryFn: api.openEmails });
  const approvals = useQuery({ queryKey: ['approvals'], queryFn: api.approvals });
  const sources = useQuery({ queryKey: ['sources'], queryFn: api.sources });
  const status = useQuery({ queryKey: ['status'], queryFn: api.status, refetchInterval: 5000 });
  const logsSeen = useLogsSeen();
  const newProblem = (status.data?.lastProblemAt ?? 0) > logsSeen;
  const { pathname } = useLocation();
  const limitedIds = new Set(activity.data?.limitRunIds);
  const waiting =
    (requests.data?.length ?? 0) +
    (failed.data?.filter(({ run }) => !limitedIds.has(run.id)).length ?? 0) +
    (limitedIds.size || activity.data?.usageLimit ? 1 : 0) +
    (mail.data?.length ?? 0) +
    (approvals.data?.length ?? 0) +
    siteChecks(sources.data?.sources).length;
  const openIdeas = ideas.data?.ideas.filter((i) => i.status === 'open').length ?? 0;
  const running = activity.data?.running.length ?? 0;
  const setupOpen = !!setup.data && !setup.data.finished;
  const badges: Record<string, string | undefined> = {
    '/needs-you': waiting > 0 ? `${waiting}` : undefined,
    '/setup': setup.data && !setup.data.finished ? 'to do' : undefined,
    '/activity': running > 0 ? `${running} running` : undefined,
    '/ideas': openIdeas > 0 ? `${openIdeas}` : undefined,
    '/logs': newProblem ? 'new' : undefined,
  };

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand">
          <Logo />
          <span>Questr</span>
          {status.data?.codexLoggedIn && <CodexUsage mobile />}
        </div>
        <nav>
          {/* Until the setup is finished it comes first, above everything. */}
          {setupOpen && <NavItem entry={SETUP} badge={badges[SETUP.to]} />}
          {NAV.map((group) => (
            <div key={group.title} className="nav-section">
              <div className="nav-group">{group.title}</div>
              {group.items
                .filter((entry) => !(setupOpen && entry === SETUP))
                .map((entry) => (
                  <NavItem key={entry.to} entry={entry} badge={badges[entry.to]} />
                ))}
            </div>
          ))}
        </nav>
        <StatusCard />
      </aside>
      <main className="content">
        <SignInBanner />
        <ErrorBoundary resetKey={pathname}>
          <Outlet />
        </ErrorBoundary>
      </main>
    </div>
  );
}

function NavItem({ entry: { to, label, icon: Icon, attention, problem }, badge }: { entry: NavEntry; badge?: string }) {
  return (
    <NavLink to={to} className={({ isActive }) => navClass(isActive, attention, problem)}>
      <Icon size={18} />
      <span>{label}</span>
      {badge && <span className="badge">{badge}</span>}
    </NavLink>
  );
}

/** Everywhere but the setup (which shows the sign-in itself): nothing runs without it. */
function SignInBanner() {
  const status = useQuery({ queryKey: ['status'], queryFn: api.status, refetchInterval: 5000 });
  const { pathname } = useLocation();
  if (!status.data || status.data.codexLoggedIn || pathname.startsWith('/setup')) return null;
  return (
    <div className="app-banner" role="alert">
      <LogIn size={16} />
      <span>
        <strong>Questr's AI is not signed in.</strong> Nothing is searched, scored or written until you sign in.
      </span>
      <Link className="button primary" to="/setup">
        Sign in
      </Link>
    </div>
  );
}

function navClass(isActive: boolean, attention?: boolean, problem?: boolean) {
  return ['nav-item', isActive && 'active', attention && 'attention', problem && 'problem'].filter(Boolean).join(' ');
}

function StatusCard() {
  const status = useQuery({ queryKey: ['status'], queryFn: api.status, refetchInterval: 5000 });

  const s = status.data;
  const used = s?.memoryUsedBytes ?? null;
  const percent = s && used !== null ? Math.min(100, (used / s.memoryLimitBytes) * 100) : 0;

  return (
    <div className="status-card">
      <RunNow />
      <StatusRow label="Browser" ok={s?.browser !== 'off'} value={s ? browserText(s.browser, s.openTabs) : '…'} />
      {s?.codexLoggedIn ? <CodexUsage /> : (
        <StatusRow label="AI (Codex)" ok={false} value={s ? <Link to="/setup">sign in</Link> : '…'} />
      )}
      <div className="status-row">
        <span>Memory</span>
        <span className="muted">
          {s ? `${used !== null ? formatBytes(used) : '?'} / ${formatBytes(s.memoryLimitBytes)}` : '…'}
        </span>
      </div>
      <div className="meter">
        <div style={{ width: `${percent}%` }} />
      </div>
    </div>
  );
}

/** The whole loop in one click: search every source, finish stopped
 * scoring, and let the "Applying" setting handle open matches. It never
 * applies: that takes a click on Apply or Apply to all. */
const WORK_LABEL: Record<string, string> = {
  scoring: 'scoring',
  writing: 'writing documents for',
  applying: 'applying to',
  searching: 'searching',
  sorting: 'sorting',
  mail: 'mail',
  reviewing: 'reviewing profile',
};

function RunNow() {
  const activity = useQuery({ queryKey: ['activity'], queryFn: api.activity });
  const queryClient = useQueryClient();
  const status = useQuery({ queryKey: ['status'], queryFn: api.status, refetchInterval: 5000 });
  const usage = useQuery({
    queryKey: ['codex-usage'], queryFn: api.codexUsage,
    enabled: !!activity.data?.usageLimit, staleTime: 15_000, retry: false,
  });
  const resumedLimit = useRef<string | null>(null);
  const retryLimited = useMutation({
    mutationFn: api.retryLimited,
    onSuccess: () => queryClient.invalidateQueries(),
  });
  const limitMessage = activity.data?.usageLimit;
  useEffect(() => {
    if (!limitMessage || !usage.data || resumedLimit.current === limitMessage) return;
    const windows = [usage.data.fiveHour, usage.data.weekly].filter((window) => window !== null);
    if (windows.length === 0 || windows.some((window) => window.usedPercent >= 100)) return;
    resumedLimit.current = limitMessage;
    retryLimited.mutate();
  }, [limitMessage, usage.data, retryLimited]);
  const [note, setNote] = useState<string | null>(null);
  const run = useMutation({
    mutationFn: api.runNow,
    onSuccess: (r) => {
      const parts = [
        r.searches > 0 && `searching ${r.searches} source${r.searches === 1 ? '' : 's'}`,
        r.scoring > 0 && `scoring ${r.scoring}`,
        r.preparing > 0 && `preparing ${r.preparing} application${r.preparing === 1 ? '' : 's'}`,
      ].filter(Boolean);
      setNote(parts.length > 0 ? `Started: ${parts.join(', ')}.` : (r.note ?? 'Nothing to do right now.'));
      queryClient.invalidateQueries();
    },
    onError: (e) => setNote(e.message),
  });
  useEffect(() => {
    if (!note) return;
    const t = setTimeout(() => setNote(null), 8000);
    return () => clearTimeout(t);
  }, [note]);
  const s = status.data;
  if (activity.data?.usageLimit) {
    return <Link className="button run-now" to="/activity">Usage limit · Paused</Link>;
  }
  const working = !!s && !s.paused && s.working > 0;
  let state = '…';
  if (s?.paused) state = 'paused';
  else if (s && s.working > 0) {
    const words = s.work.map((w) => `${WORK_LABEL[w.what] ?? w.what} ${w.count}`).join(' · ');
    state = words.charAt(0).toUpperCase() + words.slice(1);
  }
  else if (s?.nextSearchAt) {
    const wait = s.nextSearchAt - nowSeconds();
    state = wait > 60 ? `next search in ${formatDuration(wait).replace(/ \d+ min$/, '')}` : 'searching soon';
  } else if (s) state = 'idle';

  return (
    <>
      {working ? (
        <Link className="button run-now" to="/activity" title="See what Questr is doing">
          <LoaderCircle size={14} className="spin" /> Running…
        </Link>
      ) : (
        <button className={`run-now ${s?.paused ? '' : 'primary'}`} disabled={run.isPending} onClick={() => run.mutate()}>
          <Play size={14} /> {s?.paused ? 'Resume and run' : 'Run now'}
        </button>
      )}
      <div className="muted small run-now-state" title="Search, score and apply on their own">
        {note ?? state}
      </div>
    </>
  );
}

function StatusRow({ label, ok, value }: { label: string; ok: boolean; value: ReactNode }) {
  return (
    <div className="status-row">
      <span>
        <span className={`dot ${ok ? 'ok' : ''}`} /> {label}
      </span>
      <span className="muted">{value}</span>
    </div>
  );
}

function browserText(state: string, tabs: number) {
  if (state === 'off') return 'off';
  return tabs > 0 ? `${tabs} tab${tabs === 1 ? '' : 's'} open` : state;
}
