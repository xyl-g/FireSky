# syntax=docker/dockerfile:1.7

# ── Stage 1: independent Rust runtime (engine + merged scoring core) ───────
FROM rust:1.91-bookworm AS engine-chef
RUN cargo install cargo-chef --version 0.1.74 --locked
WORKDIR /build/engine

FROM engine-chef AS engine-planner
COPY engine/Cargo.toml engine/Cargo.lock engine/build.rs ./
COPY engine/src ./src
RUN cargo chef prepare --recipe-path recipe.json

FROM engine-chef AS engine-builder
COPY --from=engine-planner /build/engine/recipe.json recipe.json
# Export the dependency layer itself: GHA does not persist cache mounts.
RUN cargo chef cook --release --locked --recipe-path recipe.json
COPY engine/Cargo.toml engine/Cargo.lock engine/build.rs ./
COPY engine/src ./src
RUN cargo build --release --locked

# ── Stage 2: shared browser web frontend ────────────────────────────────────
FROM node:22-bookworm AS frontend-builder
WORKDIR /build/apps/shared-web
COPY apps/shared-web/package.json apps/shared-web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY apps/shared-web .
RUN npm run build

# ── Stage 3: runtime ────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

ENV FIRESKY_WORKSPACE=/app \
    FIRESKY_HTTP_ALLOW_REMOTE=1 \
    FIRESKY_WEB_ROOT=/app/frontend/build \
    FIRESKY_RESOURCE_DIR=/app/resources/app-data \
    FIRESKY_REQUIRE_APP_RESOURCES=1 \
    FIRESKY_ECCODES_LIBRARY=libeccodes.so.0 \
    ECCODES_DEFINITION_PATH=/usr/share/eccodes/definitions \
    ECCODES_SAMPLES_PATH=/usr/share/eccodes/samples \
    FIRESKY_CACHE_ROOT=/data/cache/firesky \
    FIRESKY_GFS_CACHE_DIR=/data/cache/firesky/gfs \
    FIRESKY_ECMWF_CACHE_DIR=/data/cache/firesky/ecmwf \
    FIRESKY_CAMS_CACHE_DIR=/data/cams \
    FIRESKY_REPORT_DIR=/data/reports/web \
    FIRESKY_HSD_CACHE_DIR=/data/cache/firesky/himawari-hsd \
    FIRESKY_POINT_CACHE_DIR=/data/cache/firesky/point-forecasts \
    FIRESKY_REGIONAL_CACHE_DIR=/data/cache/firesky/regional-forecasts \
    FIRESKY_MAP_CACHE_DIR=/data/cache/firesky/map-frames \
    FIRESKY_STATE_DIR=/data/state \
    FIRESKY_SETTINGS_DIR=/data/state/settings \
    FIRESKY_TASK_HISTORY_DIR=/data/state/tasks

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libeccodes0 libbz2-1.0 wget \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=engine-builder /build/engine/target/release/firesky-engine /usr/local/bin/firesky-engine
COPY --from=frontend-builder /build/apps/shared-web/dist /app/frontend/build
COPY resources/app-data /app/resources/app-data
COPY docker/entrypoint.sh /usr/local/bin/firesky-entrypoint

RUN useradd --system --uid 10001 --create-home firesky \
    && mkdir -p /data/cache/firesky /data/cams /data/reports /data/logs /data/state \
    && chown -R firesky:users /app /data \
    && chmod 0755 /usr/local/bin/firesky-entrypoint \
    && chmod -R a-w /app/resources/app-data

USER 10001
WORKDIR /data
EXPOSE 8765
ENTRYPOINT ["firesky-entrypoint"]
CMD ["firesky-engine", "http", "--workspace", "/app", "--host", "0.0.0.0", "--port", "8765"]
