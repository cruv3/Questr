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

Coming soon:

```bash
docker run -p 8080:8080 -v questr-data:/data ghcr.io/<owner>/questr
```

## Repository layout

| Path | Contents |
|---|---|
| `backend/` | Rust API server and job runner |
| `web/` | Web frontend |
| `agent/` | Codex CLI configuration, skills and MCP servers |
| `docker/` | Dockerfile and docker-compose |
| `docs/wiki/` | Wiki pages (published to the GitHub Wiki) |

## Documentation

See the [wiki](docs/wiki/Home.md).

## License

To be decided.
