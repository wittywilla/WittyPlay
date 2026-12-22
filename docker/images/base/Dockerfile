# syntax=docker/dockerfile:1
#
# WittyPlay's base image for standalone emulators (docker/images/README.md). It has an X server,
# PulseAudio, FFmpeg for the pipe stream, KasmVNC for the desktop fallback, xdotool and the input
# agent. It has no emulator: an image built FROM this one adds one, or the module mounts an
# installed one read-only at /opt/emulator.
#
# It never contains a BIOS, firmware, keys or games, and never will.
#
# Build from the WittyPlay repository's root (the input agent is built from source):
#   docker build -f docker/images/base/Dockerfile -t ghcr.io/wittywilla/wittyplay-emu-base:dev .

# Both base images are pinned by digest (the multi-platform index, read from Docker Hub on
# 2026-12-22), so a build can't be handed something else under the same tag. To move to newer
# ones: docker buildx imagetools inspect rust:1.100-trixie, and the same for debian.
ARG RUST_IMAGE=rust:1.100-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f
ARG DEBIAN_IMAGE=debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
# KasmVNC's own .deb for trixie, checked against GitHub's digest for each asset. A build for
# a platform with no hash here stops: nothing unchecked is ever installed.
ARG KASMVNC_VERSION=1.5.2
ARG KASMVNC_SHA256_AMD64=6ed957163275088a5ce52b525f82f145014e3289699d576ce26745a4249407f8
ARG KASMVNC_SHA256_ARM64=904615b506c517242f3da3ff2eacd349013fc8cdb2dc205e5e4dad4ec6f62fa9

# ---------------------------------------------------------------- the input agent
FROM ${RUST_IMAGE} AS agent
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p wittyplay-inputagent --bin wittyplay-input-agent \
 && install -D target/release/wittyplay-input-agent /out/wittyplay-input-agent

# ---------------------------------------------------------------- the image
FROM ${DEBIAN_IMAGE}
ARG KASMVNC_VERSION
ARG KASMVNC_SHA256_AMD64
ARG KASMVNC_SHA256_ARM64
ARG TARGETARCH

ENV DEBIAN_FRONTEND=noninteractive \
    LANG=C.UTF-8

RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl \
      xvfb x11-utils xdotool \
      pulseaudio pulseaudio-utils \
      ffmpeg \
      libgl1 libopengl0 libegl1 libgles2 libvulkan1 mesa-vulkan-drivers libgl1-mesa-dri \
      libfuse2t64 fonts-dejavu-core tini \
 && case "${TARGETARCH}" in \
      amd64) kasm_sha="${KASMVNC_SHA256_AMD64}" ;; \
      arm64) kasm_sha="${KASMVNC_SHA256_ARM64}" ;; \
      *) echo "no checked KasmVNC download for ${TARGETARCH}" >&2; exit 1 ;; \
    esac \
 && curl -fsSL --proto '=https' -o /tmp/kasmvnc.deb \
      "https://github.com/kasmtech/KasmVNC/releases/download/v${KASMVNC_VERSION}/kasmvncserver_debian_trixie_${KASMVNC_VERSION}_${TARGETARCH}.deb" \
 && echo "${kasm_sha}  /tmp/kasmvnc.deb" | sha256sum -c - \
 && apt-get install -y --no-install-recommends /tmp/kasmvnc.deb \
 && rm -f /tmp/kasmvnc.deb \
 && apt-get purge -y curl && apt-get autoremove -y \
 && rm -rf /var/lib/apt/lists/*

# uid 1000, the user every session runs as. The spec sets it too (--user 1000:1000); this makes
# its name and home exist. The home is a tmpfs at run time.
RUN groupadd -g 1000 emu \
 && useradd -u 1000 -g 1000 -d /home/emu -s /usr/sbin/nologin -M emu \
 && usermod -aG ssl-cert emu 2>/dev/null || true \
 && mkdir -p /home/emu /game /saves /bios /opt/emulator /run/app \
 && chown 1000:1000 /home/emu /run/app

COPY --from=agent /out/wittyplay-input-agent /usr/local/bin/wittyplay-input-agent
COPY docker/images/base/entrypoint.sh /usr/local/bin/wittyplay-entrypoint
RUN chmod 0755 /usr/local/bin/wittyplay-entrypoint /usr/local/bin/wittyplay-input-agent

USER 1000:1000
WORKDIR /home/emu
EXPOSE 6901 7000
ENTRYPOINT ["/usr/local/bin/wittyplay-entrypoint"]
