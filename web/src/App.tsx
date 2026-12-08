import { useQuery } from '@tanstack/react-query';
import { Navigate, Route, Routes } from 'react-router';
import { api } from './api/client';
import { AuthPage } from './auth/AuthPage';
import { AppLayout } from './layout/AppLayout';
import { ActivityPage } from './pages/ActivityPage';
import { AssistantPage } from './pages/AssistantPage';
import { JobsPage } from './pages/JobsPage';
import { NeedsYouPage } from './pages/NeedsYouPage';
import { ProfilePage } from './pages/ProfilePage';
import { SettingsPage } from './pages/SettingsPage';
import { SourcesPage } from './pages/SourcesPage';

export function App() {
  const auth = useQuery({ queryKey: ['auth'], queryFn: api.authState });

  if (auth.isPending) return <div className="center-screen muted">Loading…</div>;
  if (auth.isError) {
    return <div className="center-screen error">Cannot reach the Questr server: {auth.error.message}</div>;
  }
  if (!auth.data.authenticated) return <AuthPage setupRequired={auth.data.setupRequired} />;

  return (
    <Routes>
      <Route element={<AppLayout />}>
        <Route index element={<Navigate to="/activity" replace />} />
        <Route path="needs-you" element={<NeedsYouPage />} />
        <Route path="activity" element={<ActivityPage />} />
        <Route path="jobs" element={<JobsPage />} />
        <Route path="sources" element={<SourcesPage />} />
        <Route path="assistant" element={<AssistantPage />} />
        <Route path="profile" element={<ProfilePage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="*" element={<Navigate to="/activity" replace />} />
      </Route>
    </Routes>
  );
}
