#!/usr/bin/env python3
"""Exercise link validation with a temporary site."""

import importlib.util
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "check_docs", Path(__file__).with_name("check-docs.py")
)
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)


class LinksTest(unittest.TestCase):
    def test_valid_pages_and_assets(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "guide").mkdir()
            (root / "guide" / "index.html").write_text(
                '<h1 id="start">Start</h1><a href="../index.html">Home</a>',
                encoding="utf-8",
            )
            (root / "image.svg").write_text("<svg/>", encoding="utf-8")
            (root / "index.html").write_text(
                '<a href="guide/#start">Guide</a><img src="/image.svg">'
                '<a href="https://example.com">External</a>',
                encoding="utf-8",
            )
            self.assertEqual(checker.check(root), (2, []))

    def test_missing_file_anchor_and_escape_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "index.html").write_text(
                '<a href="gone.html">Missing</a><a href="#absent">Anchor</a>'
                '<a href="../outside.html">Outside</a>',
                encoding="utf-8",
            )
            count, errors = checker.check(root)
            self.assertEqual(count, 1)
            self.assertEqual(len(errors), 3)
            for message in ("missing target", "missing anchor", "link escapes site"):
                self.assertTrue(any(message in error for error in errors))

    def test_empty_site_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            count, errors = checker.check(Path(directory))
            self.assertEqual(count, 0)
            self.assertEqual(errors, ["index.html: site entry point is missing"])


if __name__ == "__main__":
    unittest.main()
