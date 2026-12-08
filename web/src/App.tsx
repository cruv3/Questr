import { Navigate, Route, Routes } from 'react-router';
import { AppLayout } from './layout/AppLayout';
import { ActivityPage } from './pages/ActivityPage';
import { AssistantPage } from './pages/AssistantPage';
import { JobsPage } from './pages/JobsPage';
import { NeedsYouPage } from './pages/NeedsYouPage';
import { ProfilePage } from './pages/ProfilePage';
import { SettingsPage } from './pages/SettingsPage';
import { SourcesPage } from './pages/SourcesPage';
import { WorkerPage } from './pages/WorkerPage';

export function App() {
  return (
    <Routes>
      <Route element={<AppLayout />}>
        <Route index element={<Navigate to="/activity" replace />} />
        <Route path="needs-you" element={<NeedsYouPage />} />
        <Route path="activity" element={<ActivityPage />} />
        <Route path="activity/:runId" element={<WorkerPage />} />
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
