-- The user marks a job as applied (by Questr or by hand) or dismissed.
-- `jobs.status` then is 'applied' or 'dismissed'; this is when.
ALTER TABLE jobs ADD COLUMN applied_at INTEGER;

-- Runs no longer write cover letter and CV on their own: they wait until
-- the user wants to apply. Drop those steps from runs that have not done them.
DELETE FROM steps
WHERE status = 'pending' AND kind IN ('cover_letter', 'cv')
  AND run_id IN (SELECT id FROM runs WHERE min_score IS NOT NULL AND status IN ('queued', 'running'));
