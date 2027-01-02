#!/usr/bin/env python3
"""Dependency-free link and asset checker for the KoStacon static website.

Checks, using only the Python standard library and without any network access:
  * every local href/src (links, scripts, stylesheets, images, icons, media,
    object/iframe data) resolves to a file inside this website root, with the
    exact letter case GitHub Pages requires;
  * every local anchor fragment (#id) exists in its target HTML page, and ids
    are unique;
  * anchor tags are structurally balanced and images have alt attributes;
  * no render-blocking resource is loaded from another origin (scripts,
    stylesheets, images, fonts, preconnect/prefetch, CSS url()/@import), so the
    site renders with zero third-party network requests;
  * every external <a> carries rel="noopener noreferrer";
  * no inline event handlers, inline <script>/<style> blocks or style
    attributes (the pages use a strict Content-Security-Policy that blocks
    them), no duplicate ids, and no placeholder href="#";
  * each page has <html lang>, a non-empty <title>, charset, viewport and a
    CSP meta tag;
  * JavaScript assets avoid innerHTML/outerHTML/insertAdjacentHTML,
    document.write, eval() and new Function, matching the textContent-only
    rendering used by this site.

External <a> targets are reported but never fetched. Exit code 0 means no
issues, 1 means issues were found, 2 means the checker could not run.
"""
from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass, field
from html.parser import HTMLParser
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple
from urllib.parse import unquote, urlsplit

VOID_TAGS = {
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link",
    "meta", "param", "source", "track", "wbr",
}
EXTERNAL_SCHEMES = {"http", "https"}
EMBEDDED_MEDIA_TAGS = {"img", "source", "video", "audio"}

CSS_COMMENT = re.compile(r"/\*.*?\*/", re.S)
CSS_URL = re.compile(r"url\(\s*([\"\']?)(.*?)\1\s*\)", re.S | re.I)
CSS_IMPORT = re.compile(r"@import\s+([\"\'])(.*?)\1", re.S | re.I)
JS_RISK_PATTERNS = [
    (re.compile(r"\b(?:innerHTML|outerHTML|insertAdjacentHTML)\b"), "innerHTML/outerHTML/insertAdjacentHTML"),
    (re.compile(r"\bdocument\.write(?:ln)?\s*\("), "document.write"),
    (re.compile(r"(?<![\w.])eval\s*\("), "eval()"),
    (re.compile(r"\bnew\s+Function\b"), "new Function"),
]


@dataclass
class Ref:
    kind: str  # "anchor" or "resource"
    tag: str
    attr: str
    value: str
    line: int
    rel: str = ""


@dataclass
class Page:
    path: Path
    refs: List[Ref] = field(default_factory=list)
    issues: List[Tuple[int, str]] = field(default_factory=list)
    ids: Dict[str, int] = field(default_factory=dict)


class SiteHTMLParser(HTMLParser):
    """Collect references and run structural / safety checks on one HTML page."""

    def __init__(self, path: Path) -> None:
        super().__init__(convert_charrefs=True)
        self.path = path
        self.refs: List[Ref] = []
        self.issues: List[Tuple[int, str]] = []
        self.ids: Dict[str, int] = {}
        self.stack: List[Tuple[str, int]] = []
        self.lang = ""
        self.title_text = ""
        self.has_charset = False
        self.has_viewport = False
        self.csp = ""

    def _issue(self, line: int, message: str) -> None:
        self.issues.append((line, message))

    def _add_ref(self, kind: str, tag: str, attr: str, value: str, line: int, rel: str = "") -> None:
        self.refs.append(Ref(kind, tag, attr, value, line, rel))

    def _add_id(self, value: str, line: int) -> None:
        if not value:
            return
        if value in self.ids:
            self._issue(line, "duplicate id %r (first defined on line %d)" % (value, self.ids[value]))
            return
        self.ids[value] = line

    def _add_srcset(self, tag: str, value: str, line: int) -> None:
        for candidate in value.split(","):
            candidate = candidate.strip()
            if not candidate:
                continue
            pieces = candidate.split()
            if pieces:
                self._add_ref("resource", tag, "srcset", pieces[0], line)

    def _process(self, tag: str, attrs: List[Tuple[str, Optional[str]]], line: int) -> None:
        attr_map: Dict[str, str] = {}
        for name, value in attrs:
            name = name.lower()
            attr_map[name] = "" if value is None else value
            if name.startswith("on"):
                self._issue(line, "inline event handler %s on <%s> (CSP script-src \"self\" blocks it)" % (name, tag))
        if "style" in attr_map:
            self._issue(line, "inline style attribute on <%s> (CSP style-src \"self\" blocks it)" % tag)
        if "id" in attr_map:
            self._add_id(attr_map["id"], line)

        if tag == "html":
            self.lang = attr_map.get("lang", "").strip()
            return
        if tag == "meta":
            if "charset" in attr_map:
                self.has_charset = True
            if attr_map.get("name", "").strip().lower() == "viewport":
                self.has_viewport = True
            if attr_map.get("http-equiv", "").strip().lower() == "content-security-policy":
                self.csp = attr_map.get("content", "")
            return
        if tag == "link":
            rel_tokens = attr_map.get("rel", "").lower().split()
            if "canonical" in rel_tokens:
                return  # metadata only, never fetched to render the page
            href = attr_map.get("href", "").strip()
            if href == "":
                self._issue(line, "<link> is missing a non-empty href")
            else:
                self._add_ref("resource", tag, "href", attr_map["href"], line)
            if attr_map.get("imagesrcset"):
                self._add_srcset(tag, attr_map["imagesrcset"], line)
            return
        if tag == "script":
            src = attr_map.get("src", "").strip()
            if src == "":
                self._issue(line, "inline <script> or <script> without src (CSP script-src \"self\" blocks inline scripts)")
            else:
                self._add_ref("resource", tag, "src", attr_map["src"], line)
            return
        if tag == "style":
            self._issue(line, "inline <style> element (CSP style-src \"self\" blocks it)")
            return
        if tag == "a":
            if "name" in attr_map:
                self._add_id(attr_map["name"], line)
            if "href" not in attr_map:
                return
            href = attr_map["href"].strip()
            if href == "":
                self._issue(line, "<a> has an empty href")
            elif href == "#":
                self._issue(line, "<a href=\"#\"> is a placeholder link")
            else:
                self._add_ref("anchor", tag, "href", attr_map["href"], line, attr_map.get("rel", ""))
            return
        if tag == "img":
            if "alt" not in attr_map:
                self._issue(line, "<img> is missing an alt attribute")
            if attr_map.get("src", "").strip() == "":
                self._issue(line, "<img> is missing a non-empty src attribute")
            else:
                self._add_ref("resource", tag, "src", attr_map["src"], line)
            if attr_map.get("srcset"):
                self._add_srcset(tag, attr_map["srcset"], line)
            return
        if tag in ("source", "video", "audio", "track", "iframe", "embed", "input"):
            if tag == "input" and attr_map.get("type", "").strip().lower() != "image":
                if attr_map.get("srcset"):
                    self._add_srcset(tag, attr_map["srcset"], line)
                return
            wanted = {
                "source": ("src",), "video": ("src", "poster"), "audio": ("src",),
                "track": ("src",), "iframe": ("src",), "embed": ("src",), "input": ("src",),
            }[tag]
            for attr in wanted:
                if attr in attr_map:
                    if attr_map[attr].strip() == "":
                        self._issue(line, "<%s> has an empty %s attribute" % (tag, attr))
                    else:
                        self._add_ref("resource", tag, attr, attr_map[attr], line)
            if attr_map.get("srcset"):
                self._add_srcset(tag, attr_map["srcset"], line)
            return
        if tag == "object":
            data = attr_map.get("data", "").strip()
            if data == "":
                self._issue(line, "<object> is missing a non-empty data attribute")
            else:
                self._add_ref("resource", tag, "data", attr_map["data"], line)
            return

    def handle_starttag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        line = self.getpos()[0]
        self._process(tag, attrs, line)
        if tag not in VOID_TAGS:
            self.stack.append((tag, line))

    def handle_startendtag(self, tag: str, attrs: List[Tuple[str, Optional[str]]]) -> None:
        line = self.getpos()[0]
        self._process(tag, attrs, line)

    def handle_endtag(self, tag: str) -> None:
        line = self.getpos()[0]
        if tag in VOID_TAGS:
            return
        if not self.stack:
            self._issue(line, "unexpected closing tag </%s> with nothing open" % tag)
            return
        if self.stack[-1][0] == tag:
            self.stack.pop()
            return
        match_index = None
        for index in range(len(self.stack) - 1, -1, -1):
            if self.stack[index][0] == tag:
                match_index = index
                break
        if match_index is None:
            self._issue(line, "closing tag </%s> has no matching opening tag" % tag)
            return
        for open_tag, open_line in self.stack[match_index + 1:]:
            self._issue(open_line, "<%s> is not closed before </%s> (line %d)" % (open_tag, tag, line))
        self._issue(line, "</%s> closes an element opened on line %d while other elements are still open" % (tag, self.stack[match_index][1]))
        del self.stack[match_index:]

    def handle_data(self, data: str) -> None:
        if self.stack and self.stack[-1][0] == "title":
            self.title_text += data

    def finish(self) -> Page:
        self.close()
        for tag, line in self.stack:
            self._issue(line, "unclosed <%s> element" % tag)
        if not self.lang:
            self._issue(1, "<html> is missing a non-empty lang attribute")
        if not self.title_text.strip():
            self._issue(1, "<title> is missing or empty")
        if not self.has_charset:
            self._issue(1, "missing <meta charset>")
        if not self.has_viewport:
            self._issue(1, "missing viewport meta tag")
        if not self.csp:
            self._issue(1, "missing Content-Security-Policy meta tag")
        elif "unsafe-inline" in self.csp or "unsafe-eval" in self.csp:
            self._issue(1, "Content-Security-Policy meta tag allows unsafe-inline or unsafe-eval")
        return Page(self.path, self.refs, self.issues, self.ids)


def classify_ref(raw: str) -> str:
    """Return empty, invalid, external, javascript, data, other or local."""
    value = raw.strip()
    if value == "":
        return "empty"
    try:
        parts = urlsplit(value)
    except ValueError:
        return "invalid"
    scheme = parts.scheme.lower()
    if value.startswith("//") or scheme in EXTERNAL_SCHEMES:
        return "external"
    if scheme == "javascript":
        return "javascript"
    if scheme == "data":
        return "data"
    if scheme:
        return "other"
    return "local"


def display_rel(path: Path, root: Path) -> str:
    try:
        return path.relative_to(root).as_posix()
    except ValueError:
        return str(path)


def resolve_local_target(raw_path: str, current_file: Path, root: Path) -> Tuple[Path, str]:
    """Resolve a root-relative or file-relative path to a file under root."""
    if raw_path == "":
        candidate = current_file
    elif raw_path.startswith("/"):
        candidate = root / raw_path.lstrip("/")
    else:
        candidate = current_file.parent / raw_path
    normalized = Path(os.path.normpath(str(candidate)))
    try:
        normalized.relative_to(root)
    except ValueError:
        return normalized, "outside"
    if normalized == root or (normalized.exists() and normalized.is_dir()):
        normalized = normalized / "index.html"
    return normalized, "inside"


def path_status(path: Path, root: Path) -> str:
    """Return ok, case, missing or outside, checking exact letter case on any OS."""
    try:
        relative = path.relative_to(root)
    except ValueError:
        return "outside"
    current = root
    for part in relative.parts:
        try:
            entries = os.listdir(current)
        except OSError:
            return "missing"
        if part not in entries:
            lowered = part.lower()
            for entry in entries:
                if entry.lower() == lowered:
                    return "case"
            return "missing"
        current = current / part
    return "ok" if current.is_file() else "missing"


def check_local_ref(
    page: Page,
    ref: Ref,
    root: Path,
    ids_by_path: Dict[Path, Dict[str, int]],
    issues: List[Tuple[Path, int, str]],
    counters: Dict[str, int],
    source_file: Optional[Path] = None,
) -> None:
    source = page.path if source_file is None else source_file
    try:
        parts = urlsplit(ref.value.strip())
    except ValueError:
        issues.append((page.path, ref.line, "malformed URL %r" % ref.value))
        return
    raw_path = unquote(parts.path)
    fragment = unquote(parts.fragment) if ref.kind == "anchor" else ""
    target, region = resolve_local_target(raw_path, source, root)
    if region == "outside":
        issues.append((page.path, ref.line, "reference %r points outside the website root" % ref.value.strip()))
        return
    status = path_status(target, root)
    if status == "missing":
        issues.append((page.path, ref.line, "missing local target %r (from %r)" % (display_rel(target, root), ref.value.strip())))
        return
    if status == "case":
        issues.append((page.path, ref.line, "target %r differs in letter case from the file on disk; GitHub Pages is case-sensitive" % display_rel(target, root)))
        return
    if ref.kind == "anchor" and fragment:
        target_ids = ids_by_path.get(target)
        if target_ids is not None:
            counters["fragments_checked"] += 1
            if fragment not in target_ids:
                issues.append((page.path, ref.line, "anchor #%s was not found in %s" % (fragment, display_rel(target, root))))


def check_site(root: Path) -> dict:
    issues: List[Tuple[Path, int, str]] = []
    counters: Dict[str, int] = {
        "local_anchors": 0, "local_resources": 0, "fragments_checked": 0,
        "external_links": 0, "other_links": 0, "external_resources": 0,
        "data_resources": 0, "css_files": 0, "css_refs": 0, "js_files": 0,
    }
    external_links: Set[str] = set()

    html_files = sorted(p for p in root.rglob("*.html") if p.is_file())
    pages: List[Page] = []
    for path in html_files:
        parser = SiteHTMLParser(path)
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            issues.append((path, 0, "could not read file: %s" % error))
            continue
        try:
            parser.feed(text)
            page = parser.finish()
        except Exception as error:  # HTMLParser is lenient; treat a crash as a finding
            issues.append((path, 0, "HTML parser failed: %s" % error))
            continue
        pages.append(page)
        for line, message in page.issues:
            issues.append((path, line, message))

    ids_by_path = {page.path: page.ids for page in pages}

    for page in pages:
        for ref in page.refs:
            classification = classify_ref(ref.value)
            display = ref.value.strip()
            if ref.kind == "anchor":
                if classification == "external":
                    counters["external_links"] += 1
                    external_links.add(display)
                    tokens = set(ref.rel.lower().split())
                    if "noopener" not in tokens or "noreferrer" not in tokens:
                        issues.append((page.path, ref.line, "external link %r is missing rel=\"noopener noreferrer\"" % display))
                    continue
                if classification == "other":
                    counters["other_links"] += 1
                    continue
                if classification in ("javascript", "data", "invalid", "empty"):
                    if classification in ("javascript", "data", "invalid"):
                        issues.append((page.path, ref.line, "unsupported href (%s): %r" % (classification, display)))
                    continue
                counters["local_anchors"] += 1
                check_local_ref(page, ref, root, ids_by_path, issues, counters)
                continue
            if classification == "external":
                counters["external_resources"] += 1
                issues.append((page.path, ref.line, "external render resource <%s %s=%r>: the site must render without third-party network requests" % (ref.tag, ref.attr, display)))
                continue
            if classification == "data":
                if ref.tag in EMBEDDED_MEDIA_TAGS or ref.attr == "poster":
                    counters["data_resources"] += 1
                else:
                    issues.append((page.path, ref.line, "data: URI used for <%s %s>" % (ref.tag, ref.attr)))
                continue
            if classification == "javascript":
                issues.append((page.path, ref.line, "javascript: URI in <%s %s>" % (ref.tag, ref.attr)))
                continue
            if classification in ("other", "invalid", "empty"):
                if classification != "empty":
                    issues.append((page.path, ref.line, "unsupported resource reference (%s): %r" % (classification, display)))
                continue
            counters["local_resources"] += 1
            check_local_ref(page, ref, root, ids_by_path, issues, counters)

    css_files = sorted(p for p in root.rglob("*.css") if p.is_file())
    counters["css_files"] = len(css_files)
    for css_path in css_files:
        try:
            css_text = css_path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            issues.append((css_path, 0, "could not read stylesheet: %s" % error))
            continue
        masked = CSS_COMMENT.sub(lambda match: re.sub(r"[^\n]", " ", match.group(0)), css_text)
        candidates: List[Tuple[int, str]] = []
        for match in CSS_URL.finditer(masked):
            candidates.append((match.start(), match.group(2)))
        for match in CSS_IMPORT.finditer(masked):
            candidates.append((match.start(), match.group(2)))
        seen: Set[Tuple[int, str]] = set()
        for position, raw_value in sorted(candidates):
            value = raw_value.strip().strip("\"'")
            if not value or value.startswith("#") or value.startswith("data:"):
                continue
            line = masked.count("\n", 0, position) + 1
            if (line, value) in seen:
                continue
            seen.add((line, value))
            counters["css_refs"] += 1
            classification = classify_ref(value)
            if classification == "external":
                issues.append((css_path, line, "external CSS resource %r: the site must render without third-party network requests" % value))
                continue
            if classification != "local":
                issues.append((css_path, line, "unsupported CSS url()/@import reference %r" % value))
                continue
            try:
                parts = urlsplit(value)
            except ValueError:
                issues.append((css_path, line, "malformed CSS reference %r" % value))
                continue
            raw_path = unquote(parts.path)
            if raw_path == "" and parts.fragment:
                continue  # same-document SVG reference such as url(#clip)
            target, region = resolve_local_target(raw_path, css_path, root)
            if region == "outside":
                issues.append((css_path, line, "CSS reference %r points outside the website root" % value))
                continue
            status = path_status(target, root)
            if status == "missing":
                issues.append((css_path, line, "missing local CSS asset %r (from %r)" % (display_rel(target, root), value)))
            elif status == "case":
                issues.append((css_path, line, "CSS asset %r differs in letter case from the file on disk; GitHub Pages is case-sensitive" % display_rel(target, root)))

    js_files = sorted(p for p in root.rglob("*.js") if p.is_file())
    counters["js_files"] = len(js_files)
    for js_path in js_files:
        try:
            js_text = js_path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as error:
            issues.append((js_path, 0, "could not read script: %s" % error))
            continue
        for number, line_text in enumerate(js_text.splitlines(), start=1):
            for pattern, label in JS_RISK_PATTERNS:
                if pattern.search(line_text):
                    issues.append((js_path, number, "unsafe DOM/script sink %s; render with textContent/createElement instead" % label))

    return {
        "pages": pages,
        "issues": issues,
        "counters": counters,
        "external_links": sorted(external_links),
    }


def main(argv: Optional[List[str]] = None) -> int:
    argument_parser = argparse.ArgumentParser(
        description="Check the KoStacon static website for broken local links, missing anchors, external render dependencies and unsafe inline/DOM patterns. Never accesses the network.",
    )
    argument_parser.add_argument("--root", metavar="DIR", help="website root (default: the directory containing this script)")
    argument_parser.add_argument("--list-external", action="store_true", help="print external link targets after the summary (never fetched)")
    args = argument_parser.parse_args(argv)

    root = Path(args.root).resolve() if args.root else Path(__file__).resolve().parent
    if not root.is_dir():
        print("error: website root does not exist: %s" % root, file=sys.stderr)
        return 2

    report = check_site(root)
    issues = report["issues"]
    counters = report["counters"]
    pages = report["pages"]

    print("KoStacon website check")
    print("  root: %s" % root)
    print("  HTML pages parsed: %d (%s)" % (len(pages), ", ".join(display_rel(page.path, root) for page in pages) or "none"))
    print("  local anchors checked: %d" % counters["local_anchors"])
    print("  anchor fragments verified: %d" % counters["fragments_checked"])
    print("  local render resources checked: %d" % counters["local_resources"])
    print("  data: render resources: %d" % counters["data_resources"])
    print("  CSS files / url() and @import references: %d / %d" % (counters["css_files"], counters["css_refs"]))
    print("  JavaScript files scanned: %d" % counters["js_files"])
    print("  external <a> links (not fetched, rel checked): %d" % counters["external_links"])
    print("  non-network links skipped (mailto/tel): %d" % counters["other_links"])
    print("  external render resources (must be 0): %d" % counters["external_resources"])
    print("")

    if issues:
        for path, line, message in sorted(issues, key=lambda item: (str(item[0]), item[1], item[2])):
            location = "%s:%d" % (display_rel(path, root), line) if line else display_rel(path, root)
            print("ISSUE %s: %s" % (location, message))
        print("")
        print("RESULT: FAIL - %d issue(s) found." % len(issues))
        return 1

    if not pages:
        print("RESULT: FAIL - no HTML pages were found under %s." % root)
        return 1

    print("RESULT: PASS - %d issue(s) found." % len(issues))
    if args.list_external:
        print("")
        print("External link targets (reported only; this checker never opens them):")
        for url in report["external_links"]:
            print("  %s" % url)
    return 0


if __name__ == "__main__":
    sys.exit(main())
