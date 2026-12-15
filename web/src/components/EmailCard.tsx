import { useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import {
  Ban,
  CalendarClock,
  Check,
  ChevronDown,
  ChevronUp,
  LoaderCircle,
  ExternalLink,
  Gift,
  Lightbulb,
  Mail,
  MailCheck,
  MailQuestion,
  MessageSquare,
  Paperclip,
  PenLine,
  Send,
  Sparkles,
  Trash2,
  UserRound,
  type LucideIcon,
} from 'lucide-react';
import { Link } from 'react-router';
import type { FormEvent } from 'react';
import { api } from '../api/client';
import type { EmailKind } from '../api/generated/EmailKind';
import type { EmailView } from '../api/generated/EmailView';
import type { ReplyDraft } from '../api/generated/ReplyDraft';
import { timeAgo } from '../lib/format';
import { EMAIL_KIND_LABEL } from '../lib/labels';

export const EMAIL_ICON: Record<EmailKind, LucideIcon> = {
  confirmation: MailCheck,
  rejection: Ban,
  interview: CalendarClock,
  question: MailQuestion,
  offer: Gift,
  other: Mail,
};

function jobOf(email: EmailView): string | null {
  return [email.jobTitle, email.company].filter(Boolean).join(' @ ') || null;
}

/** "Jane Doe <jane@x.com>" → "Jane Doe" */
function senderName(sender: string): string {
  const name = sender.replace(/<[^>]*>/, '').replace(/"/g, '').trim();
  return name || sender;
}

/** Mail that waits for the user, on the Needs you page. */
export function EmailCard({ email }: { email: EmailView }) {
  const queryClient = useQueryClient();
  const settle = (open: EmailView[]) => {
    queryClient.setQueryData(['mail', 'open'], open);
    queryClient.invalidateQueries({ queryKey: ['mail'] });
    if (email.jobId !== null) queryClient.invalidateQueries({ queryKey: ['job', email.jobId] });
  };
  const done = useMutation({ mutationFn: () => api.emailDone(email.id), onSuccess: settle });
  const reply = useMutation({
    mutationFn: (instruction: string) => api.replyEmail(email.id, instruction),
    onSuccess: (open) => {
      settle(open);
      setAsking(false);
      setInstruction('');
    },
  });
  const [reading, setReading] = useState(false);
  const [asking, setAsking] = useState(false);
  const [instruction, setInstruction] = useState('');
  const Icon = EMAIL_ICON[email.kind];
  const job = jobOf(email);
  const writing = email.replyStatus === 'queued' || email.replyStatus === 'running';
  const draft = email.replyDraft;
  // The reply task reports by events; poll as well while it works.
  useQuery({
    queryKey: ['mail', 'open'],
    queryFn: api.openEmails,
    refetchInterval: writing ? 5000 : false,
    enabled: writing,
  });
  const ask = (e: FormEvent) => {
    e.preventDefault();
    reply.mutate(instruction.trim());
  };

  return (
    <div className={`request-card email ${email.kind}`}>
      <div className="request-head">
        <Icon size={16} />
        <strong>{EMAIL_KIND_LABEL[email.kind]}</strong>
        <span className="muted small">· {job ?? senderName(email.sender)}</span>
        <span className="muted small request-until">{timeAgo(email.receivedAt)}</span>
      </div>
      <p className="email-subject">
        <span className="muted small">{senderName(email.sender)}:</span> {email.subject}
      </p>
      <p>{email.summary}</p>
      {email.hasDraft && (
        <p className="muted small">
          <PenLine size={12} /> A reply draft is in your drafts folder. Check it, fill in the gaps and send it.
        </p>
      )}
      {writing && (
        <p className="muted small">
          <LoaderCircle size={12} className="spin" /> Questr is writing {draft ? 'a new version of the' : 'a'} reply…
        </p>
      )}
      {email.replyStatus === 'failed' && !draft && (
        <p className="error small">No reply suggested: {email.replyError ?? 'unknown error'}</p>
      )}
      {draft && !writing && <ReplyDraftView email={email} draft={draft} onChange={() => setAsking(true)} />}
      <div className="request-actions">
        {!draft && (
          <button className="primary" disabled={writing} onClick={() => setAsking(!asking)}>
            <Sparkles size={14} /> Suggest a reply
          </button>
        )}
        <button onClick={() => setReading(!reading)}>
          {reading ? <ChevronUp size={14} /> : <ChevronDown size={14} />} {reading ? 'Hide the mail' : 'Read the mail'}
        </button>
        {email.webUrl && (
          <a className="button" href={email.webUrl} target="_blank" rel="noreferrer">
            <ExternalLink size={14} /> Open in Gmail
          </a>
        )}
        {email.jobId !== null && (
          <Link className="button quiet" to={`/jobs?job=${email.jobId}`}>
            Open the job
          </Link>
        )}
        <button className="quiet" onClick={() => done.mutate()} disabled={done.isPending || writing} title="You answer it yourself; it leaves this list">
          <UserRound size={14} /> I'll do it myself
        </button>
        <button className="quiet" onClick={() => done.mutate()} disabled={done.isPending || writing} title="Already answered; it leaves this list">
          <Check size={14} /> Already done
        </button>
      </div>
      {asking && !writing && (
        <form className="reply-form" onSubmit={ask}>
          <textarea
            autoFocus
            rows={3}
            value={instruction}
            onChange={(e) => setInstruction(e.target.value)}
            placeholder={
              draft
                ? 'What should change? For example "shorter", "more formal" or "say I can start in March". Leave it empty and Questr improves it.'
                : 'What should the answer say? For example "Send my certificates again" or "Tuesday 10:00 works for me". Leave it empty and Questr suggests one.'
            }
          />
          <div className="request-actions">
            <button className="primary" type="submit" disabled={reply.isPending}>
              <Sparkles size={14} /> {draft ? 'Rewrite it' : 'Suggest a reply'}
            </button>
            <button type="button" className="quiet" onClick={() => setAsking(false)}>
              Cancel
            </button>
            <span className="muted small">Nothing is sent yet: you read the reply first.</span>
          </div>
        </form>
      )}
      {reading && <MailText id={email.id} />}
      {(done.error ?? reply.error) && <p className="error small">{(done.error ?? reply.error)?.message}</p>}
    </div>
  );
}

/** The reply Questr suggests: editable, with its tips; sent only by the
 * user's click. */
function ReplyDraftView({ email, draft, onChange }: { email: EmailView; draft: ReplyDraft; onChange: () => void }) {
  const queryClient = useQueryClient();
  const [subject, setSubject] = useState(draft.subject);
  const [text, setText] = useState(draft.text);
  // A new version from Questr replaces the edits.
  const [shown, setShown] = useState(draft);
  if (shown !== draft && (shown.text !== draft.text || shown.subject !== draft.subject)) {
    setShown(draft);
    setSubject(draft.subject);
    setText(draft.text);
  }
  const settle = (open: EmailView[]) => {
    queryClient.setQueryData(['mail', 'open'], open);
    queryClient.invalidateQueries({ queryKey: ['mail'] });
    if (email.jobId !== null) queryClient.invalidateQueries({ queryKey: ['job', email.jobId] });
  };
  const send = useMutation({ mutationFn: () => api.sendReply(email.id, subject, text), onSuccess: settle });
  const discard = useMutation({ mutationFn: () => api.discardReply(email.id), onSuccess: settle });
  const gaps = /\[[^\]]+\]/.test(text);
  const error = send.error ?? discard.error;

  return (
    <div className="reply-draft">
      <p className="muted small">
        Suggested reply to {draft.to.join(', ')}
        {draft.cc.length > 0 && <>, cc {draft.cc.join(', ')}</>}
      </p>
      <input value={subject} onChange={(e) => setSubject(e.target.value)} aria-label="Subject" />
      <textarea rows={Math.min(16, Math.max(6, text.split('\n').length + 2))} value={text} onChange={(e) => setText(e.target.value)} aria-label="Text" />
      {draft.signature.length > 0 && <pre className="reply-signature muted small">{draft.signature.join('\n')}</pre>}
      {draft.attachments.length > 0 && (
        <p className="small">
          <Paperclip size={12} /> {draft.attachments.join(', ')}
        </p>
      )}
      {draft.tips.length > 0 && (
        <ul className="reply-tips small">
          {draft.tips.map((tip) => (
            <li key={tip}>
              <Lightbulb size={12} /> {tip}
            </li>
          ))}
        </ul>
      )}
      <div className="request-actions">
        <button
          className="primary"
          disabled={send.isPending || !subject.trim() || !text.trim()}
          onClick={() =>
            (!gaps || window.confirm('The text still has a gap in [brackets]. Send it anyway?')) && send.mutate()
          }
        >
          <Send size={14} /> {send.isPending ? 'Sending…' : 'Send'}
        </button>
        <button onClick={onChange} disabled={send.isPending}>
          <MessageSquare size={14} /> Ask for changes
        </button>
        <button className="quiet" onClick={() => discard.mutate()} disabled={send.isPending || discard.isPending}>
          <Trash2 size={14} /> Discard
        </button>
      </div>
      {error && <p className="error small">{error.message}</p>}
    </div>
  );
}

/** A saved mail's full text, read from the mailbox. */
function MailText({ id }: { id: number }) {
  const message = useQuery({ queryKey: ['mail', 'message', id], queryFn: () => api.emailMessage(id), staleTime: Infinity });
  if (message.isPending) {
    return (
      <p className="muted small">
        <LoaderCircle size={12} className="spin" /> Reading the mail…
      </p>
    );
  }
  if (message.error) return <p className="error small">{message.error.message}</p>;
  const m = message.data;
  return (
    <div className="mail-text">
      <p className="small muted">
        From {m.from}
        <br />
        To {m.to}
        {m.cc && (
          <>
            <br />
            Cc {m.cc}
          </>
        )}
        <br />
        {new Date(m.receivedAt * 1000).toLocaleString()} · {m.subject}
      </p>
      <pre>{m.text.trim() || '(no text)'}</pre>
      {m.attachments.length > 0 && <p className="small muted">Attachments: {m.attachments.join(', ')}</p>}
    </div>
  );
}

/** One mail in a list: on a job, or the latest ones on the Email card. */
export function EmailRow({ email, showJob = false }: { email: EmailView; showJob?: boolean }) {
  const [reading, setReading] = useState(false);
  const Icon = EMAIL_ICON[email.kind];
  const job = showJob ? jobOf(email) : null;
  return (
    <div className={`email-row ${email.kind}`}>
      <Icon size={14} className="email-icon" />
      <div className="list-main">
        <div>
          <strong className="small">{EMAIL_KIND_LABEL[email.kind]}</strong>
          {job && <span className="muted small"> · {job}</span>}
          <span className="muted small"> · {timeAgo(email.receivedAt)}</span>
          {email.status === 'open' && <span className="pill email-open">waits for you</span>}
        </div>
        <p className="small">{email.summary}</p>
        {reading && <MailText id={email.id} />}
      </div>
      <button
        className="quiet icon"
        onClick={() => setReading(!reading)}
        title={reading ? 'Hide the mail' : `Read "${email.subject}"`}
        aria-expanded={reading}
      >
        {reading ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
      </button>
      {email.webUrl && (
        <a className="quiet icon button" href={email.webUrl} target="_blank" rel="noreferrer" title={`Open "${email.subject}" in Gmail`}>
          <ExternalLink size={13} />
        </a>
      )}
    </div>
  );
}
