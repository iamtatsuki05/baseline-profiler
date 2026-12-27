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

    def test_project_pages_reject_paths_outside_the_mount(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "image.svg").write_text("<svg/>", encoding="utf-8")
            (root / "index.html").write_text(
                '<img src="/image.svg"><a href="/">Wrong home</a>'
                '<a href="/profiler/">Different project</a>'
                '<img src="/prof/image.svg"><a href="/prof/">Home</a>'
                '<img src="image.svg">',
                encoding="utf-8",
            )
            _, errors = checker.check(root, "/prof/")
            self.assertEqual(len(errors), 3)
            self.assertTrue(all("outside /prof/" in error for error in errors))

    def test_markdown_links_headings_and_rendered_commands(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "docs").mkdir()
            (root / "README.md").write_text(
                "<h1>Viewer</h1>\n\n[Build](docs/setup.md#build)\n", encoding="utf-8"
            )
            guide = root / "docs" / "setup.md"
            valid = "# Setup\n\n## Build\n\n```sh\n# Comment\nmake build\n```\n"
            guide.write_text(valid, encoding="utf-8")
            self.assertEqual(checker.check_sources(root), (2, []))
            for invalid, reason in (
                (valid.replace("## Build", "## Other"), "missing anchor"),
                (valid.replace("## Build", "### Build"), "heading"),
                (valid.replace("## Build", "# Build"), "title"),
                (valid.replace("```sh", "```"), "code block"),
                (valid.replace("```sh", "    ```sh"), "code block"),
                (valid + "\n![Preview](missing.png)\n", "missing target"),
            ):
                with self.subTest(reason=reason):
                    guide.write_text(invalid, encoding="utf-8")
                    _, errors = checker.check_sources(root)
                    self.assertTrue(any(reason in error for error in errors), errors)

    def test_repository_directories_and_markdown_fragments(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            research = root / "research"
            (research / "lab").mkdir(parents=True)
            (research / "qa").mkdir()
            (research / "methods.md").write_text("# Methods\n\n[Sources](lab)\n", encoding="utf-8")
            table = research / "qa" / "table.md"
            table.write_text("|Mode|Count|\n|---|---|\n|A|2|\n", encoding="utf-8")
            self.assertEqual(checker.check_sources(root), (2, []))
            table.write_text("[broken](missing)", encoding="utf-8")
            _, errors = checker.check_sources(root)
            self.assertTrue(any("missing target" in error for error in errors))
            (root / "index.html").write_text('<a href="research/lab/">Lab</a>', encoding="utf-8")
            _, errors = checker.check(root)
            self.assertTrue(any("missing target" in error for error in errors))

    def test_empty_site_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            count, errors = checker.check(Path(directory))
            self.assertEqual(count, 0)
            self.assertEqual(errors, ["index.html: site entry point is missing"])


if __name__ == "__main__":
    unittest.main()
