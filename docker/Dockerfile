# syntax=docker/dockerfile:1

# Images de base épinglées par empreinte (index multi-architecture) : une étiquette
# republiée n'est jamais récupérée en silence. L'étiquette reste pour la lisibilité ;
# Dependabot (.github/dependabot.yml) propose les nouvelles empreintes.

# --- Frontend -----------------------------------------------------------------
FROM node:22-trixie-slim@sha256:8aab0e10f343ab58893adc2250a47ec2bd1d3bf0d255e2d971a3045abbaea4e1 AS frontend
# pnpm par Corepack : version et empreinte SHA-512 de l'archive fixées par le champ
# packageManager de frontend/package.json, vérifiées au téléchargement.
ENV COREPACK_ENABLE_DOWNLOAD_PROMPT=0
RUN corepack enable pnpm
WORKDIR /front
COPY frontend/package.json frontend/pnpm-lock.yaml frontend/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY frontend/ ./
RUN pnpm run build

# --- Backend ------------------------------------------------------------------
FROM rust:1-trixie@sha256:df62ac7989cb1de3fe91497ed50fdb5148534baafcb75bdabef0a5f7b965f7a2 AS backend
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
 && cp target/release/gedeon target/release/gedeon-migrate-mayan /usr/local/bin/

# --- Image finale -------------------------------------------------------------
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
# util-linux (essentiel, déjà présent) : `prlimit` borne la mémoire et le temps de calcul
# des outils d'OCR ; nommé ici pour que la dépendance reste visible.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates tzdata tini util-linux ocrmypdf poppler-utils libheif-examples tesseract-ocr-fra tesseract-ocr-deu tesseract-ocr-eng \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin gedeon \
 && mkdir -p /data /etc/gedeon \
 && chown gedeon:gedeon /data

COPY --from=backend /usr/local/bin/gedeon /usr/local/bin/gedeon-migrate-mayan /usr/local/bin/
COPY --from=frontend /front/build /usr/share/gedeon/frontend

ENV GEDEON_SERVER__FRONTEND_DIR=/usr/share/gedeon/frontend \
    GEDEON_STORAGE__DATA_DIR=/data

USER gedeon
EXPOSE 8080
VOLUME ["/data"]
ENTRYPOINT ["/usr/bin/tini", "--", "gedeon"]
CMD ["serve"]
