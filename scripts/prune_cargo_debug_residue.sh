#!/usr/bin/env bash
# Python's standard library provides portable paths and Cargo-compatible locks.
set -euo pipefail
exec python3 "$(dirname "$0")/prune_cargo_debug_residue.py" "$@"
