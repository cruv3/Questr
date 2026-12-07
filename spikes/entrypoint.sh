#!/bin/sh
set -e
mkdir -p "$CODEX_HOME/skills" "$HOME" /data/work "$PROFILE_DIR"
# Our config is written only once: `codex plugin add` adds entries to it.
[ -f "$CODEX_HOME/config.toml" ] || cp /opt/questr/codex-config.toml "$CODEX_HOME/config.toml"
# Our skills are always refreshed from the image.
cp -r /opt/questr/skills/. "$CODEX_HOME/skills/"
exec "$@"
