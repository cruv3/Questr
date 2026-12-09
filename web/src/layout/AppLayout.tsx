import { useQuery } from '@tanstack/react-query';
import {
  Activity,
  Bell,
  Briefcase,
  Globe,
  Lightbulb,
  MessageSquare,
  Radar,
  Settings,
  Sparkles,
  User,
  type LucideIcon,
} from 'lucide-react';
import { NavLink, Outlet } from 'react-router';
import { api } from '../api/client';
import { useLiveEvents } from '../api/events';
import { formatBytes } from '../lib/format';
import { Logo } from './Logo';

const NAV: { to: string; label: string; icon: LucideIcon; attention?: boolean }[] = [
  { to: '/setup', label: 'Setup', icon: Sparkles },
  { to: '/needs-you', label: 'Needs you', icon: Bell, attention: true },
  { to: '/activity', label: 'Activity', icon: Activity },
  { to: '/jobs', label: 'Jobs', icon: Briefcase },
  { to: '/sources', label: 'Sources', icon: Radar },
  { to: '/browser', label: 'Browser', icon: Globe },
  { to: '/assistant', label: 'Assistant', icon: MessageSquare },
  { to: '/ideas', label: 'Ideas', icon: Lightbulb },
  { to: '/profile', label: 'Profile', icon: User },
  { to: '/settings', label: 'Settings', icon: Settings },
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
          {NAV.map(({ to, label, icon: Icon, attention }) => (
            <NavLink key={to} to={to} className={({ isActive }) => navClass(isActive, attention)}>
              <Icon size={18} />
              <span>{label}</span>
              {badges[to] && <span className="badge">{badges[to]}</span>}
            </NavLink>
          ))}
        </nav>
        <StatusCard />
      </aside>
      <main className="content">
        <Outlet />
      </main>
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
      <StatusRow label="Codex" ok={!!s?.codexLoggedIn} value={s ? (s.codexLoggedIn ? 'logged in' : 'not logged in') : '…'} />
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

function StatusRow({ label, ok, value }: { label: string; ok: boolean; value: string }) {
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
