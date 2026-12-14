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
RUN curl -fsSL "https://github.com/bblanchon/pdfium-binaries/releases/latest/download/pdfium-linux-$(case "$TARGETARCH" in arm64) echo arm64;; *) echo x64;; esac).tgz" | tar xz lib/libpdfium.so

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
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["whitepaper", "healthcheck"]
ENTRYPOINT ["whitepaper"]
CMD ["serve"]
