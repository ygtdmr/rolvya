import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('ci', Path(__file__).with_name('ci.py'))
ci = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ci)
REAL_ROOT = ci.ROOT


class RepositoryChecks(unittest.TestCase):
    def setUp(self):
        environment = patch.dict(os.environ, {'CI_BASE_SHA': '', 'CI_HEAD_SHA': ''})
        environment.start()
        self.addCleanup(environment.stop)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        ci.ROOT = Path(self.temp.name)
        self.addCleanup(setattr, ci, 'ROOT', REAL_ROOT)
        subprocess.run(['git', 'init', '-q', str(ci.ROOT)], check=True)
        for name in ('LICENSE', '.github/CODEOWNERS', '.github/rulesets/main.json', '.github/rulesets/release-tags.json'):
            self.write(name, (REAL_ROOT / name).read_text())

    def write(self, name, text):
        path = ci.ROOT / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        subprocess.run(['git', 'add', '--', name], cwd=ci.ROOT, check=True)

    def test_documentation_only_has_no_fake_application_checks(self):
        data = ci.inventory()
        self.assertFalse(data['rust'])
        self.assertFalse(data['web'])
        ci.repository_check()

    def test_missing_document_link_fails(self):
        self.write('README.md', '[Missing](absent.md)')
        with self.assertRaisesRegex(ValueError, 'missing relative link'):
            ci.repository_check()

    def test_examples_and_external_links_are_not_local_targets(self):
        self.write('README.md', '[External](https://example.com)\n```md\n[Example](absent.md)\n```\n')
        ci.repository_check()

    def test_unclosed_fence_fails(self):
        self.write('README.md', '```python\nexample\n')
        with self.assertRaisesRegex(ValueError, 'unclosed'):
            ci.repository_check()

    def test_codeowners_policy_drift_fails(self):
        self.write('.github/CODEOWNERS', '* @someone-else\n')
        with self.assertRaisesRegex(ValueError, 'CODEOWNERS'):
            ci.repository_check()

    def test_license_removal_fails(self):
        self.write('LICENSE', 'Different terms')
        with self.assertRaisesRegex(ValueError, 'MIT'):
            ci.repository_check()

    def test_graph_artifacts_fail(self):
        self.write('graphify-out/graph.json', '{}')
        with self.assertRaisesRegex(ValueError, 'Graphify'):
            ci.repository_check()

    def test_rust_needs_a_lockfile(self):
        self.write('Cargo.toml', '[package]\nname="example"\nversion="0.1.0"')
        with self.assertRaisesRegex(ValueError, 'lockfile'):
            ci.inventory()

    def test_rust_needs_a_pinned_toolchain(self):
        self.write('Cargo.toml', '[workspace]')
        self.write('Cargo.lock', '')
        with self.assertRaisesRegex(ValueError, 'rust-toolchain'):
            ci.inventory()
        self.write('rust-toolchain.toml', '[toolchain]\nchannel="stable"')
        with self.assertRaisesRegex(ValueError, 'exact stable'):
            ci.inventory()
        self.write('rust-toolchain.toml', '[toolchain]\nchannel="1.90.0"')
        self.assertTrue(ci.inventory()['rust'])

    def test_workspace_members_do_not_duplicate_rust_jobs(self):
        self.write('Cargo.toml', '[workspace]\nmembers=["crates/example"]')
        self.write('crates/example/Cargo.toml', '[package]\nname="example"\nversion="0.1.0"')
        self.write('Cargo.lock', '')
        self.write('rust-toolchain.toml', '[toolchain]\nchannel="1.90.0"')
        self.assertEqual(ci.inventory()['rust_manifests'], ['Cargo.toml'])

    def test_unreviewed_node_service_location_fails(self):
        self.write('apps/backend/package.json', '{}')
        with self.assertRaisesRegex(ValueError, 'Unreviewed Node'):
            ci.inventory()

    def test_excluded_or_nested_unchecked_rust_manifest_cannot_escape_checks(self):
        self.write('Cargo.toml', '[workspace]\nmembers=["crates/checked"]\nexclude=["tools/unchecked"]')
        self.write('crates/checked/Cargo.toml', '[package]\nname="checked"\nversion="0.1.0"')
        self.write('tools/unchecked/Cargo.toml', '[workspace]\n[package]\nname="unchecked"\nversion="0.1.0"')
        self.write('Cargo.lock', '')
        self.write('rust-toolchain.toml', '[toolchain]\nchannel="1.99.1"')
        metadata = {'workspace_roots': [str(ci.ROOT)], 'packages': [
            {'id': 'checked', 'manifest_path': str(ci.ROOT / 'crates/checked/Cargo.toml')},
            # Being a dependency is insufficient: workspace tests do not test it.
            {'id': 'unchecked', 'manifest_path': str(ci.ROOT / 'tools/unchecked/Cargo.toml')},
        ], 'workspace_members': ['checked']}
        data = ci.inventory()
        files = ci.tracked_files()
        self.assertEqual(data['rust_manifests'], ['Cargo.toml'])
        with patch.object(ci, 'inventory', return_value=data), \
                patch.object(ci, 'tracked_files', return_value=files), \
                patch.object(ci.subprocess, 'check_output', return_value=json.dumps({
                    **metadata, 'workspace_root': str(ci.ROOT)}).encode()), \
                patch.object(ci.subprocess, 'run') as commands:
            with self.assertRaisesRegex(ValueError, 'Unchecked Rust manifest.*tools/unchecked'):
                ci.rust_check()
            commands.assert_not_called()

    def test_verified_workspace_runs_every_command_of_the_part(self):
        self.write('Cargo.toml', '[workspace]')
        self.write('Cargo.lock', '')
        self.write('rust-toolchain.toml', '[toolchain]\nchannel="1.99.1"')
        data, files = ci.inventory(), ci.tracked_files()
        metadata = {'workspace_root': str(ci.ROOT), 'packages': [], 'workspace_members': []}
        with patch.object(ci, 'inventory', return_value=data), \
                patch.object(ci, 'tracked_files', return_value=files), \
                patch.object(ci.subprocess, 'check_output', return_value=json.dumps(metadata)), \
                patch.object(ci.subprocess, 'run') as commands:
            ci.rust_check('lint')
        self.assertEqual([call.args[0] for call in commands.call_args_list], ci.rust_commands('Cargo.toml', 'lint'))

    def test_rust_parts_together_cover_the_whole_gate(self):
        whole = ci.rust_commands('Cargo.toml')
        parts = {part: ci.rust_commands('Cargo.toml', part) for part in ci.RUST_PARTS}
        self.assertEqual(parts['lint'], whole[:2])
        test = whole[2]
        self.assertEqual(test[:2], ['cargo', 'test'])
        # Every part keeps the package and feature selection of the whole run.
        for part in ('unit-a', 'unit-b', 'integration'):
            for command in parts[part]:
                self.assertEqual(command[:len(test)], test)
        select = {part: [command[len(test):] for command in parts[part]] for part in parts if part != 'lint'}
        # The same filters select one half of the library tests and skip the other.
        self.assertEqual(select['unit-a'], [['--lib', '--', *ci.UNIT_A_FILTERS]])
        self.assertEqual(select['unit-b'], [['--lib', '--', *[a for f in ci.UNIT_A_FILTERS for a in ('--skip', f)]]])
        self.assertEqual(select['integration'], [['--bins', '--examples', '--test', '*'], ['--doc']])

    def test_ci_workflow_runs_every_rust_part_and_requires_split_jobs(self):
        workflow = (REAL_ROOT / '.github/workflows/ci.yml').read_text()
        self.assertIn(f"part: [{', '.join(ci.RUST_PARTS)}]", workflow)
        self.assertIn('needs: [repository, rust-parts]', workflow)
        self.assertIn('needs: [repository, web-static, browser]', workflow)
        self.assertIn('needs: [repository, secrets, rust, audit, web, release]', workflow)
        # No build candidate is published before every check and both builds passed.
        self.assertIn('needs: [repository, secrets, rust, web, release-build, release-rebuild]', workflow)
        self.assertIn('diff --recursive --no-dereference candidate independent-candidate', workflow)

    def test_manifest_coverage_accepts_verified_roots_and_members_only(self):
        self.write('Cargo.toml', '[workspace]')
        self.write('crates/checked/Cargo.toml', '[package]')
        self.write('tools/independent/Cargo.toml', '[package]')
        ci.verify_rust_manifest_coverage({
            'workspace_roots': [str(ci.ROOT), str(ci.ROOT / 'tools/independent')],
            'packages': [
                {'id': 'checked', 'manifest_path': str(ci.ROOT / 'crates/checked/Cargo.toml')},
                {'id': 'independent', 'manifest_path': str(ci.ROOT / 'tools/independent/Cargo.toml')},
            ], 'workspace_members': ['checked', 'independent']})

    def test_manifest_symlink_cannot_alias_unchecked_package_sources(self):
        self.write('Cargo.toml', '[workspace]')
        self.write('crates/checked/Cargo.toml', '[package]')
        alias = ci.ROOT / 'tools/unchecked/Cargo.toml'
        alias.parent.mkdir(parents=True)
        alias.symlink_to('../../crates/checked/Cargo.toml')
        subprocess.run(['git', 'add', 'tools/unchecked/Cargo.toml'], cwd=ci.ROOT, check=True)
        with self.assertRaisesRegex(ValueError, 'Unchecked Rust manifest'):
            ci.verify_rust_manifest_coverage({
                'workspace_roots': [str(ci.ROOT)],
                'packages': [{'id': 'checked', 'manifest_path': str(ci.ROOT / 'crates/checked/Cargo.toml')}],
                'workspace_members': ['checked']})

    def test_frontend_cannot_silently_skip_scripts_or_lockfile(self):
        self.write('apps/web/package.json', '{}')
        with self.assertRaisesRegex(ValueError, 'Frontend requires scripts'):
            ci.inventory()
        package = {'scripts': {script: 'example' for script in
            ('lint', 'typecheck', 'test:ci', 'build', 'verify:dist', 'check:browser-assets')}}
        self.write('apps/web/package.json', json.dumps(package))
        with self.assertRaisesRegex(ValueError, 'lockfile'):
            ci.inventory()
        self.write('apps/web/package-lock.json', '{}')
        self.assertTrue(ci.inventory()['web'])

    def test_sql_migrations_need_an_explicit_replay_gate(self):
        self.write('migrations/0001.sql', 'CREATE TABLE example (id INTEGER PRIMARY KEY);')
        with self.assertRaisesRegex(ValueError, 'replay gate'):
            ci.inventory()

    def test_migration_replay_cannot_hide_in_a_skipped_rust_job(self):
        self.write('migrations/0001.sql', 'CREATE TABLE example (id INTEGER PRIMARY KEY);')
        self.write('.github/scripts/check-migrations.sh', 'exit 0\n')
        with self.assertRaisesRegex(ValueError, 'Rust workspace'):
            ci.inventory()

    def weaken(self, name, change):
        path = f'.github/rulesets/{name}.json'
        ruleset = json.loads((REAL_ROOT / path).read_text())
        change(ruleset, {rule['type']: rule.get('parameters') for rule in ruleset['rules']})
        self.write(path, json.dumps(ruleset))

    def test_rulesets_that_require_self_approval_fail(self):
        for key, value in [('require_code_owner_review', True), ('required_approving_review_count', 1), ('require_last_push_approval', True)]:
            with self.subTest(key):
                self.weaken('main', lambda _, rules: rules['pull_request'].update({key: value}))
                with self.assertRaisesRegex(ValueError, 'must not require self-approval'):
                    ci.repository_check()

    def test_rulesets_with_a_bypass_or_without_enforcement_fail(self):
        for name in ('main', 'release-tags'):
            for key, value in [('enforcement', 'disabled'), ('bypass_actors', [{'actor_id': 5}])]:
                with self.subTest(name=name, key=key):
                    self.weaken(name, lambda ruleset, _: ruleset.update({key: value}))
                    with self.assertRaisesRegex(ValueError, f'Ruleset {name} must be active without bypass'):
                        ci.repository_check()
            self.weaken(name, lambda *_: None)
        ci.repository_check()

    def test_rulesets_cannot_exclude_refs(self):
        for name in ('main', 'release-tags'):
            with self.subTest(name):
                self.weaken(name, lambda ruleset, _: ruleset['conditions']['ref_name'].update(exclude=['refs/heads/main']))
                with self.assertRaisesRegex(ValueError, f'Ruleset {name} must cover'):
                    ci.repository_check()

    def test_every_protection_rule_is_mandatory(self):
        for name in ('main', 'release-tags'):
            for rule in json.loads((REAL_ROOT / f'.github/rulesets/{name}.json').read_text())['rules']:
                with self.subTest(name=name, rule=rule['type']):
                    self.weaken(name, lambda ruleset, _: ruleset['rules'].remove(rule))
                    with self.assertRaisesRegex(ValueError, f'Ruleset {name} must'):
                        ci.repository_check()
            self.weaken(name, lambda *_: None)

    def test_weaker_main_rule_parameters_fail(self):
        for rule, change in [
                ('required_status_checks', {'strict_required_status_checks_policy': False}),
                ('required_status_checks', {'required_status_checks': [{'context': 'Required checks'}]}),
                ('code_scanning', {'code_scanning_tools': []}),
                ('pull_request', {'allowed_merge_methods': ['merge', 'squash']}),
                ('pull_request', {'required_review_thread_resolution': False})]:
            with self.subTest(rule=rule, change=change):
                self.weaken('main', lambda _, rules: rules[rule].update(change))
                with self.assertRaisesRegex(ValueError, 'Ruleset main must'):
                    ci.repository_check()


if __name__ == '__main__':
    unittest.main()
