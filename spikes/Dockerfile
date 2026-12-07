# Phase 0 spike image: Codex CLI + headless Chromium + Playwright MCP +
# the spike server (live view and a small MCP server). Throwaway.

FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY server/ .
RUN cargo build --release

FROM node:22-bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      chromium fonts-liberation fonts-noto-color-emoji ca-certificates tini git \
 && rm -rf /var/lib/apt/lists/*
RUN npm install -g @openai/codex@0.163.0 @playwright/mcp@latest \
 && npm cache clean --force
COPY --from=build /src/target/release/questr-spike /usr/local/bin/questr-spike
COPY codex-config.toml /opt/questr/codex-config.toml
COPY skills /opt/questr/skills
COPY entrypoint.sh /usr/local/bin/entrypoint.sh
ENV CODEX_HOME=/data/codex \
    HOME=/data/home \
    CHROME_BIN=/usr/bin/chromium \
    PROFILE_DIR=/data/browser-profile
RUN chmod -R a+rX /opt/questr && chmod 755 /usr/local/bin/entrypoint.sh \
 && mkdir -p /data && chown node:node /data
USER node
WORKDIR /data/work
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["tini", "--", "entrypoint.sh"]
CMD ["questr-spike"]
