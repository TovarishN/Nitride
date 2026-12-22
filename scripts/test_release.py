"""Behavioral checks for release boundaries; no network or mocked build tools."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))


class TrainingTests(unittest.TestCase):
    def test_lsp_training_keeps_requested_documents_stable_until_shutdown(self):
        from unittest.mock import patch
        from release import train

        sessions = []

        def invoke(binary, args, env, data):
            messages = train.responses(data)
            sessions.append(messages)
            requested = False
            for message in messages:
                method = message['method']
                if method.startswith('textDocument/') and 'id' in message:
                    requested = True
                if requested:
                    self.assertNotIn(method, ['textDocument/didOpen',
                                             'textDocument/didChange',
                                             'textDocument/didClose'])
            return b''.join(train.frame({'id': m['id'], 'result': None})
                            for m in messages if 'id' in m)

        with patch.object(train, 'invoke', side_effect=invoke):
            train.lsp(Path('nitride'), {})
        self.assertEqual(len(sessions), 2)
        self.assertEqual([s[2]['params']['textDocument']['languageId'] for s in sessions],
                         ['portable', 'ngr'])
        for session in sessions:
            self.assertEqual(sum(m['method'] == 'textDocument/didChange' for m in session), 2)
            self.assertEqual(session[-2]['method'], 'shutdown')
            self.assertEqual(session[-1]['method'], 'exit')


class VersionTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for name in ['Cargo.toml', 'Cargo.lock', 'editors/vscode/package.json',
                     'editors/vscode/package-lock.json', 'editors/zed/extension.toml',
                     'editors/zed/Cargo.toml', 'editors/zed/Cargo.lock', 'scripts/version.py']:
            destination = self.root / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            if (ROOT / name).exists():
                shutil.copy2(ROOT / name, destination)
        members = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['members']
        for member in members:
            manifest = ROOT / member / 'Cargo.toml'
            destination = self.root / manifest.relative_to(ROOT)
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(manifest, destination)

    def run_version(self, *args):
        return subprocess.run([sys.executable, str(self.root / 'scripts/version.py'), *args],
                              capture_output=True, text=True)

    def test_set_keeps_manifests_locks_and_tag_in_sync(self):
        result = self.run_version('set', '1.2.3')
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.run_version('check', '--tag', 'v1.2.3')
        self.assertEqual(result.returncode, 0, result.stderr)
        import tomllib
        locked = tomllib.loads((self.root / 'Cargo.lock').read_text())
        self.assertEqual({p['version'] for p in locked['package']
                          if p['name'].startswith('nitride-')}, {'1.2.3'})
        by_name = {p['name']: p['version'] for p in locked['package'] if 'source' not in p}
        self.assertEqual(by_name['nitride'], '1.2.3')
        self.assertEqual(by_name['nitride-embedded-calculator'], '1.2.3')
        lock = json.loads((self.root / 'editors/vscode/package-lock.json').read_text())
        self.assertEqual(lock['version'], '1.2.3')
        self.assertEqual(lock['packages']['']['version'], '1.2.3')

    def test_invalid_version_never_changes_files(self):
        before = (self.root / 'Cargo.toml').read_bytes()
        for version in ['01.2.3', 'v1.2.3', '1.2', '1.2.3;echo bad']:
            self.assertNotEqual(self.run_version('set', version).returncode, 0)
        self.assertEqual((self.root / 'Cargo.toml').read_bytes(), before)

    def test_mismatch_and_wrong_tag_are_rejected(self):
        self.assertNotEqual(self.run_version('check', '--tag', 'v9.9.9').returncode, 0)
        package = self.root / 'editors/vscode/package.json'
        data = json.loads(package.read_text())
        data['version'] = '9.9.9'
        package.write_text(json.dumps(data))
        self.assertNotEqual(self.run_version('check').returncode, 0)

    def test_set_repairs_an_out_of_sync_extension_version(self):
        package = self.root / 'editors/vscode/package.json'
        data = json.loads(package.read_text())
        data['version'] = '9.9.9'
        package.write_text(json.dumps(data))
        result = self.run_version('set', '1.2.3')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.run_version('check', '--tag', 'v1.2.3').returncode, 0)




class LauncherTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.root = Path(cls.temp.name)
        cls.suffix = '.exe' if sys.platform == 'win32' else ''
        cls.launcher = cls.root / ('nitride' + cls.suffix)
        subprocess.run(['rustc', '--edition=2024', '-O', str(ROOT / 'scripts/release/launcher.rs'),
                        '-o', str(cls.launcher)], check=True, capture_output=True)
        fixture = cls.root / 'fixture.rs'
        fixture.write_text('fn main() { println!("{:?}", std::env::args().skip(1).collect::<Vec<_>>()); std::process::exit(7); }')
        cls.baseline = cls.root / ('nitride-baseline' + cls.suffix)
        subprocess.run(['rustc', str(fixture), '-o', str(cls.baseline)], check=True, capture_output=True)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def test_arguments_stdio_and_exit_status_survive_dispatch(self):
        result = subprocess.run([str(self.launcher), 'lsp', 'with space', 'ü'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(json.loads(result.stdout), ['lsp', 'with space', 'ü'])

    def test_missing_payload_fails_clearly(self):
        hidden = self.baseline.with_suffix('.hidden')
        self.baseline.rename(hidden)
        try:
            result = subprocess.run([str(self.launcher)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 2)
            self.assertIn('nitride-baseline', result.stderr)
        finally:
            hidden.rename(self.baseline)


class PackageTests(unittest.TestCase):
    def test_library_manifest_is_required_and_exact(self):
        from release import package as packaging
        data = {'version': 'test', 'platform': 'darwin-arm64', 'wasmtime': False,
                'variants': {'baseline': {'pgo': True, 'bolt': False}},
                'libraries': json.loads(packaging.LIBRARY_MANIFEST.read_text())['libraries']}
        packaging.verify_metadata(data, 'darwin-arm64', 'test')
        data['libraries'][0]['version'] = '9.0.0'
        with self.assertRaisesRegex(ValueError, 'library manifest'):
            packaging.verify_metadata(data, 'darwin-arm64', 'test')
        del data['libraries']
        with self.assertRaisesRegex(ValueError, 'library manifest'):
            packaging.verify_metadata(data, 'darwin-arm64', 'test')

    @unittest.skipIf(sys.platform == 'win32', 'Unix directory permissions')
    def test_readonly_container_payload_packages_and_tampering_is_rejected(self):
        from unittest.mock import patch
        sys.path.insert(0, str(ROOT / 'scripts'))
        from release import package as packaging
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            parent = root / 'target/native-release/darwin-arm64'
            payload = parent / 'payload'
            payload.mkdir(parents=True)
            (payload / 'nitride').write_bytes(b'release executable fixture')
            (payload / 'release.json').write_text(json.dumps({
                'version': packaging.version.check(), 'platform': 'darwin-arm64', 'wasmtime': False,
                'libraries': json.loads((packaging.ROOT / 'crates/nitride-stdlib/libraries/manifest.json').read_text())['libraries'],
                'variants': {'baseline': {'pgo': True, 'bolt': False}}}))
            (root / 'editors').mkdir()
            (root / 'editors/vscode').symlink_to(ROOT / 'editors/vscode')
            shutil.copy2(ROOT / 'README.md', root / 'README.md')
            parent.chmod(0o555)
            try:
                with patch.object(packaging, 'ROOT', root):
                    packaging.package('darwin-arm64', root / 'dist')
                    packaging.verify_assets(root / 'dist', ['darwin-arm64'])
                    archive = root / f'dist/nitride-{packaging.version.check()}-darwin-arm64.tar.gz'
                    archive.write_bytes(b'corrupted after upload')
                    with self.assertRaisesRegex(ValueError, 'checksum mismatch'):
                        packaging.verify_assets(root / 'dist', ['darwin-arm64'])
            finally:
                parent.chmod(0o755)

    def test_payload_without_pgo_packages_apart_and_never_passes_as_a_release(self):
        from unittest.mock import patch
        sys.path.insert(0, str(ROOT / 'scripts'))
        from release import package as packaging
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            payload = root / 'target/native-release/darwin-arm64-no-pgo/payload'
            payload.mkdir(parents=True)
            (payload / 'nitride').write_bytes(b'plain executable fixture')
            (payload / 'release.json').write_text(json.dumps({
                'version': packaging.version.check(), 'platform': 'darwin-arm64', 'wasmtime': False,
                'libraries': json.loads((packaging.ROOT / 'crates/nitride-stdlib/libraries/manifest.json').read_text())['libraries'],
                'variants': {'baseline': {'pgo': False, 'bolt': False}}}))
            (root / 'editors').mkdir()
            (root / 'editors/vscode').symlink_to(ROOT / 'editors/vscode')
            shutil.copy2(ROOT / 'README.md', root / 'README.md')
            with patch.object(packaging, 'ROOT', root):
                with self.assertRaises(FileNotFoundError):
                    packaging.package('darwin-arm64', root / 'dist')
                packaging.package('darwin-arm64', root / 'dist/no-pgo', pgo=False)
                with self.assertRaisesRegex(ValueError, 'missing PGO'):
                    packaging.verify_assets(root / 'dist/no-pgo', ['darwin-arm64'])


class PromotionTests(unittest.TestCase):
    def test_only_successful_rehearsals_of_the_exact_commit_are_eligible(self):
        sys.path.insert(0, str(ROOT / 'scripts'))
        from release.reuse import eligible_runs
        good = {'id': 10, 'head_sha': 'a' * 40, 'conclusion': 'success',
                'event': 'push', 'head_branch': 'codex/release-native'}
        runs = [good, {**good, 'id': 11, 'head_sha': 'b' * 40},
                {**good, 'id': 12, 'conclusion': 'failure'},
                {**good, 'id': 13, 'head_branch': 'main'},
                {**good, 'id': 14},
                {**good, 'id': 15, 'event': 'workflow_dispatch', 'head_branch': 'main'},
                {**good, 'id': 16, 'event': 'pull_request'}]
        self.assertEqual(eligible_runs(runs, 'a' * 40, 14), [15, 10])

    def test_expired_missing_or_duplicate_artifacts_cannot_be_promoted(self):
        from release.reuse import complete_artifacts
        wanted = {'native-linux-x64', 'native-win32-x64'}
        artifacts = [{'name': name, 'expired': False} for name in sorted(wanted)]
        self.assertTrue(complete_artifacts(artifacts, wanted))
        self.assertFalse(complete_artifacts(artifacts[:1], wanted))
        self.assertFalse(complete_artifacts([*artifacts, artifacts[0]], wanted))
        self.assertFalse(complete_artifacts([{**artifacts[0], 'expired': True}, artifacts[1]], wanted))

    def test_publication_rejects_dirty_or_different_source_commits(self):
        from release.package import verify_provenance
        verify_provenance({'commit': 'a' * 40, 'source_dirty': False}, 'a' * 40)
        for data in [{'commit': 'b' * 40, 'source_dirty': False},
                     {'commit': 'a' * 40, 'source_dirty': True}]:
            with self.assertRaises(ValueError):
                verify_provenance(data, 'a' * 40)


if __name__ == '__main__':
    unittest.main()


class GeneratedPgoTests(unittest.TestCase):
    def test_instrumented_build_profiles_build_scripts_too(self):
        # A build script that runs the generator parses the grammar with the
        # runtime, and its profile made the JSON bench 1.5-3.7% faster.
        import pgo_generated
        crate = Path('/work/app')
        plan = pgo_generated.plan(crate, 'app')
        for step, flag in [(plan.instrument, '-Cprofile-generate='), (plan.optimize, '-Cprofile-use=')]:
            self.assertNotIn('--target', step.command)
            self.assertEqual(step.command[step.command.index('--bin') + 1], 'app')
            self.assertTrue(any(f.startswith(flag) for f in step.rustflags), step.rustflags)
        self.assertEqual(Path(plan.instrument.env['LLVM_PROFILE_FILE']).parent, plan.raw)
        self.assertNotIn('LLVM_PROFILE_FILE', plan.optimize.env)
        self.assertNotEqual(plan.instrument.target_dir, plan.optimize.target_dir)
        self.assertEqual(plan.binary, crate / 'target/pgo/release/app')
        self.assertEqual(plan.instrumented, crate / 'target/pgo-gen/release/app')

    def test_missing_function_warnings_only_when_asked(self):
        # Build scripts get the profile flags too, so the warning lists
        # thousands of generator functions training never runs.
        import pgo_generated
        flag = '-Cllvm-args=-pgo-warn-missing-function'
        self.assertNotIn(flag, pgo_generated.plan(Path('/work/app'), 'app').optimize.rustflags)
        self.assertIn(flag, pgo_generated.plan(Path('/work/app'), 'app', warn_missing=True).optimize.rustflags)

    def test_training_commands_run_the_instrumented_binary(self):
        import pgo_generated
        plan = pgo_generated.plan(Path('/work/app'), 'app')
        self.assertEqual(pgo_generated.training(plan, ['loop "a b.json" 20', 'edit c.json 5']),
                         [[str(plan.instrumented), 'loop', 'a b.json', '20'],
                          [str(plan.instrumented), 'edit', 'c.json', '5']])
