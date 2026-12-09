import { useQuery } from '@tanstack/react-query';
import {
  Activity,
  Bell,
  Briefcase,
  Globe,
  Lightbulb,
  LogIn,
  MessageSquare,
  Radar,
  Settings,
  Sparkles,
  User,
  type LucideIcon,
} from 'lucide-react';
import type { ReactNode } from 'react';
import { Link, NavLink, Outlet, useLocation } from 'react-router';
import { api } from '../api/client';
import { useLiveEvents } from '../api/events';
import { formatBytes } from '../lib/format';
import { Logo } from './Logo';

type NavEntry = { to: string; label: string; icon: LucideIcon; attention?: boolean };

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
  const waiting = (requests.data?.length ?? 0) + (failed.data?.length ?? 0) + (mail.data?.length ?? 0);
  const openIdeas = ideas.data?.ideas.filter((i) => i.status === 'open').length ?? 0;
  const running = activity.data?.running.length ?? 0;
  const setupOpen = !!setup.data && !setup.data.finished;
  const badges: Record<string, string | undefined> = {
    '/needs-you': waiting > 0 ? `${waiting}` : undefined,
    '/setup': setup.data && !setup.data.finished ? 'to do' : undefined,
    '/activity': running > 0 ? `${running} running` : undefined,
    '/ideas': openIdeas > 0 ? `${openIdeas}` : undefined,
  };

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand">
          <Logo />
          <span>Questr</span>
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
        <Outlet />
      </main>
    </div>
  );
}

function NavItem({ entry: { to, label, icon: Icon, attention }, badge }: { entry: NavEntry; badge?: string }) {
  return (
    <NavLink to={to} className={({ isActive }) => navClass(isActive, attention)}>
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

function navClass(isActive: boolean, attention?: boolean) {
  return ['nav-item', isActive && 'active', attention && 'attention'].filter(Boolean).join(' ');
}

function StatusCard() {
  const status = useQuery({ queryKey: ['status'], queryFn: api.status, refetchInterval: 5000 });

  const s = status.data;
  const used = s?.memoryUsedBytes ?? null;
  const percent = s && used !== null ? Math.min(100, (used / s.memoryLimitBytes) * 100) : 0;

  return (
    <div className="status-card">
      <StatusRow label="Browser" ok={s?.browser !== 'off'} value={s ? browserText(s.browser, s.openTabs) : '…'} />
      <StatusRow
        label="AI (Codex)"
        ok={!!s?.codexLoggedIn}
        value={s ? s.codexLoggedIn ? 'signed in' : <Link to="/setup">sign in</Link> : '…'}
      />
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
