# Questr: one image with the backend, the web app, the Codex CLI, headless
# Chromium and Playwright MCP.

# ---- web app ----
FROM node:22-bookworm-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# ---- backend ----
FROM rust:1-slim-bookworm AS backend
WORKDIR /backend
# Build dependencies first, so code changes do not rebuild them.
COPY backend/Cargo.toml backend/Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
 && cargo build --release && rm -rf src
COPY backend/ ./
RUN touch src/main.rs src/lib.rs && cargo build --release

# ---- runtime ----
FROM node:22-bookworm-slim
ARG CODEX_VERSION=0.163.0
ARG PLAYWRIGHT_MCP_VERSION=0.0.86
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      chromium fonts-liberation fonts-noto-color-emoji ca-certificates tini git curl python3 poppler-utils ghostscript \
 && rm -rf /var/lib/apt/lists/*
# Codex is pinned: Questr drives its experimental app-server protocol.
RUN npm install -g @openai/codex@${CODEX_VERSION} @playwright/mcp@${PLAYWRIGHT_MCP_VERSION} \
 && npm cache clean --force

COPY --from=backend /backend/target/release/questr /usr/local/bin/questr
COPY --from=web /web/dist /opt/questr/web
COPY agent/ /opt/questr/agent/
COPY docker/codex-config.toml /opt/questr/codex-config.toml
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh
# Files from the build context may lack read permission for others.
RUN chmod -R a+rX /opt/questr && chmod 755 /usr/local/bin/entrypoint.sh \
 && mkdir -p /data /backups && chown node:node /data /backups

ENV QUESTR_PORT=8080 \
    QUESTR_DATA_DIR=/data \
    QUESTR_WEB_DIR=/opt/questr/web \
    QUESTR_AGENT_DIR=/opt/questr/agent \
    CODEX_HOME=/data/codex \
    HOME=/data/home \
    CHROME_BIN=/usr/bin/chromium

USER node
WORKDIR /data
VOLUME ["/data", "/backups"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s \
  CMD node -e "fetch('http://127.0.0.1:8080/api/health').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"
ENTRYPOINT ["tini", "--", "entrypoint.sh"]
CMD ["questr"]
