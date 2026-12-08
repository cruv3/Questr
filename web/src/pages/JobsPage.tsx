import { Briefcase } from 'lucide-react';
import { EmptyState, PageHeader } from '../components/Page';

export function JobsPage() {
  return (
    <>
      <PageHeader title="Jobs" description="Every job found, scored against your profile." />
      <EmptyState icon={Briefcase} title="No jobs yet">
        Jobs found by your sources appear here with their score and the reason for it.
      </EmptyState>
    </>
  );
}
