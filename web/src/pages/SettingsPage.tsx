import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { api } from '../api/client';
import type { ApprovalMode } from '../api/generated/ApprovalMode';
import type { Approvals } from '../api/generated/Approvals';
import type { ResourceOverrides } from '../api/generated/ResourceOverrides';
import type { Settings } from '../api/generated/Settings';
import type { SettingsView } from '../api/generated/SettingsView';
import { PageHeader } from '../components/Page';
import { formatBytes } from '../lib/format';

const RESOURCES: { key: keyof ResourceOverrides; label: string; hint: string; max: number }[] = [
  { key: 'workers', label: 'Workers', hint: 'Jobs handled at the same time.', max: 16 },
  { key: 'parallelSteps', label: 'Parallel steps per job', hint: 'For example cover letter and CV at once.', max: 4 },
  { key: 'browserSlots', label: 'Browser slots', hint: 'Steps that may use the browser at once.', max: 8 },
];

const APPROVALS: { key: keyof Approvals; label: string }[] = [
  { key: 'scoreJobs', label: 'Search and score jobs' },
  { key: 'writeDocuments', label: 'Write cover letter and CV' },
  { key: 'gmailDrafts', label: 'Create Gmail drafts (Questr never sends mail)' },
  { key: 'submitApplications', label: 'Submit an application' },
];

const MODES: { value: ApprovalMode; label: string }[] = [
  { value: 'automatic', label: 'Automatic' },
  { value: 'ask', label: 'Ask me' },
  { value: 'never', label: 'Never' },
];

export function SettingsPage() {
  const query = useQuery({ queryKey: ['settings'], queryFn: api.settings });
  if (query.isPending) return <PageHeader title="Settings" description="Loading…" />;
  if (query.isError) return <p className="error">{query.error.message}</p>;
  // A new key after saving starts the form again from the saved settings.
  return <SettingsForm key={JSON.stringify(query.data.settings)} view={query.data} />;
}

function SettingsForm({ view }: { view: SettingsView }) {
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState<Settings>(view.settings);
  const save = useMutation({
    mutationFn: (settings: Settings) => api.saveSettings(settings),
    onSuccess: (saved) => queryClient.setQueryData(['settings'], saved),
  });

  const dirty = JSON.stringify(draft) !== JSON.stringify(view.settings);
  const set = (patch: Partial<Settings>) => setDraft({ ...draft, ...patch });
  const setResource = (key: keyof ResourceOverrides, value: number | null) =>
    set({ resources: { ...draft.resources, [key]: value } });

  return (
    <>
      <PageHeader
        title="Settings"
        description="Changes apply to the next run. No restart needed."
        actions={
          <>
                        <button className="quiet" disabled={!dirty} onClick={() => setDraft(view.settings)}>
              Discard
            </button>
            <button className="primary" disabled={!dirty || save.isPending} onClick={() => save.mutate(draft)}>
              Save
            </button>
          </>
        }
      />
      {save.isError && <p className="error">{save.error.message}</p>}

      <section className="card">
        <div className="card-head">
          <div>
            <h2>How much runs at once</h2>
            <p className="muted">
              Recommended for {formatBytes(view.memoryLimitBytes)} of memory. Leave a field empty to use the
              recommended value.
            </p>
          </div>
          <button
            className="quiet"
            onClick={() => set({ resources: { workers: null, parallelSteps: null, browserSlots: null } })}
          >
            Reset to recommended
          </button>
        </div>
        <div className="field-grid">
          {RESOURCES.map(({ key, label, hint, max }) => (
            <label key={key}>
              {label}
              <input
                type="number"
                min={1}
                max={max}
                placeholder={`${view.recommended[key]} (recommended)`}
                value={draft.resources[key] ?? ''}
                onChange={(e) => setResource(key, e.target.value === '' ? null : Number(e.target.value))}
              />
              <small className="muted">{hint}</small>
            </label>
          ))}
        </div>
      </section>

      <section className="card">
        <h2>Approvals</h2>
        <p className="muted">What the agent may do on its own, and what needs your OK first.</p>
        <div className="approval-list">
          {APPROVALS.map(({ key, label }) => (
            <div className="approval-row" key={key} id={key === 'gmailDrafts' ? 'gmail-approval' : undefined}>
              <span>{label}</span>
              <div className="segmented" role="radiogroup" aria-label={label}>
                {MODES.map((mode) => (
                  <button
                    key={mode.value}
                    role="radio"
                    aria-checked={draft.approvals[key] === mode.value}
                    className={draft.approvals[key] === mode.value ? 'selected' : ''}
                    onClick={() => set({ approvals: { ...draft.approvals, [key]: mode.value } })}
                  >
                    {mode.label}
                  </button>
                ))}
              </div>
            </div>
          ))}
        </div>
      </section>

      <section className="card">
        <h2>Job search</h2>
        <p className="muted">How often Questr searches your sources, and which found jobs get documents.</p>
        <div className="field-grid">
          <label>
            Search every, hours
            <input
              type="number"
              min={0}
              max={168}
              value={draft.search.intervalHours}
              onChange={(e) => set({ search: { ...draft.search, intervalHours: Number(e.target.value) } })}
            />
            <small className="muted">0 searches only when you press “Search now” on the Sources page.</small>
          </label>
          <label>
            Match from score
            <input
              type="number"
              min={0}
              max={100}
              value={draft.search.minScore}
              onChange={(e) => set({ search: { ...draft.search, minScore: Number(e.target.value) } })}
            />
            <small className="muted">
              Scored jobs from this score on are listed under Matches on the Jobs page.
            </small>
          </label>
        </div>
      </section>

      <section className="card">
        <h2>Limits</h2>
        <div className="field-grid">
          <label>
            Waiting tab, minutes
            <input
              type="number"
              min={5}
              max={1440}
              value={draft.waitingTabMinutes}
              onChange={(e) => set({ waitingTabMinutes: Number(e.target.value) })}
            />
            <small className="muted">
              A tab waiting for you is closed after this time, but only if another step needs its browser slot.
            </small>
          </label>
        </div>
      </section>
    </>
  );
}
