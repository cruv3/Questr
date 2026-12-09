# Questr: project context

Questr is a self-hosted AI job-hunting assistant. It finds jobs, scores them,
writes applications and emails, and fills in application forms in a browser.
Other people can run it with one Docker container.

## Decisions so far

- **Backend:** Rust (axum + tokio, SQLite through sqlx).
- **Frontend:** a web app served by the backend (React + Vite + TypeScript).
- **Agent:** the Codex CLI runs inside the container. The backend starts it and
  watches it. Extra abilities come from skills and MCP servers:
  - Web search
  - Chrome automation (Playwright or Chrome DevTools MCP)
  - Email: the user's own mailbox over IMAP/SMTP, through Questr's own
    mail tools (no Gmail plugin; Microsoft mailboxes are not supported)
- **Shipping:** a single Docker image and docker-compose. It is a public GitHub
  repo with a good README (the user docs) and developer docs in `docs/`.

## The `autojob/` folder

`autojob/` is a copy of an existing project (JobLoop/AutoJob, GPL-3.0). It is
there only so we can learn from it, and it is gitignored.
- Read it for ideas, architecture and lessons learned.
- Do not copy its code into Questr. A copy would put Questr under the GPL.
  Write our own implementation instead.
- Its `CLAUDE.md` and `AGENTS.md` describe that project, not this one.

## Language

All code, comments, docs, UI text and commit messages are in English.
