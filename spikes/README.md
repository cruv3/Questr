# Phase 0 spikes

Throwaway prototypes that test the two risky parts of the architecture
(see `docs/wiki/Architecture.md`). Delete this folder once Phase 1 has taken
over what works.

One container holds everything, like the real image will:

- **Codex CLI** with `CODEX_HOME=/data/codex` (login and config survive restarts)
- **Headless Chromium** with a persistent profile in `/data/browser-profile`
- **Playwright MCP**, attached to that same Chromium over CDP
- **Spike server** (Rust, `server/`):
  - `GET /`: live browser view (tabs, screencast, mouse, keyboard, paste)
  - `POST /mcp`: a tiny Questr MCP server with `save_note` and `list_notes`
  - `GET /notes`: the saved notes (also shown in the live view)

## Run

```sh
./run.sh up        # build and start; live view at http://localhost:8095
./run.sh login     # Codex device code login (once)
./run.sh gmail     # install the Gmail plugin (once)
```

## Tests

| Command             | What it checks                                                        |
|---------------------|-----------------------------------------------------------------------|
| `./run.sh test-mcp`     | Codex runs headless, loads our skill and calls our MCP server over HTTP |
| `./run.sh test-gmail`   | The Codex Gmail plugin creates a draft from inside the container       |
| `./run.sh test-browser` | The agent drives the shared Chromium; you watch it in the live view   |
| `./run.sh stats`        | Memory use of the container and its biggest processes                 |

Manual checks in the live view: open a site, log in somewhere, type, paste,
scroll, switch and close tabs. Then restart the container (`./run.sh down`,
`./run.sh up`) and check that the login is still there.

The port is bound to `127.0.0.1` only. The spike has no login, and the live
view controls a browser with your sessions.

## Results (2026-12-07)

| Check | Result |
|-------|--------|
| Codex device code login inside the container | Works. Login survives a restart (`/data/codex`). |
| Codex loads our skill from `$CODEX_HOME/skills` | Works. |
| Codex calls our MCP server over HTTP (`url = ...`) | Works with a hand-written JSON-only MCP endpoint. |
| Gmail draft through the Codex plugin | Works (`codex_apps.gmail.create_draft`), also after a restart. |
| Live view: tabs, screencast, click, type, paste, close | Works (tested with a script client). |
| Playwright MCP attached to the same Chromium | Works. It sees and uses the existing tabs. |
| Memory, Chromium with 2 small tabs | About 190–225 MB for the whole container. |

Findings:

- A tab opened through Playwright MCP **stays open** when the MCP process
  ends. The backend must close the tabs a step left behind.
- Gmail tools are loaded on demand. A prompt that only asks "which Gmail
  tools do you have" gets "none"; a prompt that asks to do something with
  Gmail finds them. Skills should name Gmail explicitly.
- `codex plugin add` does not write to `config.toml`. Our config can be
  rewritten from the image on every start.
- The Gmail plugin uses the ChatGPT account's Gmail app connector. Gmail
  must be connected in that account.
- The bind-mounted build context needs world-readable files: Docker's
  `COPY --chmod` had no effect here, so the Dockerfile runs `chmod`.

- **Steering** works through `codex app-server`: `turn/steer` during a running
  turn changed what the agent did, with no restart (`steer.mjs` test,
  kept in the scratchpad, not in the repo).
- In app-server mode, other apps of the ChatGPT account (Canva) also start
  and fail with auth errors. Questr should enable only what it needs.

Still to check by hand: a real login on a job site through the live view,
and that the session survives a restart.
