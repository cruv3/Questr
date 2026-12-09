# Questr

Questr is a self-hosted AI assistant for your job hunt. It finds jobs, ranks
how well they match you, writes tailored applications and emails, and fills
in application forms for you. You stay in control: Questr asks before it
sends anything.

> **Status:** early development. Questr searches job sites on a schedule
> (the Bundesagentur für Arbeit, Arbeitnow, the web, and any site you add:
> an agent learns how to read it), sorts out what does not fit, scores the
> rest, and writes a cover letter and a tailored CV as PDFs for the good
> ones. You can also paste a job link. It fills in application forms in a
> shared browser and reads and sends mail from your own mailbox (IMAP/SMTP).

## Planned features

- Job search across job boards and company career pages
- Matching and scoring against your profile and preferences
- Tailored CVs, cover letters and emails
- Browser automation for application forms
- Your own mailbox (IMAP/SMTP: Gmail, GMX, Web.de, Posteo, your web host,
  ...) for applications by email, reply drafts and inbox tracking
- A web dashboard to review and approve everything
- One Docker container you run yourself

## Quick start

From a clone of this repository:

```bash
docker compose up -d --build
docker exec -it questr codex login --device-auth   # once; uses your ChatGPT account
```

Open http://localhost:8080. If port 8080 is taken, start with
`QUESTR_HOST_PORT=8096 docker compose up -d`.

1. **Profile:** enter your contact data and your master CV (every job,
   degree and skill). The agents use only these facts.
2. **Jobs:** paste the link of a job posting and click **Add and run**.
3. **Activity:** watch the agent read and score the job, then write the
   cover letter and the CV in parallel. Click a card for the live log; you
   can send the agent a message while a step runs ("write it in German").
4. The PDFs show up on the job in the **Jobs** list. Every version is kept.

The web UI has no login, and it controls a browser with your logged-in
sessions. Anyone who can reach the port can use it. Keep it on `localhost`
(the default in `compose.yaml`) or a private network such as a VPN, and
never expose it to the internet.

## Development

Requirements: Rust (stable), Node.js 22, and the Codex CLI in the version
pinned in `docker/Dockerfile`.

```bash
# Codex keeps its login in the data folder (CODEX_HOME=<data>/codex)
mkdir -p data/codex && cp docker/codex-config.toml data/codex/config.toml
CODEX_HOME=data/codex codex login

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
| `backend/` | Rust server: API, pipeline, Codex client, MCP server, PDF rendering (Typst) |
| `web/` | Web app (React, Vite, TypeScript) |
| `agent/` | Instructions and skills for the agent (one skill per pipeline step) |
| `docker/` | Dockerfile, entrypoint and Codex config for the image |
| `compose.yaml` | docker-compose file |
| `spikes/` | Phase 0 prototypes, to be removed |
| `docs/wiki/` | Wiki pages (published to the GitHub Wiki) |

## Documentation

See the [wiki](docs/wiki/Home.md).

## License

To be decided.
