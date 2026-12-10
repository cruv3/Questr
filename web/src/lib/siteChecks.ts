import type { SourceView } from '../api/generated/SourceView';

/** Active job sites whose search stopped at a check only the user can pass. */
export function siteChecks(sources: SourceView[] | undefined): SourceView[] {
  return (sources ?? []).filter((s) => s.enabled && s.checkUrl);
}
