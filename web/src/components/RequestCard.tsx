import { useState } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { Check, Globe, KeyRound, MessageCircleQuestion, ScanEye, ShieldQuestion, X } from 'lucide-react';
import { Link } from 'react-router';
import { api } from '../api/client';
import type { RequestKind } from '../api/generated/RequestKind';
import type { UserRequest } from '../api/generated/UserRequest';
import { REQUEST_LABEL, shortUrl } from '../lib/labels';

const ICON: Record<RequestKind, typeof KeyRound> = {
  login: KeyRound,
  captcha: ShieldQuestion,
  question: MessageCircleQuestion,
  check: ScanEye,
};

const DONE_LABEL: Record<RequestKind, string> = {
  login: "I'm logged in, continue",
  captcha: 'Solved, continue',
  question: 'Answer',
  check: "Done, I've checked it",
};

/** Something an agent waits for. `inBrowser`: shown next to the live view. */
export function RequestCard({ request, inBrowser = false }: { request: UserRequest; inBrowser?: boolean }) {
  const queryClient = useQueryClient();
  const [text, setText] = useState('');
  const [remember, setRemember] = useState(request.remember);
  const answer = useMutation({
    mutationFn: (cancel: boolean) =>
      api.answerRequest(request.id, cancel ? { cancel: true } : request.kind === 'question' ? { text, remember } : { text }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ['requests'] }),
  });
  const Icon = ICON[request.kind];
  const isQuestion = request.kind === 'question';
  const until = new Date(Number(request.expiresAt) * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  const job = [request.jobTitle, request.company].filter(Boolean).join(' @ ') || `Job ${request.jobId}`;

  return (
    <div className={`request-card ${request.kind}`}>
      <div className="request-head">
        <Icon size={16} />
        <strong>{REQUEST_LABEL[request.kind]}</strong>
        <span className="muted small">· {job}</span>
        <span className="muted small request-until" title="The agent stops waiting then">
          waits until {until}
        </span>
      </div>
      <p>{request.message}</p>
      {request.url && !isQuestion && <p className="muted small">{shortUrl(request.url)}</p>}
      {inBrowser && request.kind === 'login' && (
        <p className="muted small">
          You can save or use a login below the address bar on supported sites. Keep passwords out of the note.
        </p>
      )}
      <form
        className="request-actions"
        onSubmit={(e) => {
          e.preventDefault();
          answer.mutate(false);
        }}
      >
        {isQuestion ? (
          <input value={text} onChange={(e) => setText(e.target.value)} placeholder="Your answer" autoFocus={inBrowser} />
        ) : (
          <input value={text} onChange={(e) => setText(e.target.value)} placeholder="Note for the agent (optional)" />
        )}
        <button className="primary" type="submit" disabled={answer.isPending || (isQuestion && !text.trim())}>
          <Check size={14} /> {DONE_LABEL[request.kind]}
        </button>
        {!inBrowser && !isQuestion && (
          <Link className="button" to={`/browser${request.targetId ? `?tab=${encodeURIComponent(request.targetId)}` : ''}`}>
            <Globe size={14} /> Open the browser
          </Link>
        )}
        <button
          type="button"
          className="quiet danger"
          disabled={answer.isPending}
          onClick={() => window.confirm('Stop this application? Nothing will be submitted.') && answer.mutate(true)}
          title="Stop this application; nothing is submitted"
        >
          <X size={14} /> Cancel application
        </button>
      </form>
      {isQuestion && (
        <label className="request-remember small">
          <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} /> Remember for other
          applications{' '}
          <span className="muted">(saved answers are on the Profile page)</span>
        </label>
      )}
      {answer.error && <p className="error small">{answer.error.message}</p>}
    </div>
  );
}
