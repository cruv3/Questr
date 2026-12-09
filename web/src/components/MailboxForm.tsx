import { useState, type FormEvent } from 'react';
import { useMutation } from '@tanstack/react-query';
import { AlertTriangle, CheckCircle2, ExternalLink, KeyRound, LoaderCircle, Search } from 'lucide-react';
import { api } from '../api/client';
import type { AccountView } from '../api/generated/AccountView';
import type { Discovery } from '../api/generated/Discovery';
import type { MailView } from '../api/generated/MailView';
import type { Security } from '../api/generated/Security';
import type { Server } from '../api/generated/Server';

const EMPTY_IMAP: Server = { host: '', port: 993, security: 'tls' };
const EMPTY_SMTP: Server = { host: '', port: 465, security: 'tls' };

/**
 * Connect a mailbox in two steps: the address (Questr finds the servers),
 * then the password. Connecting tests reading and sending.
 */
export function MailboxForm({
  account,
  suggestedAddress,
  onDone,
  onCancel,
}: {
  /** The connected mailbox, when changing it. */
  account: AccountView | null;
  suggestedAddress: string;
  onDone: (view: MailView) => void;
  onCancel?: () => void;
}) {
  const [address, setAddress] = useState(account?.address ?? suggestedAddress);
  const [found, setFound] = useState<Discovery | null>(
    account
      ? {
          imap: account.imap,
          smtp: account.smtp,
          username: account.username,
          provider: account.provider,
          hint: null,
          hintUrl: null,
          unsupported: null,
        }
      : null,
  );
  const [imap, setImap] = useState<Server>(account?.imap ?? EMPTY_IMAP);
  const [smtp, setSmtp] = useState<Server>(account?.smtp ?? EMPTY_SMTP);
  const [username, setUsername] = useState(account?.username ?? '');
  const [password, setPassword] = useState('');
  const [smtpUsername, setSmtpUsername] = useState(account?.smtpUsername ?? account?.username ?? '');
  // The sending login follows the reading one until the user changes it.
  const [smtpUserEdited, setSmtpUserEdited] = useState(account?.smtpUsername != null);
  const [smtpPassword, setSmtpPassword] = useState('');
  const [manual, setManual] = useState(false);

  const discover = useMutation({
    mutationFn: () => api.discoverMail(address.trim()),
    onSuccess: (d) => {
      setFound(d);
      setImap(d.imap ?? EMPTY_IMAP);
      setSmtp(d.smtp ?? EMPTY_SMTP);
      setUsername(d.username);
      if (!smtpUserEdited) setSmtpUsername(d.username);
      setManual(!d.imap || !d.smtp);
    },
  });
  const connect = useMutation({
    mutationFn: () =>
      api.connectMail({
        address: address.trim(),
        imap,
        smtp,
        username: username.trim(),
        ...(password ? { password } : {}),
        smtpUsername: (smtpUsername.trim() || username).trim(),
        ...(smtpPassword ? { smtpPassword } : {}),
        ...(found?.provider ? { provider: found.provider } : {}),
      }),
    onSuccess: onDone,
  });

  const findServers = (e: FormEvent) => {
    e.preventDefault();
    if (address.trim()) discover.mutate();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    connect.mutate();
  };
  const sameMailbox = account !== null && account.address === address.trim();
  const appPassword = found?.hint?.toLowerCase().includes('password') ?? false;
  const blocked = found?.unsupported != null && !manual;
  const ready = imap.host.trim() !== '' && smtp.host.trim() !== '' && username.trim() !== '' && (password !== '' || sameMailbox);

  return (
    <div className="mailbox-form">
      <form className="mailbox-address" onSubmit={findServers}>
        <label className="field-label" htmlFor="mailbox-address">
          Your email address
        </label>
        <div className="inline-form">
          <input
            id="mailbox-address"
            type="email"
            value={address}
            placeholder="you@example.com"
            onChange={(e) => {
              setAddress(e.target.value);
              if (!account) setFound(null);
            }}
          />
          <button type="submit" disabled={!address.trim() || discover.isPending}>
            {discover.isPending ? <LoaderCircle size={14} className="spin" /> : <Search size={14} />} Find settings
          </button>
          {onCancel && (
            <button type="button" className="quiet" onClick={onCancel}>
              Cancel
            </button>
          )}
        </div>
        <p className="muted small">
          Questr reads answers to your applications from this mailbox and sends from it. Use the address on your CV.
        </p>
      </form>
      {discover.error && <p className="error small">{discover.error.message}</p>}

      {found && (
        <form onSubmit={submit} className="mailbox-login">
          {found.unsupported ? (
            <div className="mailbox-result warn">
              <AlertTriangle size={16} />
              <div>
                <strong>This address cannot be connected</strong>
                <p className="small">{found.unsupported}</p>
                {!manual && (
                  <button type="button" className="link small" onClick={() => setManual(true)}>
                    I have servers for it: enter them by hand
                  </button>
                )}
              </div>
            </div>
          ) : found.imap && found.smtp && !manual ? (
            <div className="mailbox-result ok">
              <CheckCircle2 size={16} />
              <div>
                <strong>{found.provider ?? 'Servers found'}</strong>
                <p className="small muted">
                  Reading {serverText(found.imap)} · Sending {serverText(found.smtp)}{' '}
                  <button type="button" className="link small" onClick={() => setManual(true)}>
                    Change
                  </button>
                </p>
              </div>
            </div>
          ) : (
            !found.unsupported && (
              <div className="mailbox-result warn">
                <AlertTriangle size={16} />
                <div>
                  <strong>No settings found</strong>
                  <p className="small">Enter the servers from your mail provider's help pages.</p>
                </div>
              </div>
            )
          )}

          {found.hint && (
            <div className="mailbox-result hint">
              <KeyRound size={16} />
              <p className="small">
                {found.hint}{' '}
                {found.hintUrl && (
                  <a href={found.hintUrl} target="_blank" rel="noreferrer">
                    Open <ExternalLink size={11} />
                  </a>
                )}
              </p>
            </div>
          )}

          {!blocked && (
            <>
              {manual && (
                <div className="field-grid">
                  <ServerFields label="Reading (IMAP)" server={imap} onChange={setImap} ports={[993, 143]} />
                  <ServerFields label="Sending (SMTP)" server={smtp} onChange={setSmtp} ports={[465, 587]} />
                </div>
              )}
              <fieldset className="login-fields">
                <legend className="field-label">Reading mail (IMAP)</legend>
                <div className="field-grid">
                  <label>
                    User name
                    <input
                      value={username}
                      autoComplete="off"
                      onChange={(e) => {
                        setUsername(e.target.value);
                        if (!smtpUserEdited) setSmtpUsername(e.target.value);
                      }}
                    />
                  </label>
                  <label>
                    {appPassword ? 'App password' : 'Password'}
                    <input
                      type="password"
                      value={password}
                      onChange={(e) => setPassword(e.target.value)}
                      autoComplete="new-password"
                      placeholder={sameMailbox ? 'Leave empty to keep the saved one' : ''}
                    />
                  </label>
                </div>
              </fieldset>
              <fieldset className="login-fields">
                <legend className="field-label">Sending mail (SMTP)</legend>
                <div className="field-grid">
                  <label>
                    User name
                    <input
                      value={smtpUsername}
                      autoComplete="off"
                      onChange={(e) => {
                        setSmtpUsername(e.target.value);
                        setSmtpUserEdited(true);
                      }}
                    />
                  </label>
                  <label>
                    {appPassword ? 'App password' : 'Password'}
                    <input
                      type="password"
                      value={smtpPassword}
                      onChange={(e) => setSmtpPassword(e.target.value)}
                      autoComplete="new-password"
                      placeholder="Empty: the same as for reading"
                    />
                  </label>
                </div>
              </fieldset>
              <div className="mailbox-actions">
                <button type="submit" className="primary" disabled={!ready || connect.isPending}>
                  {connect.isPending ? (
                    <>
                      <LoaderCircle size={14} className="spin" /> Testing reading and sending…
                    </>
                  ) : (
                    'Connect'
                  )}
                </button>
                <span className="muted small">
                  The password is stored encrypted on your server. Questr sends nothing to test it.
                </span>
              </div>
              {connect.error && <p className="error small">{connect.error.message}</p>}
            </>
          )}
        </form>
      )}
    </div>
  );
}

function serverText(s: Server): string {
  return `${s.host}:${s.port}`;
}

function ServerFields({
  label,
  server,
  onChange,
  ports,
}: {
  label: string;
  server: Server;
  onChange: (s: Server) => void;
  ports: [number, number];
}) {
  const [tlsPort, starttlsPort] = ports;
  return (
    <fieldset className="server-fields">
      <legend className="field-label">{label}</legend>
      <input
        value={server.host}
        placeholder="mail.example.com"
        aria-label={`${label}: server`}
        onChange={(e) => onChange({ ...server, host: e.target.value })}
      />
      <div className="server-port">
        <input
          type="number"
          min={1}
          max={65535}
          value={server.port}
          aria-label={`${label}: port`}
          onChange={(e) => onChange({ ...server, port: Number(e.target.value) })}
        />
        <select
          value={server.security}
          aria-label={`${label}: encryption`}
          onChange={(e) => {
            const security = e.target.value as Security;
            const port = security === 'tls' ? tlsPort : starttlsPort;
            onChange({ ...server, security, port });
          }}
        >
          <option value="tls">SSL/TLS</option>
          <option value="starttls">STARTTLS</option>
        </select>
      </div>
    </fieldset>
  );
}
