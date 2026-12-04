"""Prune old Cargo debug generations on macOS/Linux, holding Cargo's build lock."""

import fcntl
import os
from pathlib import Path
import re
import shutil
import sys


def directory(path):
    return not path.is_symlink() and path.is_dir()


def profiles(root):
    direct = root / "debug"
    if directory(direct):
        yield direct
    for child in sorted(root.iterdir()):
        if directory(child) and child.name not in {"debug", "release"}:
            profile = child / "debug"
            if directory(profile) and re.fullmatch(r"[\w]+(?:-[\w]+){2,}", child.name):
                yield profile


def candidates(profile, keep):
    build = profile / "build"
    if not directory(build):
        print(f"skip unrecognized layout: {profile}")
        return []
    result = []
    for crate in sorted(build.iterdir()):
        if not directory(crate):
            continue
        generations = [p for p in crate.iterdir()
                       if directory(p) and re.fullmatch(r"[0-9a-f]{16}", p.name)
                       and directory(p / "out")]
        if not generations:
            print(f"skip unrecognized crate layout: {crate}")
            continue
        generations.sort(key=lambda p: (p.stat().st_mtime_ns, p.name), reverse=True)
        result.extend(generations[keep:])
    return result


def allocated_bytes(path):
    total = path.lstat().st_blocks * 512
    for base, dirs, files in os.walk(path, followlinks=False):
        for name in dirs + files:
            total += (Path(base) / name).lstat().st_blocks * 512
    return total


def prune(roots, keep, dry):
    seen = set()
    removed = size = failed = 0
    for root in roots:
        for profile in profiles(root):
            if profile in seen:
                continue
            seen.add(profile)
            lock = profile / ".cargo-lock"
            try:
                # Never create or replace Cargo's sentinel, including in dry-run.
                fd = os.open(lock, os.O_RDONLY | os.O_NOFOLLOW)
                with os.fdopen(fd, "rb") as handle:
                    fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    for path in candidates(profile, keep):
                        amount = allocated_bytes(path)
                        print(f"{'would prune' if dry else 'prune'}: {path}")
                        if not dry:
                            shutil.rmtree(path)
                        removed += 1
                        size += amount
            except BlockingIOError:
                print(f"skip active Cargo build: {profile}")
            except FileNotFoundError:
                print(f"skip missing Cargo lock/layout: {profile}")
            except OSError as error:
                print(f"skip {profile}: {error}", file=sys.stderr)
                failed += 1
    verb = "would prune" if dry else "pruned"
    print(f"{verb} {removed} generation(s), ~{size // (1024 * 1024)} MiB "
          f"{'estimated' if dry else 'removed (not a free-disk guarantee)'}; {failed} failure(s)")
    return int(failed > 0)


def main(args):
    value = os.environ.get("FIRESKY_BUILD_RESIDUE_KEEP", "2")
    dry = os.environ.get("FIRESKY_BUILD_RESIDUE_DRY", "0")
    if not re.fullmatch(r"[0-9]+", value) or int(value) < 1 or dry not in {"0", "1"} or not args:
        print("usage: prune_cargo_debug_residue.sh <cargo-target-dir>...; "
              "KEEP must be positive; DRY must be 0 or 1", file=sys.stderr)
        return 2
    roots = []
    for arg in args:
        path = Path(os.path.abspath(arg))
        if path == Path(path.anchor) or path == Path.home() or len(path.parts) < 3:
            print(f"refusing unsafe root: {path}", file=sys.stderr)
            return 2
        if any(p.is_symlink() for p in [path, *path.parents]):
            print(f"refusing symlink root: {path}", file=sys.stderr)
            return 2
        if path.exists():
            if not directory(path) or not ((path / "debug/.cargo-lock").is_file()
                                         or (path / "release/.cargo-lock").is_file()
                                         or (path / "CACHEDIR.TAG").is_file()
                                         or any(profiles(path))):
                print(f"refusing non-Cargo target root: {path}", file=sys.stderr)
                return 2
            roots.append(path)
    return prune(roots, int(value), dry == "1")


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
