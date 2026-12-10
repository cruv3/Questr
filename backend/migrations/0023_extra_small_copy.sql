-- A smaller copy of a large extra document, for forms that take at most
-- 2 MB a file. Questr makes it with Ghostscript; the apply step uses it
-- only after the user looked at it and approved it.
ALTER TABLE extra_documents ADD COLUMN small_pdf BLOB;
ALTER TABLE extra_documents ADD COLUMN small_approved INTEGER NOT NULL DEFAULT 0;
