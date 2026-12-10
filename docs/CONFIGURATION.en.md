# Configuration Reference

> Every configuration surface of firesky: YAML files, environment variables,
> precedence rules. 中文版：[CONFIGURATION.md](CONFIGURATION.md)

## 1. Files & precedence

| Layer | Location | Notes |
|---|---|---|
| Explicit | `load_settings(path)` / python call | highest |
| Env var | `FIRESKY_CONFIG=/path/to/your.yaml` | next |
| Bundled default | `src/firesky/config/web_server.yaml` | fallback (server boots even if missing) |

The container image ships `docker/web_server.yaml` (cache dirs under the
`/data` volume), activated via `FIRESKY_CONFIG=/app/etc/web_server.yaml`.

Verify the effective config: `make contract` (algorithm/cache_version) plus
the startup log lines.

## 2. `web_server.yaml` — every field

```yaml
server:
  host: 127.0.0.1            # bind address; keep 127.0.0.1 behind a reverse proxy
  port: 8765                 # API + SPA on one port
  workers: null              # parallel prediction processes; null = auto (≤ physical cores recommended)
  aerosol_source: cams       # auto | cams | fallback
                             #   cams = CAMS cache only (clear error when missing)
                             #   fallback = Open-Meteo air-quality AOD when CAMS cache is missing (degraded, flagged in responses)
  report_dir: reports/web    # cached JSON forecast report directory
  gfs_cache_dir: .cache/firesky/gfs                # GRIB2 + mmap decode cache
  ecmwf_cache_dir: .cache/firesky/ecmwf            # EC open-data cache
  map_cache_dir: .cache/firesky/map-frames         # v25 map frames
  regional_cache_dir: .cache/firesky/regional-forecasts   # v125 regional results + summaries
  point_cache_dir: .cache/firesky/point-forecasts  # point-forecast cache
  satellite_cache_dir: .cache/firesky/himawari-hsd        # HSD compact cache (large — configure pruning)
  satellite_warmup_token: null  # local admin token for satellite warmup endpoints; required for public deploys
  forecast_cache_seconds: 300   # in-memory forecast response TTL
  regional_refresh_payload: null  # optional fixed regional-refresh args

logging:
  level: INFO           # DEBUG | INFO | WARNING | ERROR
  dir: logs             # daily rotation
  app_name: firesky
  when: midnight        # rotation trigger
  backup_count: 14      # retained days
```

## 3. Environment variables (`FIRESKY_*`)

### 3.1 Core runtime

| Variable | Default | Meaning |
|---|---|---|
| `FIRESKY_CONFIG` | bundled yaml | config file path (§1) |
| `FIRESKY_NATIVE_LIBRARY_PATH` | auto-search | explicit dylib path (required inside the Docker image) |
| `FIRESKY_NATIVE_VARIANT` | auto | `cpu` / `gpu` / `cpu-pgo` — variant dylib selection |
| `FIRESKY_COMPUTE_BACKEND` | auto | `auto` / `cpu` / `gpu` — requests may also override per payload |
| `FIRESKY_REDIS_ADDR` / `_PASSWORD` / `_DB` / `_TTL_SECONDS` | empty (off) | optional Redis: only caches the `/data/latest/refresh` cycle probe; every failure degrades gracefully |

### 3.2 Downloads & concurrency

| Variable | Default | Meaning |
|---|---|---|
| `FIRESKY_GFS_DOWNLOAD_WORKERS` | 4 | NOMADS concurrent downloads |
| `FIRESKY_GFS_DOWNLOAD_ATTEMPTS` | 4 | retries per file |
| `FIRESKY_GFS_DECODE_WORKERS` | 2 | GRIB2 decode threads |
| `FIRESKY_ECMWF_DOWNLOAD_WORKERS` | 4 | EC download concurrency |
| `FIRESKY_REGIONAL_DERIVE_WORKERS` | auto | regional column-derivation processes |
| `FIRESKY_NATIONAL_BATCH_MIN_POINTS` | 64 | minimum points for the shared regional batch |
| `FIRESKY_DIAGNOSTIC_COMPRESSION_LEVEL` | 3 | diagnostic bundle zlib level (0–9) |

### 3.3 Native scorer knobs (performance / debugging — leave defaults)

Rust sounding and fire-cloud diagnostics:

| Variable | Default | Meaning |
|---|---|---|
| `FIRESKY_INCLUDE_SOUNDING_LEVELS` | Desktop point: on; regional ranking: off | `1/true/on` enables, `0/false/off` disables. Adds GFS 100/150/900/950/975/1000 hPa, 2 m temperature/dewpoint and 10 m wind; EC adds 100/150/1000 hPa and available 10 m wind. Explicit request configuration takes precedence. |
| `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL` | `legacy` | `er_markov` opts into two-state solar-path transmission with temperature-dependent extinction and 1 km substeps. Quality thresholds have not been recalibrated for this model. Compare freshly computed results. |

Optional arrays leave the GFS 11-level, EC 9-level and 24-column scoring contracts intact. Old caches remain readable with sounding limitations. When downloading is allowed, old EC/GFS raw caches attempt a sounding upgrade and fall back on non-cancelled failure; unavailable optional fields remain optional. `derived_cache` persists optional sounding arrays and upgrades legacy entries once when sounding is requested. Saved reports are not rewritten.

The diagnostic RPC `compute_fire_cloud_probe` and HTTP `POST /api/v1/firesky/forecasts/probe` default to `mode="hybrid"`; `sunsetbot_compat` selects upstream empirical optics. This setting is independent of the national scorer environment variable. Probe/Skew-T chart UI is not yet wired into apps; macOS Settings includes the `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL` (`legacy` / `er_markov`, default `legacy`) selector.

All optional; defaults are production values. The authoritative list:
`grep -rhoE 'FIRESKY_[A-Z0-9_]+' engine/src | sort -u`.

| Group | Representative variables | Purpose |
|---|---|---|
| Tiered memory limit | `FIRESKY_NATIVE_MEMORY_LIMIT` (`M`/`G` size or `auto`/`system`; unset defaults by host RAM and caps at `6 GiB` above `12 GiB` RAM; minimum `512 MiB`), `FIRESKY_NATIVE_DIAG_MEMORY_POLICY` | sets the active `Minimal / Low / Balanced / High / Ultra` tier (table below); `auto`/`system` scales to 45% of host RAM clamped to `2–24 GiB` |
| Temporal cache mode | `FIRESKY_NATIVE_EXACT_TEMPORAL_KEYS` (exact bit-level keys), `FIRESKY_NATIVE_LEGACY_QUANTIZED_TEMPORAL_KEYS` (legacy `Quantized120`); defaults to `Consistent120` when unset | temporal-key quantization for the shared motion / layer caches. `Consistent120` uses self-consistent 120 s buckets (`left+right == span`); `Exact` bounds/retains hot keys under the motion cap |
| Shared path caches | `FIRESKY_NATIVE_SHARED_SOLAR_PATH_SAMPLE_MIN_OBSERVERS` (2048), `FIRESKY_NATIVE_SHARED_SOLAR_PATH_*_MAX_BYTES` (tier-bounded, no longer an independent 8 GiB), `DISABLE_SHARED_SOLAR_PATH_SAMPLE_CACHE` | solar-path templates shared above the observer threshold; `*_MAX_BYTES` accepts raw bytes or `M`/`G` suffixes, and `DISABLE_*` sheds caches |
| Shared geometry caches | `FIRESKY_NATIVE_SHARED_MOTION_MAX_BYTES` / `DISABLE_SHARED_MOTION_CACHE` / `DISABLE_SHARED_TERRAIN_CACHE` / `DISABLE_SHARED_WIND_CACHE` / `DISABLE_SHARED_AEROSOL_COLUMN_CACHE` | cross-observer advection clouds / wind / terrain / aerosol columns; motion cap scales from `512 MiB` to `4 GiB` by tier |
| Multi-bearing legs | `DISABLE_MULTI_BEARING_PATH_CACHE` / `ENABLE_MULTI_BEARING_PATH_AEROSOL_SAMPLE_CACHE` / `MULTI_BEARING_PATH_MIN_OBSERVERS` / `FIRESKY_NATIVE_SHARED_SOLAR_PATH_MULTI_*_MAX_BYTES` | observer-return multi-bearing expansion |
| Experimental solar light cache | `FIRESKY_NATIVE_EXPERIMENTAL_SOLAR_LIGHT_CACHE` (default off; `off|auto|consistent120|q<deg>`), `FIRESKY_NATIVE_SOLAR_LIGHT_CACHE_MAX_BYTES` (accepts `M`/`G` or `0` to disable) | opt-in lossy solar-leg reuse cache (`< 2048` observers capped at `256 MiB` by default); enforces `1.6×` `hashbrown` backing-table atomic budget |
| Compact veto ledger | `FIRESKY_NATIVE_KEEP_VETO_LEDGER` (computed only when `compact_results=false` unless set) | skips unused veto-ledger compositor passes in `compact_results=true` with bitwise-identical `out[0..77]`; set to restore `out[77..82]` |
| GPU (optional feature) | `FIRESKY_GPU_REDUCTION_MIN_TARGETS` (2048), `GPU_MIN_FEATURES`, `DISABLE_NATIONAL_GPU_*`, `NATIONAL_GPU_*_MAX_BYTES`, `ENABLE_NATIONAL_PROFILE_GPU` | only meaningful with `--features gpu`; ignore in the CPU minimal set |
| NEON | `FIRESKY_NATIVE_DISABLE_NEON_BLOCKING` (NEON on by default) | aarch64 blocking and intersection vectorisation switch |
| Diagnostics | `FIRESKY_NATIVE_DIAG_MEMORY_POLICY` / `FIRESKY_NATIVE_DIAG_SHARED_MOTION_KEYS` / `FIRESKY_NATIVE_DIAG_SOLAR_RAY_BUNDLES` / `CANONICAL_PATH_DIAG` … | debugging / validation |

**Unified tiered memory policy (`NativeCacheMemoryPolicy`)**

- Default process limit when `FIRESKY_NATIVE_MEMORY_LIMIT` is unset: `<= 6 GiB RAM → 2.5 GiB`, `<= 8 GiB → 3.5 GiB`, `<= 12 GiB → 4.5 GiB`, `> 12 GiB → 6.0 GiB` (fallback `6.0 GiB` if RAM detection is unavailable).
- Tier table and per-cache default caps:

| Tier | `limit_bytes` range | `motion_cache` | `path_single` | `path_multi` | `path_sample` | `path_multi_sample` | `solar_light` | `experimental=auto` solar mode |
|---|---|---:|---:|---:|---:|---:|---:|---|
| `Minimal` | `<= 3 GiB` | 512 MiB | 256 MiB | 256 MiB | 256 MiB | 256 MiB | 0 | off |
| `Low` | `3 < limit <= 4.5 GiB` | 1,536 MiB | 512 MiB | 512 MiB | 512 MiB | 512 MiB | 0 | off |
| `Balanced` (desktop default) | `4.5 < limit <= 7 GiB` | 3,072 MiB | 1,536 MiB | 1,024 MiB | 2,048 MiB | 1,024 MiB | 512 MiB | `consistent120` |
| `High` | `7 < limit <= 10 GiB` | 3,072 MiB | 2,048 MiB | 1,536 MiB | 4,096 MiB | 1,536 MiB | 2,048 MiB | `q0.100` |
| `Ultra` | `> 10 GiB` | 4,096 MiB | 2,048 MiB | 1,536 MiB | 8,192 MiB | 2,048 MiB | 4,096 MiB | `q0.050` |

> Note: unless explicitly overridden via per-cache `*_MAX_BYTES`, every shared cache inherits the active tier limit above (rather than defaulting independently to 8 GiB). Under the default `6.0 GiB` `Balanced` tier on the 12-07 national GFS benchmark (36,685 observers + 694 cities), peak RSS is `5.12 GiB` (`5.22 GiB` with experimental `q0.10` enabled). Acceptance still measures real process RSS and physical footprint including worker buffers and outputs.

## 4. `pyproject.toml` extras

```bash
pip install -e .              # engine + backend
pip install -e ".[dev]"       # + pytest
pip install -e ".[cams]"      # + cdsapi (CAMS downloads, needs an ADS key)
```

## 5. Frontend configuration (`apps/shared-web/`)

> Updated 2026-11-13: the shared Web SPA now lives in `apps/shared-web/`;
> `make frontend`, Docker and the engine's default static root all build that
> package. The old `frontend/` (SvelteKit) remains in the tree pending a merge
> and is no longer the default frontend.

- API base: dev mode uses the vite proxy (`/api/v1/firesky` → `127.0.0.1:8765`);
  production is same-origin served — nothing to configure;
- The build output `apps/shared-web/dist` is served by the backend's SPA
  fallback (override with `FIRESKY_WEB_ROOT`).
