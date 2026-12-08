import { MessageSquare } from 'lucide-react';
import { EmptyState, PageHeader } from '../components/Page';

export function AssistantPage() {
  return (
    <>
      <PageHeader title="Assistant" description="Talk with Questr about your CV, profile, applications and jobs." />
      <EmptyState icon={MessageSquare} title="The Assistant is not connected yet">
        Here you will chat with the agent. It can change your profile, your rules and your documents, and every change can be undone.
      </EmptyState>
    </>
  );
}
