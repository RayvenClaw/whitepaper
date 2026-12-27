# Toolchain image for linting, testing and building the Android app in mobile/ (CI and local gates).
# Never shipped. The SDK parts are fetched directly and checked against pinned SHA-256 sums, so no
# sdkmanager and no Gradle: mobile/build-apk.sh drives cargo, javac, d8, aapt2 and apksigner itself.
FROM rust:1.100-trixie

RUN apt-get update \
 && apt-get install -y --no-install-recommends openjdk-21-jdk-headless unzip zip python3 fonts-dejavu-core \
 && rm -rf /var/lib/apt/lists/* \
 && rustup component add rustfmt clippy \
 && rustup target add aarch64-linux-android x86_64-linux-android \
 && cargo install --locked cargo-deny@0.20.2 \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

ENV ANDROID_HOME=/opt/android
ENV ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/30.0.16248370
RUN set -eu; \
    fetch() { curl -fsSL --retry 3 -o /tmp/p.zip "https://dl.google.com/android/repository/$1"; \
              echo "$2  /tmp/p.zip" | sha256sum -c --quiet -; mkdir -p /tmp/p; unzip -q /tmp/p.zip -d /tmp/p; \
              mkdir -p "$(dirname "$3")"; mv /tmp/p/* "$3"; rm -rf /tmp/p /tmp/p.zip; }; \
    fetch platform-36_r02.zip 37607369a28c5b640b3a7998868d45898ebcb777565a0e85f9acf36f29631d2e $ANDROID_HOME/platforms/android-36; \
    fetch build-tools_r36_linux.zip 5d9ac77fb6ff43d9da518a337b4fcf8f9097113df531d99ccefe80ef7ce8250b $ANDROID_HOME/build-tools/36.0.0; \
    fetch android-ndk-r30-linux.zip 753611f410d002cfcd3f3dc2ef49aad532089d3180b436c060a90bf0fcb64df2 $ANDROID_NDK_ROOT; \
    rm -rf $ANDROID_NDK_ROOT/simpleperf $ANDROID_NDK_ROOT/sources/third_party

# The PDF renderer, the same project the server's image uses, at a pinned release: one copy per
# Android ABI for the APK and one for the tests on the build host. The licences of what is in it, and what it was built from, go into the app (notices.py).
RUN set -eu; mkdir -p /opt/pdfium; cd /opt/pdfium; \
    fetch() { curl -fsSL --retry 3 -o p.tgz "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8218/pdfium-$1.tgz"; \
              echo "$2  p.tgz" | sha256sum -c --quiet -; mkdir -p "$3"; tar xzf p.tgz -C "$3" --strip-components=1 lib/libpdfium.so; rm p.tgz; }; \
    fetch android-arm64 a6c7d074a41e049d61b6ca748fa87baed9da92db2e70f66e84cfd371db425aa3 arm64-v8a; \
    fetch android-x64 938d8a941e280c494900a64c81e9b3bb184a71774c02db9973d0040ac38c03b2 x86_64; \
    fetch linux-x64 56a043d7a70a28d990a6dad6a72c84f7587d41c5ed763c830da58e06e3fcbc3b host; \
    curl -fsSL --retry 3 -o p.tgz "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium%2F8218/pdfium-android-arm64.tgz"; \
    echo "a6c7d074a41e049d61b6ca748fa87baed9da92db2e70f66e84cfd371db425aa3  p.tgz" | sha256sum -c --quiet -; \
    mkdir licenses; tar xzf p.tgz -C licenses --strip-components=1 licenses; tar xzfO p.tgz LICENSE >licenses/PDFium.txt; tar xzfO p.tgz revinfo.json >licenses/revinfo.json; rm p.tgz

RUN mkdir -p /cargo /target && chmod 1777 /cargo /target
ENV CARGO_HOME=/cargo \
    CARGO_TARGET_DIR=/target \
    PDFIUM_DIR=/opt/pdfium \
    PATH=/usr/local/cargo/bin:$PATH
USER 1000:1000
WORKDIR /src
