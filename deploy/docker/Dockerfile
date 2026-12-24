# syntax=docker/dockerfile:1.7@sha256:a57df69d0ea827fb7266491f2813635de6f17269be881f696fbfdf2d83dda33e
# From Pley's deploy/docker/Dockerfile (https://github.com/pley-media-server/pley,
# commit 3451249c2), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
#
# Bosh and its transcoder on Debian 13, with FFmpeg 9 and the GPU drivers
# for Intel, AMD and NVIDIA and, on arm64, Rockchip's video engines (MPP,
# RGA) (specs/ops.md#where-it-runs):
#
#   docker build -f deploy/docker/Dockerfile -t bosh .
#   docker run -d -p 127.0.0.1:2674:2674 -v ./config:/config -v /srv/media:/media:ro bosh
#
# deploy/docker/README.md runs it with Docker Compose, locked down.
#
# Every image it builds from is pinned to the digest of all its platforms,
# with its tag beside it. `bun scripts/pin-images.mjs` moves them on, before
# each release (docs/RELEASING.md#making-a-release) and after Rust or Bun is
# updated.

# FFmpeg and libplacebo: Pley's recipe (deploy/ffmpeg there), as Pley
# publishes it, pinned by digest: 9.1, the image Pley's own Dockerfile
# names from commit 280997b26 (#468), with jellyfin-ffmpeg's CUDA and
# VideoToolbox patches and Pley's (NVIDIA's own tone mapping and subtitles).
# Bosh builds its own from the same recipe once the repository has its own
# organization (phase 1d). Its arm64 build has Rockchip's MPP and RGA (Pley
# #361), which make that FFmpeg GPLv3.
ARG FFMPEG_IMAGE=ghcr.io/pley-media-server/pley-ffmpeg:9.1-d96710a240aa@sha256:5e5e7c7fe45d0d992251108390e6ac663d9466963da77c28dfe701c78ead1498
# The runtime's, for each platform below.
ARG DEBIAN_IMAGE=debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
FROM ${FFMPEG_IMAGE} AS ffmpeg

# ---- web client -------------------------------------------------------------
FROM oven/bun:1.4.4-slim@sha256:1846adf22496bd711036aae8be147e57bdebbaea2e5264e3e0b5af1db187d9a4 AS web
WORKDIR /src
COPY web/package.json web/bun.lock web/
RUN cd web && bun install --frozen-lockfile
# Its API client is generated from the server's OpenAPI document.
COPY crates/api/openapi.json crates/api/
# The words it shares with the server (web/src/limits/data.ts).
COPY crates/i18n/locales crates/i18n/locales
# The countries it shares with the server (web/src/live/region.tsx).
COPY crates/live/src/countries.txt crates/live/src/
COPY web web
RUN cd web && bun run build

# ---- Rust binaries ----------------------------------------------------------
FROM rust:1.99.1-trixie@sha256:8a4e90c7946b74626488b1446f712c0fe0ed1a596cbd3d871684bc9c5433ae07 AS build
# The commit shown beside the version: the build context has no .git.
ARG BOSH_COMMIT=unknown
ENV BOSH_COMMIT=$BOSH_COMMIT
# When given, Cargo takes these over Cargo.toml's release profile: CI's
# check of a pull request compiles sooner with them.
ARG CARGO_PROFILE_RELEASE_LTO
ARG CARGO_PROFILE_RELEASE_CODEGEN_UNITS
ARG CARGO_PROFILE_RELEASE_OPT_LEVEL
WORKDIR /src
# The image has rust-toolchain.toml's Rust. On the first cargo command
# rustup adds any component the file names that it lacks.
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY .sqlx .sqlx
COPY crates crates
COPY tools tools
# Embedded in the server by release builds.
COPY --from=web /src/web/dist web/dist
# The project's keys for metadata services, which only releases are given
# (specs/scanning.md#project-keys): as secrets, since a build argument stays
# in the image's history. Without them Bosh is built with none.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    --mount=type=secret,id=BOSH_TMDB_KEY \
    --mount=type=secret,id=BOSH_FANART_KEY \
    for key in BOSH_TMDB_KEY BOSH_FANART_KEY; do \
        if [ -s "/run/secrets/$key" ]; then export "$key=$(cat "/run/secrets/$key")"; fi; \
    done \
    && cargo build --release --locked -p bosh -p transcoder \
    && install -Dm755 target/release/bosh target/release/bosh-transcoder -t /out/bin

# ---- runtime ----------------------------------------------------------------
# The license label per platform (LICENSING.md): Bosh's, and FFmpeg's beside
# it, which is GPLv2 on amd64 and GPLv3 on arm64, where it takes Rockchip's
# MPP (Apache-2.0 and MIT) and RGA (Apache-2.0). TARGETARCH is BuildKit's
# own: declared without a value it would be empty.
FROM ${DEBIAN_IMAGE} AS runtime-amd64
LABEL org.opencontainers.image.licenses="AGPL-3.0-only AND GPL-2.0-or-later AND LGPL-2.1-or-later"
FROM ${DEBIAN_IMAGE} AS runtime-arm64
LABEL org.opencontainers.image.licenses="AGPL-3.0-only AND GPL-3.0-or-later AND LGPL-2.1-or-later AND Apache-2.0 AND MIT"
# build-packages.yml names this stage, to build it anew for publishing.
FROM runtime-${TARGETARCH} AS runtime
ARG BOSH_COMMIT=unknown
LABEL org.opencontainers.image.title="Bosh" \
      org.opencontainers.image.description="The Bosh media server, with its transcoder and FFmpeg" \
      org.opencontainers.image.revision=$BOSH_COMMIT
# Mesa brings VAAPI for AMD and Vulkan for AMD and Intel. Intel's own VAAPI
# driver and the runtime FFmpeg's Quick Sync encoders load (oneVPL) exist
# for amd64 only; Intel's is the one from Debian's non-free section, as the
# free one leaves 6th to 10th generation GPUs transcoding on the CPU unless
# the host loads their HuC firmware. NVIDIA's container toolkit brings its
# driver's libraries; the OpenCL loader learns of NVIDIA's from the file
# below. No program keeps a setuid or setgid bit, so nothing in the image
# can gain privileges, even run without no-new-privileges.
COPY --from=ffmpeg /usr/ /usr/
RUN --mount=type=bind,from=ffmpeg,source=/packages,target=/tmp/ffmpeg-packages \
    apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates tini $(cat /tmp/ffmpeg-packages) \
        libvulkan1 mesa-vulkan-drivers mesa-va-drivers \
    && if [ "$(dpkg --print-architecture)" = amd64 ]; then \
        sed -i 's/^Components: main$/Components: main non-free/' /etc/apt/sources.list.d/debian.sources \
        && apt-get update \
        && apt-get install -y --no-install-recommends intel-media-va-driver-non-free libmfx-gen1.2; \
    fi \
    && rm -rf /var/lib/apt/lists/* \
    && ldconfig \
    && ffmpeg -hide_banner -version >/dev/null \
    && mkdir -p /etc/OpenCL/vendors && echo libnvidia-opencl.so.1 > /etc/OpenCL/vendors/nvidia.icd \
    && find / -xdev -perm /6000 -type f -exec chmod a-s {} + \
    && useradd --uid 1000 --user-group --no-create-home --home-dir /config --shell /usr/sbin/nologin bosh \
    && mkdir -p /config /media && chown bosh:bosh /config && chmod 700 /config

# Bosh and its transcoder side by side (it starts the one beside it), and
# `bosh`, the script that runs Bosh as an ordinary user however the
# container is started (bosh.sh).
COPY --from=build /out/bin/ /usr/local/lib/bosh/
COPY --chmod=755 deploy/docker/bosh.sh /usr/local/bin/bosh
# Bosh's license. FFmpeg's and libplacebo's, with their sources, are in
# /usr/share/doc/ffmpeg and /usr/share/doc/libplacebo, and on arm64 MPP's
# and RGA's in /usr/share/doc/rockchip-mpp and /usr/share/doc/librga;
# Debian's packages keep theirs in /usr/share/doc/<package>/copyright.
COPY LICENSE /usr/share/doc/bosh/LICENSE.txt
COPY LICENSING.md /usr/share/doc/bosh/

# HOME is /config for any user the container runs as, so the GPU drivers'
# shader caches land in the one writable folder. Started as root (Synology,
# Unraid, TrueNAS), Bosh runs as PUID:PGID (bosh.sh); started as a user, as
# that user.
# The address isn't set here, so bosh.toml's `listen` can change it (an
# environment variable would win over the file); its default is every
# address, port 2674. `bosh health` reads it from the same places, so give
# it as BOSH_LISTEN or in bosh.toml, not as a flag to `bosh run`.
ENV BOSH_DATA_DIR=/config \
    HOME=/config \
    PUID=1000 \
    PGID=1000 \
    NVIDIA_DRIVER_CAPABILITIES=compute,video,utility,graphics
VOLUME ["/config"]
EXPOSE 2674
HEALTHCHECK --interval=30s --timeout=10s --start-period=60s --start-interval=2s \
    CMD ["bosh", "health"]
# Bosh finishes what it's doing within 30 seconds of a stop: run it with
# `--stop-timeout 30` (Docker's default is 10).
STOPSIGNAL SIGTERM
ENTRYPOINT ["tini", "--", "bosh"]
