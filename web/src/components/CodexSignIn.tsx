import { useEffect, useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { Check, Copy, ExternalLink, KeyRound, LoaderCircle, LogIn } from 'lucide-react';
import { api } from '../api/client';
import type { CodexLoginView } from '../api/generated/CodexLoginView';

/**
 * Signs Questr's AI (Codex) in from the browser: a ChatGPT account through a
 * one-time code, or an OpenAI API key. Shown while Codex is not signed in.
 */
export function CodexSignIn() {
  const queryClient = useQueryClient();
  const [showKey, setShowKey] = useState(false);
  const [key, setKey] = useState('');
  const [copied, setCopied] = useState(false);
  const login = useQuery({
    queryKey: ['codex-login'],
    queryFn: api.codexLogin,
    refetchInterval: (q) => (waiting(q.state.data) ? 2000 : false),
  });
  const onView = (view: CodexLoginView) => {
    queryClient.setQueryData(['codex-login'], view);
    if (view.state === 'done') queryClient.invalidateQueries({ queryKey: ['status'] });
  };
  const start = useMutation({ mutationFn: api.startCodexLogin, onSuccess: onView });
  const cancel = useMutation({ mutationFn: api.cancelCodexLogin, onSuccess: onView });
  const apiKey = useMutation({ mutationFn: () => api.codexApiKey(key), onSuccess: onView });

  const view = login.data;
  const done = view?.state === 'done';
  useEffect(() => {
    if (done) {
      queryClient.invalidateQueries({ queryKey: ['status'] });
      queryClient.resetQueries({ queryKey: ['codex-usage'] });
    }
  }, [done, queryClient]);

  const submitKey = (e: FormEvent) => {
    e.preventDefault();
    if (key.trim()) apiKey.mutate();
  };
  const copy = (code: string) => {
    void navigator.clipboard?.writeText(code).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  };

  return (
    <section className="card signin-card">
      <h2>
        <LogIn size={16} /> First: sign in Questr's AI
      </h2>
      <p className="muted">
        Questr's agents run on Codex by OpenAI. Sign in once with your ChatGPT account (Plus, Pro or a business plan).
        Until then Questr cannot search, score or write anything.
      </p>

      {view?.state === 'waiting' ? (
        <div className="signin-steps">
          <ol>
            <li>
              Open{' '}
              <a href={view.url} target="_blank" rel="noreferrer">
                {view.url} <ExternalLink size={12} />
              </a>{' '}
              and sign in to ChatGPT.
            </li>
            <li>
              Enter this code:
              <span className="signin-code">{view.code}</span>
              <button className="quiet small-button" onClick={() => copy(view.code)}>
                {copied ? <Check size={13} /> : <Copy size={13} />} {copied ? 'Copied' : 'Copy'}
              </button>
            </li>
            <li>Come back here. This page notices the sign-in on its own.</li>
          </ol>
          <p className="muted small">
            <LoaderCircle size={13} className="spin" /> Waiting for you… The code is valid until{' '}
            {new Date(view.expiresAt * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}. If
            ChatGPT says device codes are off, turn on “device code authorization” in ChatGPT's security settings.
          </p>
          <button className="quiet" onClick={() => cancel.mutate()} disabled={cancel.isPending}>
            Cancel
          </button>
        </div>
      ) : (
        <div className="signin-actions">
          <button className="primary" onClick={() => start.mutate()} disabled={start.isPending}>
            {start.isPending ? <LoaderCircle size={14} className="spin" /> : <LogIn size={14} />} Sign in with ChatGPT
          </button>
          <button className="quiet" onClick={() => setShowKey(!showKey)}>
            <KeyRound size={14} /> Use an OpenAI API key instead
          </button>
        </div>
      )}

      {view?.state === 'failed' && <p className="error small">{view.error}</p>}
      {start.error && <p className="error small">{start.error.message}</p>}

      {showKey && view?.state !== 'waiting' && (
        <form className="signin-key" onSubmit={submitKey}>
          <input
            type="password"
            placeholder="sk-…"
            value={key}
            onChange={(e) => setKey(e.target.value)}
            autoComplete="off"
          />
          <button type="submit" disabled={!key.trim() || apiKey.isPending}>
            {apiKey.isPending ? <LoaderCircle size={14} className="spin" /> : null} Save key
          </button>
          <span className="muted small">Billed by OpenAI per use. Stored in Questr's data folder.</span>
          {apiKey.error && <p className="error small">{apiKey.error.message}</p>}
        </form>
      )}
    </section>
  );
}

function waiting(view?: CodexLoginView) {
  return view?.state === 'waiting' || view?.state === 'starting';
}
