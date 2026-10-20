# The image `node scripts/build.ts linux` builds the linux-x64-gnu pack compiler in. Bookworm's
# glibc 2.36 is the oldest a consumer's Linux CI needs: the compiler links the glibc it is built
# against, and runs on that one or any newer.
FROM node:24-bookworm-slim

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl g++ gcc libc6-dev patch unzip \
  && rm -rf /var/lib/apt/lists/*

ARG RUSTUP
ARG RUSTUP_SHA256
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN curl -sSfo /tmp/rustup-init "$RUSTUP" \
  && echo "$RUSTUP_SHA256  /tmp/rustup-init" | sha256sum -c - \
  && chmod +x /tmp/rustup-init \
  && /tmp/rustup-init -y --profile minimal --default-toolchain none --no-modify-path \
  && rm /tmp/rustup-init

COPY rust-toolchain.toml /toolchain/
RUN cd /toolchain && rustup toolchain install
