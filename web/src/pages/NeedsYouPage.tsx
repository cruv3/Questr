import { BellOff } from 'lucide-react';
import { EmptyState, PageHeader } from '../components/Page';

export function NeedsYouPage() {
  return (
    <>
      <PageHeader title="Needs you" description="Everything that waits for you: approvals, questions, logins and failed steps." />
      <EmptyState icon={BellOff} title="Nothing waits for you">
        Applications to approve, questions from the agent and logins it needs will show up here.
      </EmptyState>
    </>
  );
}
