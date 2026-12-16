import { CircleAlert } from 'lucide-react';
import { Link } from 'react-router';
import type { EarlierApplication } from '../api/generated/EarlierApplication';
import { timeAgo } from '../lib/format';

/**
 * Applications the user sent before that matter for this job: the same job
 * found under another address (Questr does not apply again), or another
 * job at the same company.
 */
export function EarlierApplications({ earlier }: { earlier: EarlierApplication[] }) {
  if (earlier.length === 0) return null;
  const same = earlier.find((e) => e.sameJob);
  const others = earlier.filter((e) => !e.sameJob);
  return (
    <div className="earlier-applications">
      <CircleAlert size={15} />
      <div>
        {same && (
          <p>
            <strong>You already applied to this job</strong> under another address{' '}
            {same.appliedAt != null && `(${timeAgo(same.appliedAt)})`}: <Link to={`/jobs?job=${same.jobId}`}>{same.title ?? 'open it'}</Link>.
            Questr does not apply to it again.
          </p>
        )}
        {others.length > 0 && (
          <p>
            Already applied at {others[0].company ?? 'this company'}:{' '}
            {others.slice(0, 3).map((e, i) => (
              <span key={e.jobId}>
                {i > 0 && ', '}
                <Link to={`/jobs?job=${e.jobId}`}>{e.title ?? 'untitled'}</Link>
                {e.appliedAt != null && <span className="muted"> ({timeAgo(e.appliedAt)})</span>}
              </span>
            ))}
            {others.length > 3 && ` and ${others.length - 3} more`}.
          </p>
        )}
      </div>
    </div>
  );
}
