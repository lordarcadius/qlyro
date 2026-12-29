#!/usr/bin/python3
"""Tests the texts that a release takes from the changelog."""
import tempfile
import unittest

from changelog import section
from repository import debian_changelog

TEXT = "# Changelog\n\nAn introduction.\n\n## 0.2.0\n\n- New.\n- Newer.\n\n## 0.1.10\n\n- Old.\n\n## 0.1.1\n\n"


class Changelog(unittest.TestCase):
    def setUp(self):
        self.file = tempfile.NamedTemporaryFile("w", suffix=".md")
        self.addCleanup(self.file.close)
        self.file.write(TEXT)
        self.file.flush()

    def test_a_version_has_only_its_own_news(self):
        self.assertEqual(section(self.file.name, "0.2.0"), "- New.\n- Newer.")
        self.assertEqual(section(self.file.name, "0.1.10"), "- Old.")

    def test_a_version_without_news_stops_the_release(self):
        for version in ("0.3.0", "0.1", "0.1.1"):
            with self.assertRaisesRegex(SystemExit, f'heading "## {version}"'):
                section(self.file.name, version)

    def test_apt_reads_this_version_and_the_older_ones(self):
        text = debian_changelog(self.file.name, "0.1.10-1").decode()
        self.assertTrue(text.startswith("qlyro (0.1.10-1) stable; urgency=medium\n\n  * Old.\n\n -- Qlyro <"))
        self.assertNotIn("0.2.0", text)


if __name__ == "__main__":
    unittest.main()
