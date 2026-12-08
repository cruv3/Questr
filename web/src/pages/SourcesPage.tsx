import { Radar } from 'lucide-react';
import { EmptyState, PageHeader } from '../components/Page';

export function SourcesPage() {
  return (
    <>
      <PageHeader title="Sources" description="The job sites Questr searches, and when." />
      <EmptyState icon={Radar} title="No sources yet">
        Add job sites here, log in to them through the live browser view and set how often they are searched.
      </EmptyState>
    </>
  );
}
