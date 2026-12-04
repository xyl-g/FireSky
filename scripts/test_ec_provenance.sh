#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
FIXTURE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/firesky-ec-provenance.XXXXXX")"
trap 'rm -rf "$FIXTURE_DIR"' EXIT
for source in \
    "$ROOT/apps/macos/Sources/FireSkyNative/ECReportProvenance.swift" \
    "$ROOT/apps/mobile-ios/FireSkyMobile/Model/ECReportProvenance.swift"; do
    swiftc -parse-as-library -swift-version 5 -module-cache-path "$FIXTURE_DIR/modules" \
        "$source" "$ROOT/apps/macos/Tests/ECProvenanceChecks.swift" -o "$FIXTURE_DIR/checks"
    "$FIXTURE_DIR/checks"
done
