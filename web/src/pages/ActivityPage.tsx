import { Activity } from 'lucide-react';
import { EmptyState, PageHeader } from '../components/Page';

export function ActivityPage() {
  return (
    <>
      <PageHeader title="Activity" description="What the agents are doing right now, live." />
      <EmptyState icon={Activity} title="No agent is running">
        Each running worker gets a card here, with its pipeline, a live log and a box to steer it.
      </EmptyState>
    </>
  );
}
