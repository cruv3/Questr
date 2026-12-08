import { useQuery } from '@tanstack/react-query';
import { useSearchParams } from 'react-router';
import { api } from '../api/client';
import { LiveBrowser } from '../components/LiveBrowser';
import { PageHeader } from '../components/Page';
import { RequestCard } from '../components/RequestCard';

export function BrowserPage() {
  const [params] = useSearchParams();
  const requests = useQuery({ queryKey: ['requests'], queryFn: api.requests });
  const open = requests.data ?? [];
  // The tab the oldest waiting request is about, unless the link names one.
  const focus = params.get('tab') ?? open.find((r) => r.targetId)?.targetId ?? null;

  return (
    <>
      <PageHeader
        title="Browser"
        description="Questr's Chrome, live. Log in to job sites here once; the agent then uses your session. Logins are kept, passwords never stored."
      />
      {open.length > 0 && (
        <div className="request-list">
          {open.map((r) => (
            <RequestCard key={r.id} request={r} inBrowser />
          ))}
        </div>
      )}
      <LiveBrowser focusTab={focus} />
    </>
  );
}
