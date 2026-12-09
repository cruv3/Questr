#!/usr/bin/env bash
# Publishes docs/wiki/ to the GitHub Wiki of this repository.
# docs/wiki/ is the source; the wiki is overwritten with it.
# Usage: scripts/publish-wiki.sh
# The wiki must exist: create its first page once in the GitHub web UI.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
origin="$(git -C "$root" remote get-url origin)"
wiki_url="${origin%.git}.wiki.git"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

git clone --quiet "$wiki_url" "$work/wiki"
# Remove everything except .git, then copy the pages.
find "$work/wiki" -mindepth 1 -maxdepth 1 ! -name .git -exec rm -rf {} +
cp -r "$root/docs/wiki/." "$work/wiki/"

# Wiki links have no .md: [Text](Page.md) -> [Text](Page), anchors kept.
find "$work/wiki" -name '*.md' -exec \
  sed -i -E 's/\]\(([A-Za-z0-9_-]+)\.md(#[^)]*)?\)/](\1\2)/g' {} +

cat > "$work/wiki/_Sidebar.md" <<'SIDEBAR'
- [Home](Home)
- [Getting Started](Getting-Started)
- [UI](UI)
- [Troubleshooting](Troubleshooting)
- [Architecture](Architecture)
SIDEBAR

cd "$work/wiki"
git add -A
if git diff --cached --quiet; then
  echo "Wiki is up to date."
  exit 0
fi
git commit --quiet -m "Update wiki from docs/wiki ($(git -C "$root" rev-parse --short HEAD))"
git push --quiet
echo "Wiki published."
