"""Exercise signing decisions without accessing a keychain or changing a bundle."""
import runpy
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

deploy = runpy.run_path(str(Path(__file__).resolve().parents[1] / "deploy-mac.py"))
select = deploy["signing_identity"]
verify = deploy["verify_update"]


class SigningTests(unittest.TestCase):
    def test_only_developer_id_application(self):
        a, b = "A" * 40, "B" * 40
        listing = f'  1) {a} "Apple Development: Test"\n  2) {b} "Developer ID Application: Test"'
        self.assertEqual(select(listing, None), b)
        for requested in ("-", a, "Test"):
            with self.assertRaises(SystemExit):
                select(listing, requested)
        with self.assertRaises(SystemExit):
            select("", None)
        listing += f'\n  3) {a} "Developer ID Application: Other"'
        with self.assertRaises(SystemExit):
            select(listing, None)
        self.assertEqual(select(listing, b.lower()), b)

    def test_migration_and_team_change(self):
        with tempfile.TemporaryDirectory() as directory:
            old = Path(directory)
            new = old / "updated.app"
            helper = Path("Contents/MacOS/szchat-helper")
            team = 'certificate leaf[subject.OU] = "TEAM"'
            rules = {new: team, new / helper: team, old: 'cdhash H"00"', old / helper: 'cdhash H"01"'}
            with patch.dict(verify.__globals__, requirement=rules.__getitem__):
                verify(new, [old])
                rules[old] = rules[old / helper] = team
                verify(new, [old])
                for path in (new, new / helper):
                    for rule in (team.replace("TEAM", "OTHER"), 'cdhash H"02"'):
                        rules[path] = rule
                        with self.assertRaises(SystemExit):
                            verify(new, [old])
                        rules[path] = team


if __name__ == "__main__":
    unittest.main()
