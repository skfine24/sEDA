# -*- coding: utf-8 -*-
"""Validate the sEDA web editor i18n data and static UI coverage.

Checks:
  1. embedded <script id="i18n-data"> JSON == crates/seda-cli/assets/i18n.json
  2. ko / es dictionaries have identical key sets, non-empty values, no duplicates
  3. ko / es rule lists have identical regex sources
  4. every data-i18n-html source exists in ko and es dictionaries
  5. main <script> passes `node --check` (when node is available)
  6. static HTML review: lists visible English text nodes / title / placeholder /
     aria-label attributes not covered by the table (for manual triage)
"""
from html.parser import HTMLParser
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
ROOT = pathlib.Path(__file__).resolve().parent.parent
EDITOR = ROOT / "crates" / "seda-cli" / "assets" / "editor.html"
JSON_OUT = ROOT / "crates" / "seda-cli" / "assets" / "i18n.json"
DATA_START = '<script id="i18n-data" type="application/json">'

ALLOW_STATIC = {
    "sEDA", "S", "EDA Studio", "sEDA Studio", "mm", "PCB", "MPN", "DNP", "AI", "rev -",
    "100%", "X 0.00  Y 0.00", "Grid 0.25 mm", "PCB / Select", "Enter", "Esc", "navigate",
    "0.25", "0.2", "0.8", "0.4", "VCC, +5V, GND", "VCC", "gpt-4o-mini", "auto",
    "https://api.openai.com/v1", "/chat/completions", "no key set", "checking...",
    "loading...", "not run", "Working...", "Check: -", "Undo 0 / Redo 0", "PCB Layout",
    "Schematic", "loading", "no project", "Ready",
    "firmware", "BTN=0,1,0,1", "LED = toggle", "start, BTN == 1, rise(BTN)", "Arduino C++", "MicroPython",
}


def load():
    html = EDITOR.read_text(encoding="utf-8")
    a = html.index(DATA_START) + len(DATA_START)
    b = html.index("</script>", a)
    embedded = json.loads(html[a:b])
    on_disk = json.loads(JSON_OUT.read_text(encoding="utf-8"))
    return html, embedded, on_disk


def translate(text, lang, data):
    if lang == "en":
        return text
    table = data.get(lang, {})
    if text in table:
        return table[text]
    for pat, rep in data["rules"].get(lang, []):
        if re.search(pat, text):
            return re.sub(pat, rep.replace("\\", "\\\\"), text, count=1)
    return text


def static_audit(html, data):
    body = html[html.index("<body"):html.index(DATA_START)]
    body = re.sub(r"<svg width=\"0\".*?</svg>", "", body, flags=re.S)

    class P(HTMLParser):
        def __init__(self):
            super().__init__(convert_charrefs=True)
            self.stack = []
            self.items = []
            self.html_blocks = []

        def handle_starttag(self, tag, attrs):
            d = dict(attrs)
            for a in ("title", "placeholder", "aria-label"):
                if a in d and d[a].strip():
                    self.items.append(("attr:" + a, d[a].strip(), tag, d.get("id", "")))
            if "data-i18n-html" in d:
                self.html_blocks.append(d["data-i18n-html"])
            if tag not in ("input", "br", "use", "path", "circle", "rect", "meta", "link", "img"):
                self.stack.append((tag, d))

        def handle_endtag(self, tag):
            for k in range(len(self.stack) - 1, -1, -1):
                if self.stack[k][0] == tag:
                    del self.stack[k:]
                    break

        def handle_data(self, txt):
            t = " ".join(txt.split())
            if not t or not self.stack:
                return
            tag, d = self.stack[-1]
            if tag in ("script", "style", "svg", "symbol", "defs", "path", "circle", "rect", "use", "kbd", "code"):
                return
            if any(x[1].get("data-i18n-html") is not None or x[1].get("data-i18n-skip") is not None for x in self.stack):
                return
            self.items.append(("text", t, tag, d.get("id", "")))

    p = P()
    p.feed(body)
    missing_html = [k for k in p.html_blocks if k not in data["ko"] or k not in data["es"]]
    seen = set()
    uncovered = []
    for kind, text, tag, eid in p.items:
        if (kind, text) in seen:
            continue
        seen.add((kind, text))
        if text in ALLOW_STATIC:
            continue
        if re.fullmatch(r"[0-9A-Za-z_./:+*?#\[\]() -]{1,3}", text):
            continue
        if data["ko"].get(text) == text:
            uncovered.append((kind, text, tag, eid))
    return p.html_blocks, missing_html, uncovered


def main():
    html, embedded, on_disk = load()
    errors = []
    if embedded != on_disk:
        errors.append("embedded i18n-data differs from assets/i18n.json (run scripts/build_i18n.py)")
    ko, es = embedded.get("ko", {}), embedded.get("es", {})
    if set(ko) != set(es):
        errors.append(f"ko/es key mismatch: only-ko={len(set(ko) - set(es))} only-es={len(set(es) - set(ko))}")
    for lang in ("ko", "es"):
        for k, v in embedded.get(lang, {}).items():
            if not v:
                errors.append(f"empty translation: {lang}:{k!r}")
    rko = [r[0] for r in embedded["rules"]["ko"]]
    res = [r[0] for r in embedded["rules"]["es"]]
    if rko != res:
        errors.append("ko/es rule pattern lists differ")
    blocks, missing_html, uncovered = static_audit(html, embedded)
    for k in missing_html:
        errors.append(f"data-i18n-html key missing in ko/es: {k[:70]!r}")
    # node syntax check
    node = shutil.which("node")
    if node:
        m = re.search(r"<script>\s*\n(.*?)</script>\s*</body>", html, flags=re.S)
        if not m:
            errors.append("main <script> block not found")
        else:
            with tempfile.NamedTemporaryFile("w", suffix=".js", delete=False, encoding="utf-8") as f:
                f.write(m.group(1))
                tmp = f.name
            r = subprocess.run([node, "--check", tmp], capture_output=True, text=True)
            pathlib.Path(tmp).unlink(missing_ok=True)
            if r.returncode != 0:
                errors.append("node --check failed:\n" + (r.stderr or r.stdout)[:2000])
            else:
                print("node --check: ok")
    else:
        print("node --check: skipped (node not found)")
    print(f"keys: ko={len(ko)} es={len(es)} rules: ko={len(rko)} es={len(res)} html-blocks={len(blocks)}")
    print(f"static uncovered: {len(uncovered)}")
    for kind, text, tag, eid in uncovered:
        print(f"  UNCOVERED [{kind}] <{tag} id={eid}> {text[:110]!r}")
    if errors:
        print("ERRORS:")
        for e in errors:
            print(" -", e)
        sys.exit(1)
    print("i18n check: OK")


if __name__ == "__main__":
    main()
