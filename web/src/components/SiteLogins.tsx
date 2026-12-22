import { useEffect, useState, type FormEvent } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { KeyRound, LogIn, Plus } from 'lucide-react';
import { Link, useLocation } from 'react-router';
import { api } from '../api/client';
import type { SiteLogin } from '../api/generated/SiteLogin';
import type { Tab } from '../api/generated/Tab';

const logins = { queryKey: ['site-logins'], queryFn: api.siteLogins };
type Scope = Pick<SiteLogin, 'origin' | 'company'>;

// Only retain what identifies the account. A pasted sign-in URL may contain tokens.
function loginScope(address: string): Scope | string {
  let url: URL;
  try {
    url = new URL(address.trim());
  } catch {
    return 'Enter the full HTTPS address of the sign-in page.';
  }
  if (url.protocol !== 'https:' || url.username || url.password || url.hostname.startsWith('[') || /^[\d.]+$/.test(url.hostname)) {
    return 'Use an HTTPS address with a domain name and no credentials.';
  }
  let company: string | null = null;
  for (const [key, value] of url.searchParams) {
    if (key.toLowerCase() !== 'company') continue;
    if (key !== 'company' || company || !value || /[\s\p{Cc}]/u.test(value) || new TextEncoder().encode(value).length > 200) {
      return 'Use a sign-in link with one valid company parameter.';
    }
    company = value;
  }
  if (!company && url.hostname.split('.').includes('successfactors')) {
    return 'A saved SuccessFactors login needs the company parameter in the sign-in URL.';
  }
  return { origin: url.origin, company };
}

function scopeUrl({ origin, company }: Scope) {
  return company ? `${origin}/?${new URLSearchParams({ company })}` : origin;
}

function SiteName({ scope }: { scope: Scope }) {
  return <strong className="site-name">{scope.origin}{scope.company && <> · Company <bdi>{scope.company}</bdi></>}</strong>;
}

function LoginForm({ initial, saved, close }: { initial?: Scope; saved: SiteLogin[]; close: () => void }) {
  const client = useQueryClient();
  const [address, setAddress] = useState(initial ? scopeUrl(initial) : '');
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const scope = loginScope(address);
  const existing = typeof scope !== 'string'
    ? saved.find((s) => s.origin === scope.origin && s.company === scope.company)
    : undefined;

  // Keep the credentials out of React Query's mutation cache and the profile.
  async function save(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (pending || typeof scope === 'string') return;
    const data = new FormData(e.currentTarget);
    setPending(true);
    setError('');
    try {
      const updated = await api.saveSiteLogin({
        url: scopeUrl(scope),
        username: String(data.get('username')).trim(),
        password: String(data.get('password')),
        automatic: data.has('automatic'),
      });
      client.setQueryData(logins.queryKey, updated);
      close();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Could not save this login.');
    } finally {
      setPending(false);
    }
  }

  return (
    <form className="site-login-form" method="post" autoComplete="off" onSubmit={save}>
      {!initial && (
        <label>
          Job site sign-in URL
          <input required placeholder="https://jobs.example.com/login" type="url" disabled={pending}
            value={address} onChange={(e) => setAddress(e.target.value)}
            onBlur={() => typeof scope !== 'string' && setAddress(scopeUrl(scope))} />
        </label>
      )}
      {typeof scope === 'string' ? (
        <p className="muted small">{scope}</p>
      ) : (
        <>
          <p>Only for <SiteName scope={scope} />. Check this address before saving.</p>
          <div className="field-grid" key={scopeUrl(scope)}>
            <label>
              Email or username
              <input name="username" required autoComplete="off" spellCheck={false} autoCapitalize="none" disabled={pending} />
            </label>
            <label>
              Password
              <input name="password" type="password" required autoComplete="new-password" disabled={pending} />
            </label>
          </div>
          <label className="site-auto" key={`automatic-${scopeUrl(scope)}`}>
            <input type="checkbox" name="automatic" defaultChecked={existing?.automatic} disabled={pending} />
            Allow Questr to sign in automatically
          </label>
          <p className="muted small">
            Questr encrypts these details on the server. With automatic sign-in off, you can still sign in from the Browser.
          </p>
        </>
      )}
      {error && <p role="alert" className="error">{error}</p>}
      <div className="request-actions">
        <button className="primary" type="submit" disabled={pending || typeof scope === 'string'}>
          {pending ? 'Saving…' : existing ? 'Replace login' : 'Save login'}
        </button>
        <button type="button" className="quiet" onClick={close} disabled={pending}>Cancel</button>
      </div>
    </form>
  );
}

export function SiteLogins() {
  const { hash } = useLocation();
  useEffect(() => {
    if (hash === '#site-logins') document.getElementById('site-logins')?.scrollIntoView();
  }, [hash]);
  const list = useQuery(logins);
  const client = useQueryClient();
  const [edit, setEdit] = useState<SiteLogin | 'new' | null>(null);
  const change = useMutation({
    mutationFn: ({ id, automatic }: { id: number; automatic?: boolean }) =>
      automatic === undefined ? api.forgetSiteLogin(id) : api.toggleSiteLogin(id, automatic),
    onSuccess: (updated) => client.setQueryData(logins.queryKey, updated),
  });
  const busy = change.isPending || edit !== null;

  return (
    <section className="card site-logins" id="site-logins">
      <div className="site-login-row">
        <h2>Job site logins</h2>
        <button onClick={() => setEdit('new')} disabled={!window.isSecureContext || !list.data || busy}>
          <Plus size={14} /> Add login
        </button>
      </div>
      <p className="muted">
        Save one login per site or employer. You can also save a login from the sign-in page in the{' '}
        <Link to="/browser">Browser</Link>. Sites may still ask for a code or captcha.
      </p>
      {!window.isSecureContext && <p className="error">Open Questr on HTTPS or localhost to manage logins.</p>}
      {(list.error || change.error) && <p role="alert" className="error">{(list.error ?? change.error)?.message}</p>}
      {edit && list.data && (
        <LoginForm initial={edit === 'new' ? undefined : edit} saved={list.data} close={() => setEdit(null)} />
      )}
      {list.data?.map((site) => (
        <div className="site-login-row" key={site.id}>
          <SiteName scope={site} />
          <label className="site-auto">
            <input
              type="checkbox"
              checked={change.isPending && change.variables.id === site.id
                ? change.variables.automatic ?? site.automatic
                : site.automatic}
              disabled={!window.isSecureContext || busy}
              onChange={(e) => change.mutate({ id: site.id, automatic: e.target.checked })}
            />
            Automatic sign-in
          </label>
          <button className="quiet small-button" disabled={!window.isSecureContext || busy}
            onClick={() => setEdit(site)}>Replace</button>
          <button className="quiet small-button danger" disabled={!window.isSecureContext || busy}
            onClick={() => {
              if (window.confirm(`Forget the saved login for ${scopeUrl(site)}? This leaves any current session open.`)) {
                change.mutate({ id: site.id });
              }
            }}>Forget</button>
        </div>
      ))}
    </section>
  );
}

export function TabLogin({ tab }: { tab: Tab }) {
  if (!window.isSecureContext || !tab.url.startsWith('https://')) return null;
  const scope = loginScope(tab.url);
  if (typeof scope === 'string') {
    return <p className="muted small tab-login">Saved sign-in unavailable on this page. {scope}</p>;
  }
  return <TabLoginActions key={tab.targetId + scopeUrl(scope)} scope={scope} targetId={tab.targetId} />;
}

function TabLoginActions({ scope, targetId }: { scope: Scope; targetId: string }) {
  const list = useQuery(logins);
  const [editing, setEditing] = useState(false);
  const match = list.data?.find((s) => s.origin === scope.origin && s.company === scope.company);
  const signIn = useMutation({ mutationFn: (id: number) => api.signInToSite(targetId, id) });
  return (
    <div className="tab-login">
      <div className="site-login-row">
        <KeyRound size={14} />
        <SiteName scope={scope} />
        {match ? (
          <button className="small-button" disabled={signIn.isPending} onClick={() => signIn.mutate(match.id)}>
            <LogIn size={14} /> {signIn.isPending ? 'Signing in…' : 'Sign in'}
          </button>
        ) : !editing && (
          <button className="small-button" disabled={!list.data} onClick={() => setEditing(true)}>Save login</button>
        )}
        <Link to="/profile#site-logins">Manage logins</Link>
      </div>
      {editing && list.data && <LoginForm initial={scope} saved={list.data} close={() => setEditing(false)} />}
      {(list.error || signIn.error) && <p role="alert" className="error">{(list.error ?? signIn.error)?.message}</p>}
      {signIn.data && <p role="status" className={signIn.data.submitted ? 'ok-text' : ''}>{signIn.data.message}</p>}
    </div>
  );
}
