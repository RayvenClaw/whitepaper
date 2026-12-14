# Toolchain image for linting, building and testing the Rust backend (CI and local gates).
# Never shipped. Node is here because the binary embeds the built frontend; Tesseract because
# the OCR tests run it.
FROM rust:1.100-trixie

RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-osd tesseract-ocr-deu tesseract-ocr-eng nodejs npm \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add rustfmt clippy \
 && cargo install --locked cargo-deny@0.20.2 \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

# Registry cache and build output live in named volumes, so any uid can run it without
# writing build output into the source tree.
RUN mkdir -p /cargo /target && chmod 1777 /cargo /target
ENV CARGO_HOME=/cargo \
    CARGO_TARGET_DIR=/target \
    PATH=/usr/local/cargo/bin:$PATH
ENV npm_config_cache=/tmp/npm-cache
USER 1000:1000
WORKDIR /src
