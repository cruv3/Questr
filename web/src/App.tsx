import { Navigate, Route, Routes } from 'react-router';
import { AppLayout } from './layout/AppLayout';
import { ActivityPage } from './pages/ActivityPage';
import { AssistantPage } from './pages/AssistantPage';
import { BrowserPage } from './pages/BrowserPage';
import { IdeasPage } from './pages/IdeasPage';
import { ImprovePage } from './pages/ImprovePage';
import { JobsPage } from './pages/JobsPage';
import { LogsPage } from './pages/LogsPage';
import { NeedsYouPage } from './pages/NeedsYouPage';
import { ProfilePage } from './pages/ProfilePage';
import { SettingsPage } from './pages/SettingsPage';
import { HomeRedirect, SetupPage } from './pages/SetupPage';
import { SourcesPage } from './pages/SourcesPage';
import { WorkerPage } from './pages/WorkerPage';

export function App() {
  return (
    <Routes>
      <Route element={<AppLayout />}>
        <Route index element={<HomeRedirect />} />
        <Route path="setup" element={<SetupPage />} />
        <Route path="needs-you" element={<NeedsYouPage />} />
        <Route path="activity" element={<ActivityPage />} />
        <Route path="activity/:runId" element={<WorkerPage />} />
        <Route path="jobs" element={<JobsPage />} />
        <Route path="sources" element={<SourcesPage />} />
        <Route path="browser" element={<BrowserPage />} />
        <Route path="assistant" element={<AssistantPage />} />
        <Route path="ideas" element={<IdeasPage />} />
        <Route path="ideas/improve" element={<ImprovePage />} />
        <Route path="calibration" element={<Navigate to="/setup" replace />} />
        <Route path="profile" element={<ProfilePage />} />
        <Route path="settings" element={<SettingsPage />} />
        <Route path="logs" element={<LogsPage />} />
        <Route path="*" element={<Navigate to="/activity" replace />} />
      </Route>
    </Routes>
  );
}
