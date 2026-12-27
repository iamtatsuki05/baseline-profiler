#!/usr/bin/env python3
"""Check documentation structure, links and deployed paths."""

import argparse
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit


class Page(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.ids = set()
        self.links = []
        self.headings = []
        self.feed(text)

    def handle_starttag(self, tag, attributes):
        attrs = dict(attributes)
        if tag in ("h1", "h2", "h3", "h4", "h5", "h6"):
            self.headings.append(int(tag[1]))
        if attrs.get("id"):
            self.ids.add(attrs["id"])
        if tag == "a" and attrs.get("name"):
            self.ids.add(attrs["name"])
        for attribute in ("href", "src"):
            if attrs.get(attribute):
                self.links.append(attrs[attribute])


def check_links(root, pages, base_path="/"):
    errors = []
    mount = base_path.rstrip("/")
    for path, page in sorted(pages.items()):
        for link in page.links:
            url = urlsplit(link)
            if url.scheme or url.netloc:
                continue
            target_path = unquote(url.path)
            if target_path.startswith("/"):
                if target_path != mount and not target_path.startswith(mount + "/"):
                    errors.append(f"{path.relative_to(root)}: outside {base_path}: {link}")
                    continue
                target = root / target_path[len(mount) :].lstrip("/")
            elif target_path:
                target = path.parent / target_path
            else:
                target = path
            target = target.resolve()
            if not target.is_relative_to(root):
                errors.append(f"{path.relative_to(root)}: link escapes site: {link}")
                continue
            if target.is_dir():
                if path.suffix == ".md":
                    continue
                target = target / "index.html"
            if not target.is_file():
                errors.append(f"{path.relative_to(root)}: missing target: {link}")
            elif (
                url.fragment and target in pages and unquote(url.fragment) not in pages[target].ids
            ):
                errors.append(f"{path.relative_to(root)}: missing anchor: {link}")
    return errors


def check(root, base_path="/"):
    root = root.resolve()
    pages = {path: Page(path.read_text(encoding="utf-8")) for path in root.rglob("*.html")}
    errors = check_links(root, pages, base_path)
    if not (root / "index.html").is_file():
        errors.append("index.html: site entry point is missing")
    return len(pages), errors


def check_sources(root):
    from markdown import Markdown
    from markdown.extensions.toc import slugify_unicode

    root = root.resolve()
    renderer = Markdown(
        extensions=["toc", "fenced_code", "tables"],
        extension_configs={"toc": {"slugify": slugify_unicode}},
    )
    patterns = (
        "*.md",
        "docs/**/*.md",
        "crates/*/README.md",
        "packaging/README.md",
        "web/project/README.md",
        "demo/*.md",
        "research/**/*.md",
        ".github/*.md",
    )
    fragments = {root / ".github/pull_request_template.md", root / "research/qa/table.md"}
    errors = []
    pages = {}
    for pattern in patterns:
        for path in sorted(root.glob(pattern)):
            source = path.read_text(encoding="utf-8")
            html = renderer.reset().convert(source)
            page = pages[path] = Page(html)
            name = path.relative_to(root)
            levels = page.headings
            if path not in fragments and (not levels or levels[0] != 1 or levels.count(1) != 1):
                errors.append(f"{name}: expected one top-level title")
            if any(level > prev + 1 for prev, level in zip(levels, levels[1:])):
                errors.append(f"{name}: skipped heading level")
            if name.parts[0] == "docs":
                fences = sum(
                    line.lstrip().startswith(("```", "~~~")) for line in source.splitlines()
                )
                if fences != 2 * html.count('<pre><code class="language-'):
                    errors.append(f"{name}: check code block indentation and language labels")
    errors.extend(check_links(root, pages))
    return len(pages), errors


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("site", type=Path)
    parser.add_argument("--base-path", default="/", help="Deployment path on the hosting domain")
    parser.add_argument("--source-root", type=Path, help="Also check repository Markdown")
    args = parser.parse_args()
    count, errors = check(args.site, args.base_path)
    if args.source_root:
        sources, issues = check_sources(args.source_root)
        errors.extend(issues)
        print(f"Checked {sources} Markdown files.")
    for error in errors:
        print(error)
    if errors:
        raise SystemExit(1)
    print(f"Documentation links passed ({count} HTML pages).")


if __name__ == "__main__":
    main()
