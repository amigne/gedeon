# syntax=docker/dockerfile:1

# --- Frontend -----------------------------------------------------------------
FROM node:22-trixie-slim AS frontend
RUN npm install -g pnpm@12.14.0
WORKDIR /front
COPY frontend/package.json frontend/pnpm-lock.yaml frontend/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY frontend/ ./
RUN pnpm run build

# --- Backend ------------------------------------------------------------------
FROM rust:1-trixie AS backend
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
 && cp target/release/gedeon target/release/gedeon-migrate-mayan /usr/local/bin/

# --- Image finale -------------------------------------------------------------
FROM debian:trixie-slim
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
