# Toolchain image for linting, building and testing the Rust backend (CI and local gates).
# Never shipped. Node is here because the binary embeds the built frontend; Tesseract and pdfium because
# the tests run them.
FROM rust:1.100-trixie

RUN apt-get update \
 && apt-get install -y --no-install-recommends tesseract-ocr tesseract-ocr-osd tesseract-ocr-deu tesseract-ocr-eng nodejs npm \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add rustfmt clippy \
 && cargo install --locked cargo-deny@0.20.2 \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

# the same release as in the Dockerfile
RUN set -eu; \
    case "$(uname -m)" in \
      aarch64) arch=arm64 sum=5acb4dcb2110d5e9fbaea2c8ce2b604418e3ad3a2ca56802a880ae47856d3f4a;; \
      *) arch=x64 sum=56a043d7a70a28d990a6dad6a72c84f7587d41c5ed763c830da58e06e3fcbc3b;; \
    esac; \
    curl -fsSL --retry 3 -o /tmp/p.tgz "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8218/pdfium-linux-$arch.tgz"; \
    echo "$sum  /tmp/p.tgz" | sha256sum -c --quiet -; \
    mkdir -p /opt/whitepaper; tar xzf /tmp/p.tgz -C /opt/whitepaper lib/libpdfium.so; rm /tmp/p.tgz

# Registry cache and build output live in named volumes, so any uid can run it without
# writing build output into the source tree.
RUN mkdir -p /cargo /target && chmod 1777 /cargo /target
ENV CARGO_HOME=/cargo \
    CARGO_TARGET_DIR=/target \
    PATH=/usr/local/cargo/bin:$PATH
ENV npm_config_cache=/tmp/npm-cache
USER 1000:1000
WORKDIR /src
