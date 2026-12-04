import fcntl
import os
from pathlib import Path
import subprocess
import shutil
import tempfile
import time
import unittest

SCRIPT = Path(__file__).with_name('prune_cargo_debug_residue.sh')


class PruneTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve() / 'target with spaces'
        self.profile = self.root / 'debug'
        self.profile.mkdir(parents=True)
        (self.profile / '.cargo-lock').touch()
        self.generations = []
        for i in range(4):
            gen = self.profile / 'build/crate' / f'{i:016x}'
            (gen / 'out').mkdir(parents=True)
            (gen / 'out/unit.rcgu.o').write_bytes(b'object')
            os.utime(gen, (1000 + i, 1000 + i))
            self.generations.append(gen)
        self.release = self.root / 'release/build/crate/0000000000000000/out'
        self.release.mkdir(parents=True)
        (self.release / 'keep').touch()

    def run_prune(self, *args, **env):
        return subprocess.run(['bash', str(SCRIPT), *(str(p) for p in (args or (self.root,)))],
                              env={**os.environ, 'FIRESKY_BUILD_RESIDUE_KEEP': '2',
                                   'FIRESKY_BUILD_RESIDUE_DRY': '0', **env},
                              text=True, capture_output=True)

    def test_dry_run_and_generation_retention(self):
        result = self.run_prune(FIRESKY_BUILD_RESIDUE_DRY='1')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('would prune 2 generation(s)', result.stdout)
        self.assertTrue(all(p.exists() for p in self.generations))
        result = self.run_prune(self.root, self.root)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('pruned 2 generation(s)', result.stdout)
        self.assertEqual([p.exists() for p in self.generations], [False, False, True, True])
        self.assertTrue((self.generations[-1] / 'out/unit.rcgu.o').exists())
        self.assertTrue((self.release / 'keep').exists())
        self.assertIn('pruned 0 generation(s)', self.run_prune().stdout)

    def test_active_build_is_skipped(self):
        with (self.profile / '.cargo-lock').open('rb') as handle:
            fcntl.flock(handle, fcntl.LOCK_EX)
            result = self.run_prune()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('skip active Cargo build', result.stdout)
            self.assertTrue(all(p.exists() for p in self.generations))

    def test_cross_target_and_symlink_protection(self):
        cross = self.root / 'aarch64-apple-ios/debug'
        cross.mkdir(parents=True)
        (cross / '.cargo-lock').touch()
        cross_generations = []
        for i in range(3):
            gen = cross / 'build/crate' / f'{i:016x}'
            (gen / 'out').mkdir(parents=True)
            os.utime(gen, (1000 + i, 1000 + i))
            cross_generations.append(gen)
        outside = self.root.parent / 'business-cache'
        outside.mkdir()
        (outside / 'keep').touch()
        (self.profile / 'build/link').symlink_to(outside, target_is_directory=True)
        (self.generations[0] / 'out/link').symlink_to(outside, target_is_directory=True)
        result = self.run_prune()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((outside / 'keep').exists())
        self.assertEqual([p.exists() for p in cross_generations], [False, True, True])
        link = self.root.parent / 'target-link'
        link.symlink_to(self.root, target_is_directory=True)
        self.assertEqual(self.run_prune(link).returncode, 2)

    def test_bad_parameters_and_dangerous_roots(self):
        for value in ['0', '-1', 'invalid', '']:
            self.assertEqual(self.run_prune(FIRESKY_BUILD_RESIDUE_KEEP=value).returncode, 2)
        self.assertEqual(self.run_prune('/').returncode, 2)
        self.assertEqual(self.run_prune(self.root.parent).returncode, 2)
        self.assertEqual(self.run_prune(FIRESKY_BUILD_RESIDUE_DRY='invalid').returncode, 2)

    def test_release_only_target_is_a_noop(self):
        root = self.root.parent / 'mobile-target'
        (root / 'aarch64-apple-ios/release').mkdir(parents=True)
        (root / 'CACHEDIR.TAG').touch()
        artifact = root / 'aarch64-apple-ios/release/libengine.a'
        artifact.write_bytes(b'release')
        result = self.run_prune(root)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('pruned 0 generation(s)', result.stdout)
        self.assertEqual(artifact.read_bytes(), b'release')

    def test_missing_lock_and_legacy_layout_are_preserved(self):
        (self.profile / '.cargo-lock').unlink()
        before = list(self.profile.rglob('*.rcgu.o'))
        result = self.run_prune()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('skip missing Cargo lock', result.stdout)
        self.assertEqual(before, list(self.profile.rglob('*.rcgu.o')))


    @unittest.skipUnless(shutil.which('cargo'), 'Cargo unavailable')
    def test_real_cargo_build_cleanup_reuse_and_source_change(self):
        project = self.root.parent / 'fixture-crate'
        (project / 'src').mkdir(parents=True)
        (project / 'Cargo.toml').write_text('[package]\nname="prune-fixture"\nversion="0.1.0"\nedition="2021"\n')
        source = project / 'src/main.rs'
        source.write_text('fn main() { println!("first"); }')
        target = self.root.parent / 'real-target'
        env = {**os.environ, 'CARGO_TARGET_DIR': str(target)}
        for i in range(4):
            env['RUSTFLAGS'] = f'--cfg fixture_{i}'
            result = subprocess.run(['cargo', 'build', '--offline', '--manifest-path', str(project / 'Cargo.toml')],
                                    env=env, text=True, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
        result = self.run_prune(target)
        self.assertEqual(result.returncode, 0, result.stderr)
        command = ['cargo', 'run', '--offline', '--manifest-path', str(project / 'Cargo.toml')]
        result = subprocess.run(command, env=env, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), 'first')
        env['RUSTFLAGS'] = '--cfg fixture_0'
        result = subprocess.run(command, env=env, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), 'first')
        source.write_text('fn main() { println!("second"); }')
        result = subprocess.run(command, env=env, text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), 'second')

    @unittest.skipUnless(shutil.which('cargo'), 'Cargo unavailable')
    def test_lock_is_compatible_with_a_real_running_cargo_build(self):
        project = self.root.parent / 'lock-fixture'
        (project / 'src').mkdir(parents=True)
        (project / 'Cargo.toml').write_text('[package]\nname="lock-fixture"\nversion="0.1.0"\nedition="2021"\n')
        (project / 'src/main.rs').write_text('fn main() {}')
        (project / 'build.rs').write_text('''fn main() {
            let marker = std::env::var("PRUNE_FIXTURE_MARKER").unwrap();
            std::fs::write(marker, "locked").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(4));
        }''')
        target = self.root.parent / 'lock-target'
        marker = self.root.parent / 'started'
        process = subprocess.Popen(['cargo', 'build', '--offline', '--manifest-path', str(project / 'Cargo.toml')],
                                   env={**os.environ, 'CARGO_TARGET_DIR': str(target),
                                        'PRUNE_FIXTURE_MARKER': str(marker)},
                                   text=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        try:
            deadline = time.monotonic() + 30
            while not marker.exists() and process.poll() is None and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertTrue(marker.exists(), 'Cargo fixture did not reach its build script')
            result = self.run_prune(target)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('skip active Cargo build', result.stdout)
            _, errors = process.communicate(timeout=30)
            self.assertEqual(process.returncode, 0, errors)
        finally:
            if process.poll() is None:
                process.kill()
                process.communicate()


if __name__ == '__main__':
    unittest.main()
