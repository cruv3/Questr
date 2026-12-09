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
  Mail,
  MailCheck,
  MailQuestion,
  MessageSquare,
  PenLine,
  type LucideIcon,
} from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { EmailKind } from '../api/generated/EmailKind';
import type { EmailView } from '../api/generated/EmailView';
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
  const done = useMutation({
    mutationFn: () => api.emailDone(email.id),
    onSuccess: (open) => {
      queryClient.setQueryData(['mail', 'open'], open);
      queryClient.invalidateQueries({ queryKey: ['mail'] });
      if (email.jobId !== null) queryClient.invalidateQueries({ queryKey: ['job', email.jobId] });
    },
  });
  const [reading, setReading] = useState(false);
  const Icon = EMAIL_ICON[email.kind];
  const job = jobOf(email);
  const prompt = `Write a reply draft to the mail "${email.subject}" from ${email.sender}.`;
  const assistant = `/assistant?${new URLSearchParams({
    ...(email.jobId !== null ? { job: String(email.jobId) } : {}),
    prompt,
  })}`;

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
      <div className="request-actions">
        <button className="primary" onClick={() => setReading(!reading)}>
          {reading ? <ChevronUp size={14} /> : <ChevronDown size={14} />} {reading ? 'Hide the mail' : 'Read the mail'}
        </button>
        {email.webUrl && (
          <a className="button" href={email.webUrl} target="_blank" rel="noreferrer">
            <ExternalLink size={14} /> Open in Gmail
          </a>
        )}
        {!email.hasDraft && email.needsReply && (
          <Link className="button" to={assistant}>
            <MessageSquare size={14} /> Reply with the Assistant
          </Link>
        )}
        {email.jobId !== null && (
          <Link className="button quiet" to={`/jobs?job=${email.jobId}`}>
            Open the job
          </Link>
        )}
        <button className="quiet" onClick={() => done.mutate()} disabled={done.isPending} title="Remove it from this list">
          <Check size={14} /> Done
        </button>
      </div>
      {reading && <MailText id={email.id} />}
      {done.error && <p className="error small">{done.error.message}</p>}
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
