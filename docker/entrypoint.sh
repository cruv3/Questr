#!/bin/sh
set -e
mkdir -p "$CODEX_HOME" "$HOME" "$QUESTR_DATA_DIR/browser-profile"
# Questr owns the Codex config and writes it on every start. The login
# (auth.json) and installed plugins live next to it and are kept.
cp /opt/questr/codex-config.toml "$CODEX_HOME/config.toml"
exec "$@"
