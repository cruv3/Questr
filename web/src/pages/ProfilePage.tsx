import { User } from 'lucide-react';
import { EmptyState, PageHeader } from '../components/Page';

export function ProfilePage() {
  return (
    <>
      <PageHeader title="Profile" description="Your CV, experience, preferences, rules and saved answers." />
      <EmptyState icon={User} title="No profile yet">
        Upload your CV and the agent fills in your profile. You check it and fix what is wrong.
      </EmptyState>
    </>
  );
}
