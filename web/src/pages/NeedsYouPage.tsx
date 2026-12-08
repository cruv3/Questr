import { useQuery } from '@tanstack/react-query';
import { BellOff } from 'lucide-react';
import { api } from '../api/client';
import { EmptyState, PageHeader } from '../components/Page';
import { RequestCard } from '../components/RequestCard';

export function NeedsYouPage() {
  const requests = useQuery({ queryKey: ['requests'], queryFn: api.requests });
  const open = requests.data ?? [];

  return (
    <>
      <PageHeader
        title="Needs you"
        description="An application waits for you: a login, a captcha, a question or a form to check."
      />
      {requests.isError && <p className="error">{requests.error.message}</p>}
      {open.length === 0 ? (
        <EmptyState icon={BellOff} title="Nothing waits for you">
          When an agent fills in an application and needs a login, a captcha solved or a fact that is not in your
          profile, it asks here and waits.
        </EmptyState>
      ) : (
        <div className="request-list">
          {open.map((r) => (
            <RequestCard key={r.id} request={r} />
          ))}
        </div>
      )}
    </>
  );
}
