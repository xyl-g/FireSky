#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
FIXTURE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/firesky-preflight-checks.XXXXXX")"
trap 'rm -rf "$FIXTURE_DIR"' EXIT
SOURCES=()
while IFS= read -r source; do SOURCES+=("$source"); done < <(
    rg --files "$ROOT/apps/macos/Sources/FireSkyNative" -g '*.swift' -g '!FireSkyApp.swift'
)
swiftc -parse-as-library -swift-version 5 -target "$(uname -m)-apple-macos14.0" \
    "${SOURCES[@]}" "$ROOT/apps/macos/Tests/PreflightWorkflowChecks.swift" \
    -o "$FIXTURE_DIR/preflight-workflow-checks"
"$FIXTURE_DIR/preflight-workflow-checks"
