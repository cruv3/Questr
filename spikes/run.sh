#!/bin/sh
# Helper for the Phase 0 spikes. Usage: ./run.sh <command>
set -e
cd "$(dirname "$0")"
C=questr-spike
ex() { docker exec "$C" "$@"; }
exi() { docker exec -it "$C" "$@"; }
codex_run() { ex codex exec --skip-git-repo-check --json "$1" </dev/null; }

case "$1" in
  up)      docker compose up -d --build ;;
  down)    docker compose down ;;
  logs)    docker compose logs -f ;;
  shell)   exi bash ;;
  login)   exi codex login --device-auth ;;
  status)  ex codex login status ;;
  gmail)   exi codex plugin add gmail@openai-curated-remote ;;
  plugins) ex codex plugin list ;;
  stats)   docker stats --no-stream "$C" && ex ps -eo rss,comm --sort=-rss | head -20 ;;

  # Spike 1: skill + Questr MCP + Gmail draft
  test-mcp)
    codex_run "Use the questr-spike-note skill to record: 'MCP from Codex works'." ;;
  test-gmail)
    codex_run "Using Gmail, create a draft (do NOT send it) with no recipient, subject 'Questr spike test' and body 'Created by Codex inside the Questr container.'. Then call the save_note tool of the questr MCP server with the text '[gmail] draft created' or '[gmail] failed: <reason>'." ;;

  # Spike 2: agent drives the shared Chrome; watch it at http://localhost:8095
  test-browser)
    codex_run "Use the playwright MCP tools. Open a NEW tab with https://example.com, read the main heading, call the save_note tool of the questr MCP server with '[browser] heading: <heading>', then close only the tab you opened. Do not close the browser." ;;

  *) echo "commands: up down logs shell login status gmail plugins stats test-mcp test-gmail test-browser"; exit 1 ;;
esac
