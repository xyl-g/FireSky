#!/usr/bin/env python3
"""Verify release version, lockfile, mobile build number, and changelog consistency."""

from __future__ import annotations

import argparse
import pathlib
import re
import sys


ROOT = pathlib.Path(__file__).resolve().parent.parent


def parse_cargo_package_version(path: pathlib.Path) -> str:
    text = path.read_text(encoding="utf-8")
    in_package = False
    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            in_package = line == "[package]"
            continue
        if in_package:
            m = re.match(r'^version\s*=\s*"([^"]+)"', line)
            if m:
                return m.group(1).strip()
    raise ValueError(f"Missing [package] version in {path}")


def parse_cargo_lock_versions(path: pathlib.Path) -> dict[str, list[str]]:
    text = path.read_text(encoding="utf-8")
    versions: dict[str, list[str]] = {}
    blocks = re.split(r"(?m)^\[\[package\]\]\s*$", text)
    for block in blocks[1:]:
        name_m = re.search(r'(?m)^name\s*=\s*"([^"]+)"\s*$', block)
        ver_m = re.search(r'(?m)^version\s*=\s*"([^"]+)"\s*$', block)
        if name_m and ver_m:
            versions.setdefault(name_m.group(1), []).append(ver_m.group(1).strip())
    return versions


def parse_ios_project_yml(path: pathlib.Path) -> tuple[str, str]:
    text = path.read_text(encoding="utf-8")
    mkt_m = re.search(r'(?m)^\s*MARKETING_VERSION:\s*"?([^"\s#]+)"?\s*$', text)
    cur_m = re.search(r'(?m)^\s*CURRENT_PROJECT_VERSION:\s*"?([^"\s#]+)"?\s*$', text)
    if not mkt_m or not cur_m:
        raise ValueError(f"Missing MARKETING_VERSION or CURRENT_PROJECT_VERSION in {path}")
    return mkt_m.group(1), cur_m.group(1)


def parse_ios_pbxproj(path: pathlib.Path) -> tuple[list[str], list[str]]:
    text = path.read_text(encoding="utf-8")
    mkt = [
        m.group(1).strip('"')
        for m in re.finditer(r'(?m)^\s*MARKETING_VERSION\s*=\s*([^;\s]+)\s*;', text)
    ]
    cur = [
        m.group(1).strip('"')
        for m in re.finditer(r'(?m)^\s*CURRENT_PROJECT_VERSION\s*=\s*([^;\s]+)\s*;', text)
    ]
    return mkt, cur


def parse_android_gradle(path: pathlib.Path) -> tuple[str, int]:
    text = path.read_text(encoding="utf-8")
    code_m = re.search(r'(?m)^\s*versionCode\s*=\s*(\d+)\s*$', text)
    name_m = re.search(r'(?m)^\s*versionName\s*=\s*"([^"]+)"\s*$', text)
    if not code_m or not name_m:
        raise ValueError(f"Missing versionCode or versionName in {path}")
    return name_m.group(1).strip(), int(code_m.group(1))


def extract_changelog_section(path: pathlib.Path, version: str) -> str:
    prefix = f"## v{version} "
    lines = path.read_text(encoding="utf-8").splitlines()
    capturing = False
    section: list[str] = []
    for line in lines:
        if line.startswith(prefix):
            capturing = True
            continue
        if capturing and line.startswith("## v"):
            break
        if capturing:
            section.append(line)
    return "\n".join(section).strip()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--strict-mobile",
        action="store_true",
        help="Require iOS MARKETING_VERSION and Android versionName to match engine version.",
    )
    parser.add_argument(
        "--tag",
        default="",
        help="Optional release tag/ref (e.g. v2.6.10). v* tags imply --strict-mobile and must match engine version.",
    )
    args = parser.parse_args()

    errors: list[str] = []

    engine_toml = ROOT / "engine" / "Cargo.toml"
    mobile_toml = ROOT / "engine-mobile" / "Cargo.toml"
    engine_lock = ROOT / "engine" / "Cargo.lock"
    mobile_lock = ROOT / "engine-mobile" / "Cargo.lock"
    ios_yml = ROOT / "apps" / "mobile-ios" / "project.yml"
    ios_pbx = ROOT / "apps" / "mobile-ios" / "FireSkyMobile.xcodeproj" / "project.pbxproj"
    android_gradle = ROOT / "apps" / "mobile-android" / "app" / "build.gradle.kts"
    changelog = ROOT / "CHANGELOG.md"

    engine_ver = parse_cargo_package_version(engine_toml)
    mobile_ver = parse_cargo_package_version(mobile_toml)
    if mobile_ver != engine_ver:
        errors.append(
            f"engine-mobile/Cargo.toml version ({mobile_ver}) != engine/Cargo.toml version ({engine_ver})"
        )

    eng_lock_pkgs = parse_cargo_lock_versions(engine_lock)
    mob_lock_pkgs = parse_cargo_lock_versions(mobile_lock)

    if eng_lock_pkgs.get("firesky-engine") != [engine_ver]:
        errors.append(
            f"engine/Cargo.lock firesky-engine={eng_lock_pkgs.get('firesky-engine')} != [{engine_ver}]"
        )
    if mob_lock_pkgs.get("engine-mobile") != [mobile_ver]:
        errors.append(
            f"engine-mobile/Cargo.lock engine-mobile={mob_lock_pkgs.get('engine-mobile')} != [{mobile_ver}]"
        )
    if mob_lock_pkgs.get("firesky-engine") != [engine_ver]:
        errors.append(
            f"engine-mobile/Cargo.lock firesky-engine={mob_lock_pkgs.get('firesky-engine')} != [{engine_ver}]"
        )

    ios_yml_mkt, ios_yml_cur = parse_ios_project_yml(ios_yml)
    try:
        if int(ios_yml_cur) <= 0:
            errors.append(f"apps/mobile-ios/project.yml CURRENT_PROJECT_VERSION must be > 0, got {ios_yml_cur}")
    except ValueError:
        errors.append(f"apps/mobile-ios/project.yml CURRENT_PROJECT_VERSION is not an integer: {ios_yml_cur}")

    pbx_mkt, pbx_cur = parse_ios_pbxproj(ios_pbx)
    if len(pbx_mkt) < 2:
        errors.append(f"Expected >= 2 MARKETING_VERSION entries in {ios_pbx}, found {len(pbx_mkt)}")
    if any(v != ios_yml_mkt for v in pbx_mkt):
        errors.append(
            f"iOS project.pbxproj MARKETING_VERSION {pbx_mkt} != project.yml ({ios_yml_mkt})"
        )
    if len(pbx_cur) < 2:
        errors.append(f"Expected >= 2 CURRENT_PROJECT_VERSION entries in {ios_pbx}, found {len(pbx_cur)}")
    if any(v != ios_yml_cur for v in pbx_cur):
        errors.append(
            f"iOS project.pbxproj CURRENT_PROJECT_VERSION {pbx_cur} != project.yml ({ios_yml_cur})"
        )

    android_ver, android_code = parse_android_gradle(android_gradle)
    if not android_ver:
        errors.append("apps/mobile-android/app/build.gradle.kts versionName is empty")
    if android_code <= 0:
        errors.append(
            f"apps/mobile-android/app/build.gradle.kts versionCode must be > 0, got {android_code}"
        )

    section = extract_changelog_section(changelog, engine_ver)
    if not section:
        errors.append(f"CHANGELOG.md missing non-empty '## v{engine_ver} ' section")

    tag_name = args.tag.strip().removeprefix("refs/tags/")
    strict_mobile = args.strict_mobile
    if tag_name.startswith("v") and not tag_name.startswith("mobile-v"):
        strict_mobile = True
        tag_ver = tag_name[1:]
        if tag_ver != engine_ver:
            errors.append(f"Release tag '{tag_name}' version ({tag_ver}) != engine/Cargo.toml ({engine_ver})")

    if strict_mobile:
        if ios_yml_mkt != engine_ver:
            errors.append(
                f"iOS MARKETING_VERSION ({ios_yml_mkt}) != engine/Cargo.toml ({engine_ver}) with --strict-mobile"
            )
        if android_ver != engine_ver:
            errors.append(
                f"Android versionName ({android_ver}) != engine/Cargo.toml ({engine_ver}) with --strict-mobile"
            )

    if errors:
        for err in errors:
            print(f"ERROR: {err}", file=sys.stderr)
        return 1

    print(
        "OK release versions: "
        f"engine={engine_ver}, engine-mobile={mobile_ver}, "
        f"ios={ios_yml_mkt}({ios_yml_cur}, x{len(pbx_mkt)}/{len(pbx_cur)}), "
        f"android={android_ver}({android_code}), "
        f"changelog=v{engine_ver}({len(section)} chars)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
