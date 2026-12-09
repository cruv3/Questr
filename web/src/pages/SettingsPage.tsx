import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { ArrowRight, Check, Palette, Sparkles } from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { ApprovalMode } from '../api/generated/ApprovalMode';
import type { ResourceOverrides } from '../api/generated/ResourceOverrides';
import type { Settings } from '../api/generated/Settings';
import type { SettingsView } from '../api/generated/SettingsView';
import { PageHeader } from '../components/Page';
import { formatBytes } from '../lib/format';
import { THEMES, setTheme, useTheme } from '../lib/theme';

const APPLY_MODES: { mode: ApprovalMode; label: string; hint: string }[] = [
  { mode: 'never', label: 'Off', hint: 'Questr applies only when you click Apply on a job.' },
  {
    mode: 'ask',
    label: 'After approval',
    hint: 'Questr writes cover letter and CV for good matches; you approve each application on Needs you.',
  },
  {
    mode: 'automatic',
    label: 'Automatic',
    hint: 'Questr writes the documents and applies to good matches by itself.',
  },
];

const RESOURCES: { key: keyof ResourceOverrides; label: string; hint: string; max: number }[] = [
  { key: 'workers', label: 'Workers', hint: 'Jobs handled at the same time.', max: 16 },
  { key: 'parallelSteps', label: 'Parallel steps per job', hint: 'For example cover letter and CV at once.', max: 4 },
  { key: 'browserSlots', label: 'Browser slots', hint: 'Steps that may use the browser at once.', max: 8 },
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

      <Appearance />

      <section className="card">
        <h2>Automation</h2>
        <p className="muted">
          What Questr does by itself with jobs that score at least {draft.search.minScore} (Job search → Match from
          score).
        </p>
        <div className="approval-list">
          <div className="approval-row">
            <div>
              <strong>Applying</strong>
              <p className="muted small">{APPLY_MODES.find((m) => m.mode === draft.approvals.applications)?.hint}</p>
            </div>
            <div className="segmented" role="radiogroup" aria-label="Applying">
              {APPLY_MODES.map((m) => (
                <button
                  key={m.mode}
                  role="radio"
                  aria-checked={draft.approvals.applications === m.mode}
                  className={draft.approvals.applications === m.mode ? 'selected' : ''}
                  onClick={() => set({ approvals: { ...draft.approvals, applications: m.mode } })}
                >
                  {m.label}
                </button>
              ))}
            </div>
          </div>
          {draft.approvals.applications === 'automatic' && (
            <div className="approval-row">
              <div>
                <strong>Applications per day, at most</strong>
                <p className="muted small">
                  Empty or 0: no limit. Above the limit, jobs wait for your approval on Needs you.
                </p>
              </div>
              <input
                type="number"
                min={0}
                max={500}
                style={{ width: 110 }}
                placeholder="No limit"
                value={draft.approvals.applyPerDay || ''}
                onChange={(e) =>
                  set({ approvals: { ...draft.approvals, applyPerDay: e.target.value === '' ? 0 : Number(e.target.value) } })
                }
              />
            </div>
          )}
          <div className="approval-row">
            <div>
              <strong>Replies to employers</strong>
              <p className="muted small">
                Always with you: mail from employers waits on Needs you. Tell Questr what to answer (for example
                “send my certificates again”), or answer it yourself.
              </p>
            </div>
          </div>
        </div>
      </section>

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

      <section className="card setup-settings-card">
        <div className="setup-settings-copy">
          <div className="setup-card-icon"><Sparkles size={17} /></div>
          <div>
            <h2>Setup</h2>
            <p className="muted">
              Your profile and search, a few example jobs to rate, and a sample CV and cover letter. Run it again any
              time to tune what Questr looks for and how it writes.
            </p>
          </div>
        </div>
        <Link className="button primary" to="/setup">Open setup <ArrowRight size={14} /></Link>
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

/** Stored in this browser right away; not part of the saved settings. */
function Appearance() {
  const theme = useTheme();
  return (
    <section className="card">
      <div className="setup-settings-copy">
        <div className="setup-card-icon">
          <Palette size={17} />
        </div>
        <div>
          <h2>Appearance</h2>
          <p className="muted">Colors for this browser. Applies right away.</p>
        </div>
      </div>
      <div className="theme-picker" role="radiogroup" aria-label="Theme">
        {THEMES.map((t) => (
          <button
            key={t.id}
            role="radio"
            aria-checked={theme === t.id}
            className={`theme-option ${theme === t.id ? 'selected' : ''}`}
            onClick={() => setTheme(t.id)}
          >
            <span className="theme-swatch">
              {t.swatch.map((c, i) => (
                <span key={i} style={{ background: c }} />
              ))}
            </span>
            <strong>
              {t.label} {theme === t.id && <Check size={14} />}
            </strong>
            <small>{t.hint}</small>
          </button>
        ))}
      </div>
    </section>
  );
}
