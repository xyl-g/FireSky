# Cargo debug cleanup

Both Rust manifests use `debug = "line-tables-only"` for line numbers and
backtraces. Restore variable-level debugging for the appropriate manifest:

```bash
CARGO_PROFILE_DEV_DEBUG=2 cargo test --manifest-path engine/Cargo.toml --locked
```

Preview before removing superseded build generations:

```bash
FIRESKY_BUILD_RESIDUE_DRY=1 make prune-build
make prune-build
```

Requires Python 3's standard library on macOS/Linux; no GNU/BSD `stat` dependency.
The default roots are `engine/target` and `engine-mobile/target`. Only debug
profiles, including target-triple debug profiles, are eligible. The recognized
layout is `build/<crate>/<16-hex-hash>/out`; unknown layouts are reported and skipped.
Two newest generations per crate are retained; set `FIRESKY_BUILD_RESIDUE_KEEP=3`
to retain more (minimum one). Retained `.rcgu.o` objects remain intact.
Removed generations are deleted directly, without Trash. Reported disk blocks
are estimates, not guaranteed free-space gains on hard-linked/snapshot filesystems.

Cleanup holds Cargo's exclusive `.cargo-lock` for each debug profile and skips
active builds or missing locks. Filesystem roots, the home directory and symlink
roots are rejected; nested directory links are not followed. Release artifacts,
weather caches, reports and task history are preserved. Cargo rebuilds removed
configurations when needed again.

Successful macOS packaging attempts cleanup automatically. Set
`FIRESKY_BUILD_CLEAN=0` to disable it, or `FIRESKY_BUILD_RESIDUE_DRY=1` to preview.
Cleanup failure prints a warning and does not replace a successful package result.

Tests delete only temporary fixtures and verify a small Cargo rebuild:

```bash
python3 -m unittest discover -s scripts -p 'test_prune_cargo_debug_residue.py'
```
