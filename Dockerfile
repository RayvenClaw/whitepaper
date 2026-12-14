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
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY src ./src
COPY --from=web /web/dist ./frontend/dist
RUN cargo build --release --locked

# ---- OCR models (neural text detection + recognition, ONNX, ~12 MB) ---------------
FROM debian:trixie-slim AS models
RUN apt-get update && apt-get install -y --no-install-recommends curl ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /models
RUN curl -fsSLO https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx \
 && curl -fsSLO https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx

# ---- runtime -------------------------------------------------------------------
FROM debian:trixie-slim
RUN useradd --system --uid 1000 --create-home --home-dir /usr/src/paperless paperless \
 && mkdir -p /usr/src/paperless/data /usr/src/paperless/media /usr/src/paperless/consume \
 && chown -R paperless /usr/src/paperless
COPY --from=build /src/target/release/whitepaper /usr/local/bin/whitepaper
COPY --from=models /models /opt/whitepaper/models
ENV PAPERLESS_DATA_DIR=/usr/src/paperless/data \
    PAPERLESS_MEDIA_ROOT=/usr/src/paperless/media \
    PAPERLESS_CONSUMPTION_DIR=/usr/src/paperless/consume \
    PAPERLESS_OCR_MODELS_DIR=/opt/whitepaper/models \
    PAPERLESS_PORT=8000 \
    MIMALLOC_PURGE_DELAY=0
USER paperless
VOLUME ["/usr/src/paperless/data", "/usr/src/paperless/media", "/usr/src/paperless/consume"]
EXPOSE 8000
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["whitepaper", "healthcheck"]
ENTRYPOINT ["whitepaper"]
CMD ["serve"]
