import { ExternalLink } from 'lucide-react';
import type { Idea } from '../api/generated/Idea';
import type { TermCheck } from '../api/generated/TermCheck';

/** An idea that changes the search terms: what goes in and out, and what
 * each term finds right now on the sources, with example postings. */
export function TermChange({ idea }: { idea: Idea }) {
  if (idea.action?.type !== 'addSearchTerms') return null;
  const { terms, remove } = idea.action;
  const added = idea.evidence.filter((c) => terms.some((t) => same(t, c.term)));
  const removed = idea.evidence.filter((c) => remove.some((t) => same(t, c.term)));
  return (
    <>
      <div className="idea-terms">
        {terms.map((t) => (
          <span key={t} className="pill idea-term">
            + {t}
          </span>
        ))}
        {remove.map((t) => (
          <span key={t} className="pill idea-term removed">
            − {t}
          </span>
        ))}
      </div>
      {idea.evidence.length > 0 && (
        <div className="term-evidence">
          {[...added, ...removed].map((c) => (
            <TermFinds key={c.term} check={c} out={removed.includes(c)} />
          ))}
          <p className="muted small">Checked {new Date(idea.evidence[0].checkedAt * 1000).toLocaleString()} on your sources, in your places.</p>
        </div>
      )}
    </>
  );
}

function TermFinds({ check, out }: { check: TermCheck; out: boolean }) {
  return (
    <div className="term-finds">
      <div className="term-numbers">
        <strong>{check.term}</strong>
        <span>
          {check.found}
          {check.more && '+'} posting{check.found === 1 ? '' : 's'}
        </span>
        <span className={check.new > 0 && !out ? 'term-new' : 'muted'}>{check.new} new</span>
        {check.onlyThis > 0 && <span className="muted">{check.onlyThis} only with this term</span>}
      </div>
      {!out && check.examples.length > 0 && (
        <ul className="term-examples">
          {check.examples.map((e) => (
            <li key={e.url}>
              <a href={e.url} target="_blank" rel="noreferrer">
                {e.title}
                <ExternalLink size={12} />
              </a>
              <span className="muted small">{[e.company, e.location].filter(Boolean).join(' · ')}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

const same = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();
