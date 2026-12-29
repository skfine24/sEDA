# -*- coding: utf-8 -*-
"""Build the embedded i18n dictionary for the sEDA web editor.

Reads `scripts/i18n_table.py` (authoring source), validates the table and writes
`crates/seda-cli/assets/i18n.json` and the `<script id="i18n-data">` JSON block
inside `crates/seda-cli/assets/editor.html`.
"""
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import i18n_table  # noqa: E402

EDITOR = ROOT / "crates" / "seda-cli" / "assets" / "editor.html"
JSON_OUT = ROOT / "crates" / "seda-cli" / "assets" / "i18n.json"
START = '<script id="i18n-data" type="application/json">'
END = "</script>"


def build():
    seen = {}
    ko = {}
    es = {}
    for row in i18n_table.ROWS:
        if len(row) != 3:
            raise SystemExit(f"bad row: {row!r}")
        en, k, s = row
        if en in seen:
            raise SystemExit(f"duplicate key: {en!r}")
        seen[en] = True
        if not en or not k or not s:
            raise SystemExit(f"empty translation for: {en!r}")
        for v in (en, k, s):
            if "</script" in v.lower():
                raise SystemExit(f"unsafe </script in: {en!r}")
        ko[en] = k
        es[en] = s
    rko, res = [], []
    rseen = set()
    for pat, k, s in i18n_table.RULES:
        if pat in rseen:
            raise SystemExit(f"duplicate rule: {pat!r}")
        rseen.add(pat)
        try:
            re.compile(pat)
        except re.error as e:
            raise SystemExit(f"bad regex {pat!r}: {e}")
        if not k or not s:
            raise SystemExit(f"empty rule translation: {pat!r}")
        rko.append([pat, k])
        res.append([pat, s])
    data = {
        "language": "en",
        "languages": ["ko", "es", "en"],
        "labels": {"ko": "한국어", "es": "Español", "en": "English"},
        "ko": ko,
        "es": es,
        "rules": {"ko": rko, "es": res},
    }
    return data


def main():
    data = build()
    html = EDITOR.read_text(encoding="utf-8")
    compact = json.dumps(data, ensure_ascii=False, separators=(",", ":")).replace("</", "<\\/")
    pretty = json.dumps(data, ensure_ascii=False, indent=2)
    JSON_OUT.write_text(pretty + "\n", encoding="utf-8")
    start = html.find(START)
    if start < 0:
        raise SystemExit("i18n-data script placeholder not found in editor.html")
    body_start = start + len(START)
    end = html.find("</script>", body_start)
    if end < 0:
        raise SystemExit("i18n-data closing tag not found")
    html = html[:body_start] + "\n" + compact + "\n" + html[end:]
    EDITOR.write_text(html, encoding="utf-8")
    print(f"i18n: {len(data['ko'])} keys, ko={len(data['rules']['ko'])} rules, es={len(data['rules']['es'])} rules, "
          f"embedded {len(compact)} bytes")


if __name__ == "__main__":
    main()
