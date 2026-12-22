import { useRef, useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Check, ExternalLink, FileText, MessageSquare, PenLine, Shrink, Sparkles, Upload } from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { Profile } from '../api/generated/Profile';
import type { ExtraDocument } from '../api/generated/ExtraDocument';
import { fileSize, FORM_LIMIT_BYTES } from '../components/DocumentChange';
import { PageHeader } from '../components/Page';
import { SiteLogins } from '../components/SiteLogins';
import { SignaturePad, type SignaturePadHandle } from '../components/SignaturePad';
import { timeAgo } from '../lib/format';

export function ProfilePage() {
  const profile = useQuery({ queryKey: ['profile'], queryFn: api.profile });
  return (
    <>
      <PageHeader
        title="Profile"
        description="Manage job site logins, the facts agents use for your applications and your documents."
        actions={
          <>
            <Link className="button" to="/assistant">
              <MessageSquare size={15} /> Fill in with the Assistant
            </Link>
            <Link className="button primary" to="/ideas/improve">
              <Sparkles size={15} /> Improve with the Assistant
            </Link>
          </>
        }
      />
      <SiteLogins />
      {profile.isError && <p className="error">{profile.error.message}</p>}
      {profile.data && <ProfileForm initial={profile.data} />}
      <Signature />
      <ExtraDocuments />
      <SavedAnswers />
    </>
  );
}

/** The handwritten signature under cover letters and German CVs. */
function Signature() {
  const queryClient = useQueryClient();
  const signature = useQuery({ queryKey: ['profile', 'signature'], queryFn: api.signature });
  const pad = useRef<SignaturePadHandle | null>(null);
  const [signing, setSigning] = useState(false);
  const [hasInk, setHasInk] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const done = (view: Awaited<ReturnType<typeof api.signature>>, removed: boolean) => {
    queryClient.setQueryData(['profile', 'signature'], view);
    setSigning(false);
    setHasInk(false);
    const n = view.updatedDocuments;
    const parts = [
      removed ? 'Signature removed.' : 'Signature saved.',
      n > 0 ? `${n} document${n === 1 ? '' : 's'} not sent yet ${n === 1 ? 'was' : 'were'} updated.` : '',
      view.skippedDocuments > 0
        ? `${view.skippedDocuments} full CV${view.skippedDocuments === 1 ? '' : 's'} stayed as ${view.skippedDocuments === 1 ? 'it was' : 'they were'}: the signature would have added a page. ${view.skippedDocuments === 1 ? 'It gets' : 'They get'} it when written again.`
        : '',
    ];
    setNote(parts.filter(Boolean).join(' '));
  };
  const save = useMutation({
    mutationFn: async () => {
      const png = await pad.current?.exportPng();
      if (!png) throw new Error('Sign in the field first.');
      return api.saveSignature(png);
    },
    onSuccess: (view) => done(view, false),
  });
  const remove = useMutation({ mutationFn: api.deleteSignature, onSuccess: (view) => done(view, true) });
  const url = signature.data?.url;

  return (
    <section className="card">
      <h2>Signature</h2>
      <p className="muted">
        Sign once; Questr puts your signature above your name in every cover letter and next to place and date at the
        end of German CVs. Documents not sent yet are updated right away.
      </p>
      {signing ? (
        <>
          <div className="signature-field">
            <SignaturePad padRef={pad} onChange={setHasInk} />
            <span className="signature-line" aria-hidden />
          </div>
          <p className="muted small">Sign with the mouse, a pen or your finger, as you would on paper.</p>
          <div className="request-actions">
            <button className="primary" disabled={!hasInk || save.isPending} onClick={() => save.mutate()}>
              {save.isPending ? 'Saving…' : 'Save signature'}
            </button>
            <button className="quiet" disabled={!hasInk} onClick={() => pad.current?.clear()}>
              Clear
            </button>
            <button className="quiet" onClick={() => setSigning(false)}>
              Cancel
            </button>
          </div>
        </>
      ) : url ? (
        <>
          <div className="signature-preview">
            <img src={url} alt="Your signature" />
          </div>
          <div className="request-actions">
            <button onClick={() => { setNote(null); setSigning(true); }}>
              <PenLine size={14} /> Sign again
            </button>
            <button
              className="quiet danger"
              disabled={remove.isPending}
              onClick={() => window.confirm('Remove your signature from new documents?') && remove.mutate()}
            >
              Remove
            </button>
          </div>
        </>
      ) : (
        <div className="request-actions">
          <button className="primary" onClick={() => { setNote(null); setSigning(true); }}>
            <PenLine size={14} /> Sign now
          </button>
        </div>
      )}
      {note && <p className="muted small">{note}</p>}
      {(save.error || remove.error) && <p className="error">{(save.error ?? remove.error)?.message}</p>}
    </section>
  );
}

/** References, certificates and transcripts that go with every application. */
function ExtraDocuments() {
  const queryClient = useQueryClient();
  const docs = useQuery({ queryKey: ['profile', 'extras'], queryFn: api.extraDocuments });
  const [label, setLabel] = useState('');
  const [file, setFile] = useState<File | null>(null);
  // A new key empties the file input after an upload.
  const [inputKey, setInputKey] = useState(0);
  const done = (list: Awaited<ReturnType<typeof api.extraDocuments>>) =>
    queryClient.setQueryData(['profile', 'extras'], list);
  const upload = useMutation({
    mutationFn: () => api.uploadExtraDocument(label, file!),
    onSuccess: (list) => {
      done(list);
      setLabel('');
      setFile(null);
      setInputKey((k) => k + 1);
    },
  });
  const remove = useMutation({ mutationFn: api.deleteExtraDocument, onSuccess: done });
  const make = useMutation({ mutationFn: api.makeSmallCopy, onSuccess: done });
  const approve = useMutation({ mutationFn: api.approveSmallCopy, onSuccess: done });
  const discard = useMutation({ mutationFn: api.discardSmallCopy, onSuccess: done });
  const copyBusy = make.isPending || approve.isPending || discard.isPending;
  const copyError = make.error ?? approve.error ?? discard.error;
  const list = docs.data ?? [];

  return (
    <section className="card">
      <h2>Extra documents</h2>
      <p className="muted">
        Job references, degree certificates, transcripts of grades. The agent adds them to every application whose
        form or email can take them, also when the posting calls them optional. PDF only, up to 10 MB each. For
        a file above 2 MB Questr makes a smaller copy for forms with that limit; it is used once you approved it.
      </p>
      {list.length === 0 ? (
        <p className="muted small">None yet.</p>
      ) : (
        <div className="saved-answers">
          {list.map((d) => (
            <div key={d.id}>
              <div className="saved-answer-row">
                <FileText size={15} />
                <span>
                  {d.label}{' '}
                  <span className="muted small">
                    · {d.fileName} · {fileSize(d.size)}
                  </span>
                </span>
                <a className="button quiet small-button" href={d.url} target="_blank" rel="noreferrer">
                  <ExternalLink size={14} /> Open
                </a>
                <button
                  className="quiet danger small-button"
                  disabled={remove.isPending}
                  onClick={() => window.confirm(`Delete "${d.label}"?`) && remove.mutate(d.id)}
                >
                  Delete
                </button>
              </div>
              <SmallCopyRow
                doc={d}
                busy={copyBusy}
                onMake={() => make.mutate(d.id)}
                onApprove={() => approve.mutate(d.id)}
                onDiscard={() => discard.mutate(d.id)}
              />
            </div>
          ))}
        </div>
      )}
      <form
        className="request-actions"
        onSubmit={(e) => {
          e.preventDefault();
          if (file) upload.mutate();
        }}
      >
        <input
          value={label}
          onChange={(e) => setLabel(e.target.value)}
          placeholder='What it is, e.g. "Reference letter Acme GmbH" or "Master certificate"'
        />
        <input
          key={inputKey}
          type="file"
          accept="application/pdf,.pdf"
          onChange={(e) => setFile(e.target.files?.[0] ?? null)}
        />
        <button className="primary" type="submit" disabled={!file || upload.isPending}>
          <Upload size={14} /> {upload.isPending ? 'Uploading…' : 'Upload'}
        </button>
      </form>
      {(upload.error || remove.error || copyError) && (
        <p className="error">{(upload.error ?? remove.error ?? copyError)?.message}</p>
      )}
    </section>
  );
}

/** The smaller copy of a document above 2 MB: open it, then let the agent
 * use it, or throw it away. */
function SmallCopyRow({
  doc,
  busy,
  onMake,
  onApprove,
  onDiscard,
}: {
  doc: ExtraDocument;
  busy: boolean;
  onMake: () => void;
  onApprove: () => void;
  onDiscard: () => void;
}) {
  if (!doc.tooLarge) return null;
  const small = doc.small;
  if (!small) {
    return (
      <div className="small-copy">
        <span className="muted small">Above 2 MB: many forms refuse it.</span>
        <button className="quiet small-button" onClick={onMake} disabled={busy}>
          <Shrink size={14} /> Make a smaller copy
        </button>
      </div>
    );
  }
  return (
    <div className="small-copy">
      <span className="muted small">
        Smaller copy for forms with a 2 MB limit · {fileSize(small.size)}
        {small.size > FORM_LIMIT_BYTES && ' (still too large)'} · {small.approved ? 'in use' : 'check it first'}
      </span>
      <a className="button quiet small-button" href={small.url} target="_blank" rel="noreferrer">
        <ExternalLink size={14} /> Open
      </a>
      {!small.approved && (
        <button className="small-button" onClick={onApprove} disabled={busy}>
          <Check size={14} /> Use it
        </button>
      )}
      <button className="quiet small-button" onClick={onDiscard} disabled={busy}>
        {small.approved ? 'Stop using it' : 'Discard'}
      </button>
    </div>
  );
}

/** Answers to form questions the agent asked while applying. */
function SavedAnswers() {
  const queryClient = useQueryClient();
  const answers = useQuery({ queryKey: ['answers'], queryFn: api.answers });
  const [editing, setEditing] = useState<{ id: number; text: string } | null>(null);
  const done = (list: Awaited<ReturnType<typeof api.answers>>) => {
    queryClient.setQueryData(['answers'], list);
    setEditing(null);
  };
  const update = useMutation({
    mutationFn: ({ id, text }: { id: number; text: string }) => api.updateAnswer(id, text),
    onSuccess: done,
  });
  const remove = useMutation({ mutationFn: api.deleteAnswer, onSuccess: done });
  const list = answers.data ?? [];

  return (
    <section className="card">
      <h2>Saved answers</h2>
      <p className="muted">
        Answers to application form questions that are not in your profile, such as notice period or salary. The
        agent asked them once and uses them for later forms.
      </p>
      {list.length === 0 ? (
        <p className="muted small">None yet.</p>
      ) : (
        <div className="saved-answers">
          {list.map((a) => (
            <div key={a.id} className="saved-answer">
              <div className="muted small">{a.question}</div>
              {editing?.id === a.id ? (
                <form
                  className="request-actions"
                  onSubmit={(e) => {
                    e.preventDefault();
                    update.mutate(editing);
                  }}
                >
                  <input
                    autoFocus
                    value={editing.text}
                    onChange={(e) => setEditing({ id: a.id, text: e.target.value })}
                  />
                  <button className="primary" type="submit" disabled={update.isPending || !editing.text.trim()}>
                    Save
                  </button>
                  <button type="button" className="quiet" onClick={() => setEditing(null)}>
                    Cancel
                  </button>
                </form>
              ) : (
                <div className="saved-answer-row">
                  <span>{a.answer}</span>
                  <button className="quiet small-button" onClick={() => setEditing({ id: a.id, text: a.answer })}>
                    Edit
                  </button>
                  <button
                    className="quiet danger small-button"
                    disabled={remove.isPending}
                    onClick={() => window.confirm('Delete this answer?') && remove.mutate(a.id)}
                  >
                    Delete
                  </button>
                </div>
              )}
            </div>
          ))}
        </div>
      )}
      {(update.error || remove.error) && <p className="error">{(update.error ?? remove.error)?.message}</p>}
    </section>
  );
}

/** CVs for no particular job, made by the Assistant. */
function GeneralCvs() {
  const cvs = useQuery({ queryKey: ['profile', 'cvs'], queryFn: api.generalCvs });
  const [shown, setShown] = useState<number | null>(null);
  const list = cvs.data ?? [];
  const cv = list.find((c) => c.id === shown) ?? list[0];
  return (
    <section className="card">
      <h2>General CV</h2>
      {!cv ? (
        <p className="muted">
          A CV for no particular job, for example for recruiters or job fairs.{' '}
          <Link to="/assistant">Ask the Assistant</Link> to make one from your profile.
        </p>
      ) : (
        <div className="doc-bar">
          {list.length > 1 ? (
            <select value={cv.id} onChange={(e) => setShown(Number(e.target.value))}>
              {list.map((c) => (
                <option key={c.id} value={c.id}>
                  Version {c.version} · {timeAgo(c.createdAt)}
                </option>
              ))}
            </select>
          ) : (
            <span className="muted">
              Version {cv.version} · {timeAgo(cv.createdAt)}
            </span>
          )}
          <span className="muted small">
            {cv.pages} page{cv.pages === 1 ? '' : 's'}
          </span>
          <a className="button quiet" href={cv.url} target="_blank" rel="noreferrer">
            <ExternalLink size={14} /> Open PDF
          </a>
        </div>
      )}
    </section>
  );
}

function ProfileForm({ initial }: { initial: Profile }) {
  const queryClient = useQueryClient();
  const [draft, setDraft] = useState(initial);
  // The profile the draft started from. The Assistant can change the
  // profile while this form is open.
  const [base, setBase] = useState(initial);
  const [stale, setStale] = useState(false);
  const save = useMutation({
    mutationFn: () => api.saveProfile(draft),
    onSuccess: (saved) => {
      setBase(saved);
      setStale(false);
      queryClient.setQueryData(['profile'], saved);
    },
  });
  const set = (patch: Partial<Profile>) => setDraft((d) => ({ ...d, ...patch }));
  const dirty = JSON.stringify(draft) !== JSON.stringify(base);
  if (JSON.stringify(initial) !== JSON.stringify(base)) {
    setBase(initial);
    if (dirty) setStale(true);
    else setDraft(initial);
  }
  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate();
  };

  return (
    <form onSubmit={submit}>
      <section className="card">
        <h2>Contact</h2>
        <div className="field-grid">
          <label>
            Name
            <input value={draft.name} onChange={(e) => set({ name: e.target.value })} />
          </label>
          <label>
            Email
            <input type="email" value={draft.email} onChange={(e) => set({ email: e.target.value })} />
          </label>
          <label>
            Phone
            <input value={draft.phone} onChange={(e) => set({ phone: e.target.value })} />
          </label>
          <label>
            Address
            <input
              value={draft.address}
              onChange={(e) => set({ address: e.target.value })}
              placeholder="City, or full address"
            />
          </label>
        </div>
        <label className="field">
          Links
          <textarea
            rows={2}
            value={draft.links}
            onChange={(e) => set({ links: e.target.value })}
            placeholder="One per line: website, LinkedIn, GitHub"
          />
        </label>
      </section>

      <section className="card">
        <h2>Master CV</h2>
        <p className="muted">
          Every job, degree, project and skill, with dates and results. Each tailored CV is built from this text,
          so more detail here means better documents. Plain text or Markdown.
        </p>
        <textarea
          className="big"
          rows={18}
          value={draft.masterCv}
          onChange={(e) => set({ masterCv: e.target.value })}
        />
      </section>

      <GeneralCvs />

      <section className="card">
        <h2>Preferences and style</h2>
        <label className="field">
          What you are looking for
          <textarea
            rows={4}
            value={draft.preferences}
            onChange={(e) => set({ preferences: e.target.value })}
            placeholder="Roles, places, remote or on-site, salary, and what you never want."
          />
          <small className="muted">Used for the score.</small>
        </label>
        <label className="field">
          Writing style
          <textarea
            rows={3}
            value={draft.writingStyle}
            onChange={(e) => set({ writingStyle: e.target.value })}
            placeholder='For example "short and direct, not too formal".'
          />
          <small className="muted">Used for cover letters.</small>
        </label>
      </section>

      <div className="save-bar">
        {stale && dirty && (
          <span className="error">
            The profile was changed meanwhile (for example by the Assistant). Saving overwrites that change.
          </span>
        )}
        {save.isError && <span className="error">{save.error.message}</span>}
        {save.isSuccess && !dirty && <span className="muted">Saved.</span>}
        <button className="primary" type="submit" disabled={!dirty || save.isPending}>
          {save.isPending ? 'Saving…' : 'Save profile'}
        </button>
      </div>
    </form>
  );
}
