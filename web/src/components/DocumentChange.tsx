import { ExternalLink, FileText } from "lucide-react";
import type { Idea } from "../api/generated/Idea";

/** "850 KB", "4.2 MB": in the units forms state their limits in. */
export function fileSize(bytes: number): string {
  return bytes >= 1_000_000
    ? `${(bytes / 1_000_000).toFixed(1)} MB`
    : `${Math.max(1, Math.round(bytes / 1000))} KB`;
}

/** What many application forms take per file. */
export const FORM_LIMIT_BYTES = 2_000_000;

/** An idea that lets applications use the smaller copy of a large document:
 * both files with their sizes, so the user can open the copy and check it
 * before applying. */
export function DocumentChange({ idea }: { idea: Idea }) {
  if (idea.action?.type !== "useSmallerCopy") return null;
  const doc = idea.document;
  if (!doc)
    return (
      <p className="muted small">This document is gone from your profile.</p>
    );
  const small = doc.small;
  return (
    <div className="idea-change">
      <div className="idea-before document-change">
        <FileText size={14} />
        <span>
          {doc.label} · {fileSize(doc.size)}
        </span>
        <a href={doc.url} target="_blank" rel="noreferrer">
          <ExternalLink size={13} /> Original
        </a>
      </div>
      {small ? (
        <>
          <div className="idea-after document-change">
            <FileText size={14} />
            <span>
              Smaller copy · {fileSize(small.size)}
              {small.approved && " · in use"}
            </span>
            <a href={small.url} target="_blank" rel="noreferrer">
              <ExternalLink size={13} /> Open and check it
            </a>
          </div>
          <p className="muted small">
            {small.size > FORM_LIMIT_BYTES
              ? "Even the smallest copy is still above 2 MB. A new scan at 150 to 200 dpi would fit."
              : "Open the copy and check that every page is still easy to read. Applications use it only after you apply this, and only for forms that take at most 2 MB a file."}
          </p>
        </>
      ) : (
        <p className="muted small">
          Questr could not make a smaller copy. Scan it again at 150 to 200 dpi
          and upload it on the Profile page.
        </p>
      )}
    </div>
  );
}
