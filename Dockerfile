# syntax=docker/dockerfile:1

# ---- frontend ------------------------------------------------------------------
FROM node:26-slim AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

# ---- backend -------------------------------------------------------------------
FROM rust:1-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY migrations ./migrations
COPY src ./src
# What is shared with the app, see src/main.rs. All of the folder: a list of files was once forgotten here.
COPY mobile/core/src ./mobile/core/src
COPY --from=web /web/dist ./frontend/dist
# What this build is, shown by `--version`, the log and the X-Whitepaper-Version header (src/version.rs).
ARG VERSION=
ARG COMMIT=
RUN WHITEPAPER_VERSION="$VERSION" WHITEPAPER_COMMIT="$COMMIT" cargo build --release --locked

# ---- pdfium (rasterising: thumbnails of text PDFs, scanned pages without an embedded image) ----
FROM debian:trixie-slim AS pdfium
ARG TARGETARCH
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /pdfium
# a pinned release checked against its SHA-256, the same one as in docker/mobile.Dockerfile
RUN set -eu; \
    case "$TARGETARCH" in \
      arm64) arch=arm64 sum=5acb4dcb2110d5e9fbaea2c8ce2b604418e3ad3a2ca56802a880ae47856d3f4a;; \
      *) arch=x64 sum=56a043d7a70a28d990a6dad6a72c84f7587d41c5ed763c830da58e06e3fcbc3b;; \
    esac; \
    curl -fsSL --retry 3 -o p.tgz "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8218/pdfium-linux-$arch.tgz"; \
    echo "$sum  p.tgz" | sha256sum -c --quiet -; \
    tar xzf p.tgz lib/libpdfium.so; rm p.tgz

# ---- runtime -------------------------------------------------------------------
FROM debian:trixie-slim
ARG VERSION=
ARG COMMIT=
LABEL org.opencontainers.image.title="whitepaper" \
      org.opencontainers.image.description="Rust-native, paperless-ngx compatible document manager" \
      org.opencontainers.image.version="$VERSION" \
      org.opencontainers.image.revision="$COMMIT"
# OCR: Tesseract (LSTM models) with the languages you need. Add more at build time, e.g.
#   docker build --build-arg OCR_LANGS="deu eng fra" .
ARG OCR_LANGS="deu eng"
RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-osd $(for l in $OCR_LANGS; do printf 'tesseract-ocr-%s ' "$l"; done) \
 && rm -rf /var/lib/apt/lists/*
# Proxmox Backup Server client (backup target), from Proxmox's pbs-client repository; skip with --build-arg PBS_CLIENT=false
ARG PBS_CLIENT=true
RUN if [ "$PBS_CLIENT" = "true" ]; then \
      apt-get update && apt-get install -y --no-install-recommends curl ca-certificates \
      && curl -fsSL https://enterprise.proxmox.com/debian/proxmox-release-trixie.gpg -o /usr/share/keyrings/proxmox-release-trixie.gpg \
      && echo "deb [signed-by=/usr/share/keyrings/proxmox-release-trixie.gpg] http://download.proxmox.com/debian/pbs-client trixie main" > /etc/apt/sources.list.d/pbs-client.list \
      && apt-get update && apt-get install -y --no-install-recommends proxmox-backup-client \
      && apt-get purge -y curl && apt-get autoremove -y && rm -rf /var/lib/apt/lists/*; \
    fi
RUN useradd --system --uid 1000 --create-home --home-dir /usr/src/paperless paperless \
 && mkdir -p /usr/src/paperless/data /usr/src/paperless/media /usr/src/paperless/consume \
 && chown -R paperless /usr/src/paperless
COPY --from=build /src/target/release/whitepaper /usr/local/bin/whitepaper
COPY --from=pdfium /pdfium/lib/libpdfium.so /opt/whitepaper/lib/libpdfium.so
ENV PAPERLESS_DATA_DIR=/usr/src/paperless/data \
    PAPERLESS_MEDIA_ROOT=/usr/src/paperless/media \
    PAPERLESS_CONSUMPTION_DIR=/usr/src/paperless/consume \
    PAPERLESS_OCR_LANGUAGE=deu+eng \
    PAPERLESS_PDFIUM_LIB=/opt/whitepaper/lib \
    PAPERLESS_PORT=8000 \
    MIMALLOC_PURGE_DELAY=0
USER paperless
# backups go to /usr/src/paperless/data/backups by default; mount a separate volume and set PAPERLESS_BACKUP_DIR to keep them off the data volume
VOLUME ["/usr/src/paperless/data", "/usr/src/paperless/media", "/usr/src/paperless/consume"]
EXPOSE 8000
# 8443: suggested for PAPERLESS_MTLS_PORT (paired phones); off unless set
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["whitepaper", "healthcheck"]
ENTRYPOINT ["whitepaper"]
CMD ["serve"]
