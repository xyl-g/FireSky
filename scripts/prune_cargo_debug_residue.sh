#!/usr/bin/env bash
# Python's standard library provides portable paths and Cargo-compatible locks.
# Keep complete debug generations; Python uses Cargo's existing build lock.
# FIRESKY_BUILD_RESIDUE_KEEP=2 retains the newest generations per crate.
# FIRESKY_BUILD_RESIDUE_DRY=1 reports candidates without deleting files.
set -euo pipefail
exec python3 "$(dirname "$0")/prune_cargo_debug_residue.py" "$@"
