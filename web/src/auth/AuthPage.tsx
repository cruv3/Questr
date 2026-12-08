import { useState, type FormEvent } from 'react';
import { useMutation, useQueryClient } from '@tanstack/react-query';
import { api } from '../api/client';
import { Logo } from '../layout/Logo';

/** First start: set the password with the setup code. Later: log in. */
export function AuthPage({ setupRequired }: { setupRequired: boolean }) {
  const queryClient = useQueryClient();
  const [setupCode, setSetupCode] = useState('');
  const [password, setPassword] = useState('');
  const [repeat, setRepeat] = useState('');
  const [localError, setLocalError] = useState<string | null>(null);

  const mutation = useMutation({
    mutationFn: () => (setupRequired ? api.setup({ setupCode, password }) : api.login({ password })),
    onSuccess: (status) => queryClient.setQueryData(['auth'], status),
  });

  function submit(e: FormEvent) {
    e.preventDefault();
    setLocalError(null);
    if (setupRequired && password !== repeat) {
      setLocalError('The two passwords are not the same.');
      return;
    }
    mutation.mutate();
  }

  const error = localError ?? mutation.error?.message;

  return (
    <div className="center-screen">
      <form className="auth-card" onSubmit={submit}>
        <div className="auth-brand">
          <Logo size={36} />
          <span>Questr</span>
        </div>
        {setupRequired ? (
          <>
            <h1>Welcome</h1>
            <p className="muted">
              Set a password for the web UI. The setup code is in the server log, for example with{' '}
              <code>docker logs questr</code>.
            </p>
            <label>
              Setup code
              <input
                value={setupCode}
                onChange={(e) => setSetupCode(e.target.value)}
                placeholder="XXXX-XXXX"
                autoComplete="off"
                autoFocus
                required
              />
            </label>
            <label>
              Password
              <input
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="new-password"
                minLength={8}
                required
              />
            </label>
            <label>
              Repeat password
              <input
                type="password"
                value={repeat}
                onChange={(e) => setRepeat(e.target.value)}
                autoComplete="new-password"
                required
              />
            </label>
          </>
        ) : (
          <>
            <h1>Log in</h1>
            <label>
              Password
              <input
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="current-password"
                autoFocus
                required
              />
            </label>
          </>
        )}
        {error && <p className="error">{error}</p>}
        <button className="primary" type="submit" disabled={mutation.isPending}>
          {mutation.isPending ? 'Please wait…' : setupRequired ? 'Set password' : 'Log in'}
        </button>
      </form>
    </div>
  );
}
