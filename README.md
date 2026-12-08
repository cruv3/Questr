# Questr

Questr is a self-hosted AI assistant for your job hunt. It finds jobs, ranks
how well they match you, writes tailored applications and emails, and fills
in application forms for you. You stay in control: Questr asks before it
sends anything.

> **Status:** early development. Nothing works yet.

## Planned features

- Job search across job boards and company career pages
- Matching and scoring against your profile and preferences
- Tailored CVs, cover letters and emails
- Browser automation for application forms
- Gmail integration for drafts, replies and inbox tracking
- A web dashboard to review and approve everything
- One Docker container you run yourself

## Quick start

Questr is not useful yet: Phase 1 has the login, the layout and the
settings. To try it from a clone of this repository:

```bash
docker compose up -d --build
docker logs questr        # shows the one-time setup code
```

Open http://localhost:8080, enter the setup code and choose a password.
If port 8080 is taken, start with `QUESTR_HOST_PORT=8096 docker compose up -d`.

The web UI controls a browser with your logged-in sessions. Keep it on
`localhost` or a private network (for example a VPN) and use a strong
password.

## Development

Requirements: Rust (stable), Node.js 22.

```bash
# Backend on :8080, with its data in ./data
cd backend
QUESTR_DATA_DIR=../data cargo run

# Web app on :5173, forwards /api to the backend
cd web
npm install
npm run dev
```

- `cargo test` in `backend/` runs the tests and writes the API types for
  TypeScript to `web/src/api/generated/`. Commit them with the change.
- `npm run lint` in `web/` runs ESLint and the TypeScript check.

## Repository layout

| Path | Contents |
|---|---|
| `backend/` | Rust API server (axum, SQLite) |
| `web/` | Web app (React, Vite, TypeScript) |
| `agent/` | Codex skills and MCP server config |
| `docker/` | Dockerfile, entrypoint and Codex config for the image |
| `compose.yaml` | docker-compose file |
| `spikes/` | Phase 0 prototypes, to be removed |
| `docs/wiki/` | Wiki pages (published to the GitHub Wiki) |

## Documentation

See the [wiki](docs/wiki/Home.md).

## License

To be decided.
