# Questr

Questr is a self-hosted AI assistant for your job hunt. It finds jobs, ranks
how well they match you, writes tailored applications and emails, and fills
in application forms for you. You stay in control: Questr asks before it
sends anything.

![Questr's Jobs page](docs/wiki/images/jobs-night.png)

> **Status:** in active development. Everything below works today; expect
> rough edges and changes between versions.

## What it does

- **Finds jobs** on a schedule: the Bundesagentur für Arbeit, Arbeitnow,
  StepStone and other boards, a web search, LinkedIn/XING/Indeed with your
  own login, job alert emails, and any site you add (an agent learns how to
  read it). It can also suggest new sites.
- **Sorts and scores** every job against your profile and what you taught
  it by rating example jobs.
- **Writes** a tailored cover letter and CV (PDF) for the jobs you pick.
- **Applies** for you: fills in application forms in a shared browser you
  can watch live, or sends the application by email from your own mailbox
  (IMAP/SMTP). It asks you when it needs a fact, a login or a captcha.
- **Tracks replies** in your inbox and marks rejections and questions.
- **Never sends** an application or an email unless you start it.

## Quick start

You need Docker and a ChatGPT account (Plus, Pro or a business plan), or an
OpenAI API key. Questr's agents run on the Codex CLI.

```bash
git clone <this repository>
cd Questr
docker compose up -d --build
```

Open http://localhost:8080 (if port 8080 is taken, start with
`QUESTR_HOST_PORT=8096 docker compose up -d` and use that port). The
**Setup** page guides you through everything:

1. **Sign in** Questr's AI with your ChatGPT account: click the button,
   open the link and enter the code it shows.
2. **Profile & search:** drop your CV, say what you look for, check the
   search terms and places, and add at least one job site (one click each,
   for example the Bundesagentur für Arbeit or StepStone). Without a CV,
   search terms and a job site, Questr cannot find jobs, so the setup
   cannot be finished without them.
3. **Rate jobs:** swipe through a few found jobs so Questr learns what
   fits.
4. **CV & letter:** check a sample cover letter and CV and say what to
   change.

Then Questr works on its own. Look at **Needs you** for what waits for
you, and **Jobs** for the best matches. Optional, any time later: connect
your mailbox (Sources page) and log in to LinkedIn or XING (Browser page).

See [Getting Started](docs/wiki/Getting-Started.md) for details.

### Safety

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
| `docs/wiki/` | Wiki pages (source of the [GitHub Wiki](https://github.com/cruv3/Questr/wiki), published with `scripts/publish-wiki.sh`) |
| `scripts/` | Helper scripts for maintainers |

## Documentation

See the [wiki](docs/wiki/Home.md): [Getting Started](docs/wiki/Getting-Started.md),
[UI](docs/wiki/UI.md), [Troubleshooting](docs/wiki/Troubleshooting.md) (the
Logs page and where the log file is) and [Architecture](docs/wiki/Architecture.md).

## License

[MIT](LICENSE): free to use, change and share, also commercially.
