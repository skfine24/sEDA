"""Import all BOM components of a KiCad project into an sEDA catalog JSON.

Extracts real symbol definitions from the .kicad_sch lib_symbols and real footprint
pad geometry from the .kicad_pcb, adds procedural 3D body metadata, and writes
{"schema":"seda-part-catalog/1","parts":[...]}.

Usage:
  python import_kicad_project.py --sch X.kicad_sch --pcb X.kicad_pcb --bom bom.csv \
      --out library/builtin/catalog_<name>.json --prefix DFC_
"""
import argparse
import csv
import json
import pathlib
import re
import sys

VERIFY_NOTE = "library seed entry; verify exact MPN, stock and price before ordering"


# ---------------------------------------------------------------------------
# Minimal S-expression parser
# ---------------------------------------------------------------------------
def parse_sexpr(text):
    stack = [[]]
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        if c == "(":
            new = []
            stack[-1].append(new)
            stack.append(new)
            i += 1
        elif c == ")":
            if len(stack) > 1:
                stack.pop()
            i += 1
        elif c == '"':
            i += 1
            buf = []
            while i < n:
                ch = text[i]
                if ch == "\\" and i + 1 < n:
                    nxt = text[i + 1]
                    buf.append({"n": "\n", "t": "\t", "r": "\r"}.get(nxt, nxt))
                    i += 2
                elif ch == '"':
                    i += 1
                    break
                else:
                    buf.append(ch)
                    i += 1
            stack[-1].append("".join(buf))
        elif c.isspace():
            i += 1
        else:
            j = i
            while j < n and not text[j].isspace() and text[j] not in "()":
                j += 1
            stack[-1].append(text[i:j])
            i = j
    return stack[0]


def child(expr, name):
    if not isinstance(expr, list):
        return None
    for x in expr[1:]:
        if isinstance(x, list) and x and x[0] == name:
            return x
    return None


def children(expr, name):
    out = []
    if isinstance(expr, list):
        for x in expr[1:]:
            if isinstance(x, list) and x and x[0] == name:
                out.append(x)
    return out


def descendants(expr, name):
    out = []
    if isinstance(expr, list):
        if expr and expr[0] == name:
            out.append(expr)
        for x in expr[1:]:
            if isinstance(x, list):
                out.extend(descendants(x, name))
    return out


def fnum(expr, name, idx=1, default=0.0):
    c = child(expr, name)
    if not c or len(c) <= idx:
        return default
    try:
        return float(c[idx])
    except (ValueError, TypeError):
        return default


def atom(expr, name, idx=1, default=""):
    c = child(expr, name)
    if not c or len(c) <= idx:
        return default
    return c[idx] if isinstance(c[idx], str) else default


def sanitize(s):
    s = re.sub(r"[^A-Za-z0-9_.-]+", "_", s.strip())
    return s.strip("_") or "PART"


# ---------------------------------------------------------------------------
# KiCad schematic symbol extraction
# ---------------------------------------------------------------------------
def parse_lib_symbols(sch_expr):
    syms = {}
    lib = child(sch_expr, "lib_symbols")
    if not lib:
        return syms
    for sym in children(lib, "symbol"):
        if len(sym) < 2 or not isinstance(sym[1], str):
            continue
        name = sym[1]
        pins = []
        for sub in children(sym, "symbol"):
            for p in children(sub, "pin"):
                if len(p) < 3:
                    continue
                etype = p[1] if isinstance(p[1], str) else "passive"
                at = child(p, "at")
                if not at or len(at) < 3:
                    continue
                x, y = float(at[1]), float(at[2])
                angle = float(at[3]) if len(at) > 3 else 0.0
                length = fnum(p, "length", 1, 2.54)
                nm = atom(p, "name", 1, "~")
                num = atom(p, "number", 1, "")
                pins.append({
                    "number": num, "name": nm,
                    "electrical_type": etype if etype in {
                        "input", "output", "bidirectional", "tri_state", "passive", "free",
                        "unspecified", "power_in", "power_out", "open_collector", "open_emitter",
                        "no_connect"
                    } else "passive",
                    "x": round(x, 4), "y": round(y, 4), "length": round(length, 4),
                    "orientation": angle,
                })
        # Body rectangle: union of rectangles, else polyline points, else pin fallback.
        minx = miny = float("inf")
        maxx = maxy = float("-inf")
        found = False
        for sub in children(sym, "symbol"):
            for rect in children(sub, "rectangle"):
                st, en = child(rect, "start"), child(rect, "end")
                if st and en and len(st) >= 3 and len(en) >= 3:
                    x0, y0, x1, y1 = float(st[1]), float(st[2]), float(en[1]), float(en[2])
                    minx, maxx = min(minx, x0, x1), max(maxx, x0, x1)
                    miny, maxy = min(miny, y0, y1), max(maxy, y0, y1)
                    found = True
            for poly in children(sub, "polyline"):
                pts = child(poly, "pts")
                if pts:
                    for xy in children(pts, "xy"):
                        x, y = float(xy[1]), float(xy[2])
                        minx, maxx = min(minx, x), max(maxx, x)
                        miny, maxy = min(miny, y), max(maxy, y)
                        found = True
        if not found and pins:
            xs = [p["x"] for p in pins]
            ys = [p["y"] for p in pins]
            minx, maxx = min(xs) - 1.0, max(xs) + 1.0
            miny, maxy = min(ys) - 1.0, max(ys) + 1.0
        if not found and not pins:
            minx, miny, maxx, maxy = -2.0, -2.0, 2.0, 2.0
        body_rect = [round(minx, 4), round(miny, 4), round(maxx, 4), round(maxy, 4)]
        syms[name] = {"body_rect": body_rect, "units": 1, "pins": pins}
    return syms


def parse_sch_references(sch_expr):
    """reference -> lib_id for placed schematic symbols."""
    out = {}
    for sym in children(sch_expr, "symbol"):
        lib_id = atom(sym, "lib_id", 1, "")
        for prop in children(sym, "property"):
            if len(prop) >= 3 and prop[1] == "Reference":
                out[prop[2]] = lib_id
    return out


# ---------------------------------------------------------------------------
# KiCad PCB footprint extraction
# ---------------------------------------------------------------------------
def parse_pcb_footprints(pcb_expr):
    fps = {}
    for fp in children(pcb_expr, "footprint"):
        if len(fp) < 2 or not isinstance(fp[1], str):
            continue
        name = fp[1]
        if name in fps:
            continue
        pads = []
        for p in children(fp, "pad"):
            if len(p) < 4:
                continue
            number = p[1] if isinstance(p[1], str) else ""
            ptype = p[2] if isinstance(p[2], str) else "smd"
            shape = p[3] if isinstance(p[3], str) else "rect"
            at = child(p, "at")
            size = child(p, "size")
            if not at or not size or len(at) < 3 or len(size) < 3:
                continue
            x, y = float(at[1]), float(at[2])
            rot = float(at[3]) if len(at) > 3 else 0.0
            w, h = float(size[1]), float(size[2])
            drill = 0.0
            dr = child(p, "drill")
            if dr:
                nums = []
                for tok in dr[1:]:
                    try:
                        nums.append(float(tok))
                    except (ValueError, TypeError):
                        pass
                if nums:
                    drill = max(nums)
            smd = ptype == "smd"
            layers = child(p, "layers")
            layer_atoms = [x for x in layers[1:] if isinstance(x, str)] if layers else []
            bottom = any(l.startswith("B.") or l == "B.Cu" for l in layer_atoms)
            pad_shape = {"roundrect": "round_rect"}.get(shape, shape if shape in ("rect", "circle", "oval") else "rect")
            pads.append({
                "number": number, "name": number, "x": round(x, 4), "y": round(y, 4),
                "width": round(w, 4), "height": round(h, 4), "shape": pad_shape,
                "smd": smd, "drill_mm": round(drill, 4),
                "plated": ptype != "np_thru_hole",
                "layer": "bottom" if (smd and bottom) else "top",
                "rotation": round(rot, 4),
            })
        # Courtyard: bounding box of CrtYd primitives
        cx0 = cy0 = float("inf")
        cx1 = cy1 = float("-inf")
        have_cy = False
        for kind in ("fp_rect", "fp_line", "fp_poly", "fp_circle"):
            for item in children(fp, kind):
                layer = child(item, "layer")
                if not layer or "CrtYd" not in str(layer[1]):
                    continue
                if kind == "fp_rect":
                    st, en = child(item, "start"), child(item, "end")
                    if st and en:
                        xs = [float(st[1]), float(en[1])]
                        ys = [float(st[2]), float(en[2])]
                        cx0, cx1 = min(cx0, *xs), max(cx1, *xs)
                        cy0, cy1 = min(cy0, *ys), max(cy1, *ys)
                        have_cy = True
                elif kind == "fp_line":
                    st, en = child(item, "start"), child(item, "end")
                    if st and en:
                        xs = [float(st[1]), float(en[1])]
                        ys = [float(st[2]), float(en[2])]
                        cx0, cx1 = min(cx0, *xs), max(cx1, *xs)
                        cy0, cy1 = min(cy0, *ys), max(cy1, *ys)
                        have_cy = True
                elif kind == "fp_poly":
                    pts = child(item, "pts")
                    if pts:
                        for xy in children(pts, "xy"):
                            x, y = float(xy[1]), float(xy[2])
                            cx0, cx1 = min(cx0, x), max(cx1, x)
                            cy0, cy1 = min(cy0, y), max(cy1, y)
                            have_cy = True
        if not have_cy and pads:
            xs = [p["x"] - p["width"] / 2 for p in pads] + [p["x"] + p["width"] / 2 for p in pads]
            ys = [p["y"] - p["height"] / 2 for p in pads] + [p["y"] + p["height"] / 2 for p in pads]
            cx0, cx1, cy0, cy1 = min(xs), max(xs), min(ys), max(ys)
        if not have_cy and not pads:
            cx0, cy0, cx1, cy1 = -2.0, -2.0, 2.0, 2.0
        pad_cx = (min((p["x"] for p in pads), default=0.0) + max((p["x"] for p in pads), default=0.0)) / 2
        pad_cy = (min((p["y"] for p in pads), default=0.0) + max((p["y"] for p in pads), default=0.0)) / 2
        fps[name] = {
            "name": name, "pads": pads,
            "courtyard": [round(cx0, 4), round(cy0, 4), round(cx1, 4), round(cy1, 4)],
            "pad_cx": pad_cx, "pad_cy": pad_cy,
        }
    return fps


# ---------------------------------------------------------------------------
# Part classification, package naming, procedural 3D body
# ---------------------------------------------------------------------------
def package_label(fp_name, value):
    n = fp_name.split(":")[-1]
    low = (fp_name + " " + value).lower()
    for size in ("0402", "0603", "0805", "1206", "1210", "5050"):
        if size in low:
            if "c_" + size in low or "r_" + size in low or "l_" + size in low or "led_" + size in low:
                return size
    for key, label in [
        ("lqfp-48", "LQFP-48"), ("qfn-56", "QFN-56"), ("qfn-20", "QFN-20"), ("lga-14", "LGA-14"),
        ("lga-10", "LGA-10"), ("wson-10", "WSON-10"), ("wson-8", "WSON-8"), ("soic-8", "SOIC-8"),
        ("3225", "3225"), ("picoblade_53261-0271", "PicoBlade-2P"),
        ("picoblade_53261-0471", "PicoBlade-4P"), ("bmp581", "LGA-10"), ("sot-23", "SOT-23"),
        ("fuse_2410", "Fuse-2410"),
        ("sw_spdt", "Slide-Switch"), ("debugpads_1x08", "DebugPads-1x08"),
        ("debugpads_1x04", "DebugPads-1x04"), ("thtpad_2.5x2.5", "THTPad-2.5mm"),
        ("thtpad_2.0x2.0", "THTPad-2.0mm"),
    ]:
        if key in n.lower():
            return label
    if "qfn" in n.lower() or "lqfp" in n.lower() or "lga" in n.lower() or "wson" in n.lower():
        return n.split("_")[0]
    return n[:40]


def classify(ref, value, fp_name, desc):
    r = re.sub(r"[^A-Za-z]", "", ref.split(",")[0]).upper()
    if r.startswith("LED"):
        return "LED"
    if r.startswith("R"):
        return "Resistor"
    if r.startswith("C"):
        return "Capacitor"
    if r.startswith("L"):
        return "Inductor"
    if r.startswith("FB"):
        return "Ferrite Bead"
    if r.startswith("D"):
        return "Diode"
    if r.startswith("Q"):
        return "Transistor"
    if r.startswith("Y") or "crystal" in fp_name.lower():
        return "Crystal"
    if r.startswith("SW"):
        return "Switch"
    if r.startswith("F"):
        return "Fuse"
    if r.startswith("U"):
        low = (value + " " + desc).lower()
        if "esp32" in low or "gd32" in low or "stm32" in low:
            return "MCU"
        if "imu" in low or "lsm6" in low or "bmi" in low:
            return "Sensor"
        if "bmp" in low or "barometric" in low or "pressure" in low:
            return "Sensor"
        if "drv88" in low or "h-bridge" in low:
            return "Motor Driver"
        if "tps63" in low or "buck" in low or "boost" in low:
            return "Power"
        if "si24" in low or "nrf24" in low or "transceiver" in low:
            return "RF"
        return "IC"
    if r.startswith("J") or "connector" in fp_name.lower():
        return "Connector"
    return "Component"


def make_body(category, value, fp):
    """Heuristic procedural 3D body from category, value and footprint pad extent."""
    pads = fp["pads"]
    if not pads:
        return None, 0.0
    xs = [p["x"] - p["width"] / 2 for p in pads] + [p["x"] + p["width"] / 2 for p in pads]
    ys = [p["y"] - p["height"] / 2 for p in pads] + [p["y"] + p["height"] / 2 for p in pads]
    span_x = max(xs) - min(xs)
    span_y = max(ys) - min(ys)
    cx = (min(xs) + max(xs)) / 2
    cy = (min(ys) + max(ys)) / 2
    name = fp["name"].lower()
    val = value.lower()

    def b(kind, sx, sy, sz, color=None, offset=None):
        d = {"kind": kind, "size_mm": [round(sx, 3), round(sy, 3), round(sz, 3)],
             "offset_mm": [round(offset[0], 3), round(offset[1], 3)] if offset else [0.0, 0.0]}
        if color:
            d["color"] = color
        return d

    # Chip packages
    for size, dims, h in [
        ("0402", (1.0, 0.5), 0.5), ("0603", (1.6, 0.8), 0.8), ("0805", (2.0, 1.25), 1.0),
        ("1206", (3.2, 1.6), 1.2), ("1210", (3.2, 2.5), 2.5), ("5050", (5.0, 5.0), 1.6),
    ]:
        if size in name:
            if size == "5050" or category == "LED":
                return b("led", dims[0], dims[1], max(h, 0.6), "#e8e8e8"), max(h, 0.6)
            if category in ("Capacitor",) and size in ("1206", "1210"):
                h = max(h, 1.8)
            return b("chip", dims[0], dims[1], h), h
    # Connector / board-only pads
    if "debugpads" in name or "thtpad" in name or category == "Component":
        return None, 0.0
    if "picoblade_53261-0271" in name:
        return b("box", 7.9, 8.5, 5.6, "#e8e4da", (cx, cy)), 5.6
    if "picoblade_53261-0471" in name:
        return b("box", 12.0, 8.5, 5.6, "#e8e4da", (cx, cy)), 5.6
    if "picoblade" in name:
        return b("box", max(4.2, span_x + 1.2), max(3.6, span_y + 1.2), 3.2, "#e8e4da",
                 (cx, cy)), 3.2
    if "sot-23" in name:
        return b("ic", 2.9, 1.3, 1.0, "#23272d", (cx, cy)), 1.0
    if "bmp581" in name or "bmp580" in name:
        return b("ic", 2.0, 2.0, 0.9, "#23272d", (cx, cy)), 0.9
    if "fuse" in name:
        return b("box", 6.1, 2.6, 2.5, "#d9c27a", (0.0, 0.0)), 2.5
    if "sw_spdt" in name or category == "Switch":
        return b("box", 8.7, 4.5, 3.5, "#22252b", (0.0, 0.0)), 3.5
    if "3225" in name or category == "Crystal":
        return b("box", 3.2, 2.5, 0.8, "#c8c8c8", (cx, cy)), 0.8
    if "srn4018" in name:
        return b("chip", 4.0, 4.0, 1.8, "#2b2f36", (cx, cy)), 1.8
    # ICs / sensors / RF / motor drivers: package dimensions from footprint name
    m = re.search(r"(\d+(?:\.\d+)?)x(\d+(?:\.\d+)?)mm", name)
    if m:
        dim_x, dim_y = float(m.group(1)), float(m.group(2))
        # Package names list XxY; longer side usually along footprint X for QFP/QFN,
        # but LGA/SOIC names can use width x length; use pad span orientation hint.
        if span_x >= span_y and dim_x < dim_y:
            dim_x, dim_y = dim_y, dim_x
        elif span_x < span_y and dim_x > dim_y:
            dim_x, dim_y = dim_y, dim_x
        height = 1.0
        if "soic" in name:
            height = 1.75
        elif "wson" in name:
            height = 0.8
        elif "lga" in name:
            height = 0.9 if "lsm6" in val or "bmi" in val or "lga-14" in name else 0.8
        elif "qfn" in name or "lqfp" in name:
            height = 1.0
        return b("ic", dim_x, dim_y, height, "#23272d", (cx, cy)), height
    # Generic fallback based on pad extent
    kind = "box" if category in ("Connector",) else "chip"
    return b(kind, max(1.0, span_x + 0.1), max(0.8, span_y + 0.1), 1.2, None, (cx, cy)), 1.2


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--sch", required=True)
    ap.add_argument("--pcb", required=True)
    ap.add_argument("--bom", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--prefix", default="DFC_")
    args = ap.parse_args()

    sch_text = pathlib.Path(args.sch).read_text(encoding="utf-8", errors="replace")
    pcb_text = pathlib.Path(args.pcb).read_text(encoding="utf-8", errors="replace")
    sch_expr = parse_sexpr(sch_text)[0]
    pcb_expr = parse_sexpr(pcb_text)[0]
    lib_syms = parse_lib_symbols(sch_expr)
    refs = parse_sch_references(sch_expr)
    fps = parse_pcb_footprints(pcb_expr)
    print(f"lib_symbols={len(lib_syms)} placed_symbols={len(refs)} pcb_footprints={len(fps)}")

    rows = []
    with open(args.bom, encoding="utf-8-sig", newline="") as f:
        for row in csv.DictReader(f):
            rows.append(row)
    print("bom rows:", len(rows))

    parts = []
    used_ids = set()
    problems = []
    for idx, row in enumerate(rows, 1):
        refs_list = [r.strip() for r in (row.get("Refs") or "").split(",") if r.strip()]
        ref0 = refs_list[0] if refs_list else f"X{idx}"
        value = (row.get("Value") or "").strip()
        fp_name = (row.get("Footprint") or "").strip()
        mpn = (row.get("MPN") or "").strip()
        lcsc = (row.get("LCSC") or row.get("LCSC Part") or "").strip()
        desc = (row.get("Description") or row.get("Notes") or "").strip()
        row_manu = (row.get("Manufacturer") or "").strip()
        category = classify(ref0, value, fp_name, desc)
        pkg = package_label(fp_name, value)

        # Symbol lookup: reference from BOM -> lib_id -> lib_symbols; fallback by footprint.
        sym_lib_id = refs.get(ref0)
        if not sym_lib_id:
            for r in refs_list:
                if r in refs:
                    sym_lib_id = refs[r]
                    break
        sym_def = lib_syms.get(sym_lib_id) if sym_lib_id else None
        if sym_def is None:
            # try any reference sharing the same footprint (schematic symbol property)
            for r in refs_list:
                cand = refs.get(r)
                if cand and cand in lib_syms:
                    sym_def = lib_syms[cand]
                    break
        fp = fps.get(fp_name)
        if fp is None:
            # try match by footprint name suffix / package label
            short = fp_name.split(":")[-1].lower()
            for k, v in fps.items():
                if k.split(":")[-1].lower() == short:
                    fp = v
                    break
        if fp is None:
            problems.append(f"row {idx} {value}: footprint not found: {fp_name}")
            continue
        if sym_def is None:
            # Synthetic symbol for PCB-only pads: pins from footprint pad numbers.
            pin_nums = [p["number"] for p in fp["pads"] if p["number"]]
            pins = []
            for i, num in enumerate(pin_nums):
                pins.append({"number": num, "name": num, "electrical_type": "passive",
                             "x": -6.35, "y": round((len(pin_nums) - 1) * 1.27 - i * 2.54, 3),
                             "length": 2.54, "orientation": 0.0})
            sym_def = {"body_rect": [-3.81, -max(2.0, len(pin_nums) * 1.27), 3.81, max(2.0, len(pin_nums) * 1.27)],
                       "units": 1, "pins": pins}

        # Check pin/pad coverage; drop symbol pins that the chosen footprint does
        # not have (e.g. 24-pin USB-C symbol paired with a 16-pin receptacle).
        pad_nums = {p["number"] for p in fp["pads"]}
        missing = [p["number"] for p in sym_def["pins"] if p["number"] not in pad_nums]
        if missing:
            print(f"note: row {idx} {value} ({fp_name}): dropped pins without pads: {missing}")
            sym_def = dict(sym_def)
            sym_def["pins"] = [p for p in sym_def["pins"] if p["number"] in pad_nums]
            missing = []

        body, height = make_body(category, value, fp)
        base_id = args.prefix + sanitize(mpn if mpn else value)
        pid = base_id
        n = 2
        while pid in used_ids:
            pid = f"{base_id}_{n}"
            n += 1
        used_ids.add(pid)

        from_refs = "".join(c for c in ref0 if c.isalpha()) or "U"
        fp_id = sanitize(fp_name.split(":")[-1])
        pad_list = []
        for p in fp["pads"]:
            pad_list.append({
                "number": p["number"], "name": p["name"], "x": p["x"], "y": p["y"],
                "width": p["width"], "height": p["height"], "shape": p["shape"],
                "smd": p["smd"], "drill_mm": p["drill_mm"], "plated": p["plated"],
                "layer": p["layer"], "rotation": p["rotation"],
            })
        cy0, cy1 = fp["courtyard"][1], fp["courtyard"][3]
        cx0, cx1 = fp["courtyard"][0], fp["courtyard"][2]
        footprint = {
            "id": fp_id, "package": pkg, "description": fp_name, "default": True,
            "pads": pad_list,
            "courtyard": [{"x": cx0, "y": cy0}, {"x": cx1, "y": cy0}, {"x": cx1, "y": cy1}, {"x": cx0, "y": cy1}],
            "height_mm": height,
        }
        if body:
            footprint["body"] = body

        # Manufacturer from BOM column, description trailing parentheses or known keywords.
        manufacturer = row_manu
        pm = re.search(r"\(([^()]+)\)\s*$", desc)
        if pm and not any(ch.isdigit() for ch in pm.group(1)):
            manufacturer = pm.group(1).strip()
        for brand in ["Samsung Electro-Mechanics", "YAGEO", "Murata", "UNI-ROYAL", "FH", "Texas Instruments",
                      "TI", "Espressif", "Bosch Sensortec", "Bosch", "STMicroelectronics", "ST",
                      "Alpha & Omega Semiconductor", "AOS", "Diodes Incorporated", "Littelfuse",
                      "JST", "Molex", "Hirose", "HRS", "Bourns", "TDK", "XINGLIGHT", "Hubei KENTO",
                      "KENTO", "SHOU HAN", "CJT", "HCI", "YXC Crystal Oscillators", "Nanjing Zhongke Microelectronics"]:
            if not manufacturer and brand.lower() in desc.lower():
                manufacturer = brand
                break
        if not manufacturer:
            manufacturer = ""

        pcb_only = (not lcsc) and ("PCB only" in desc or "no component" in desc.lower() or mpn.startswith("PCB-PAD-"))
        sourcing = [{"distributor": "DigiKey", "sku": "", "url": "", "verified": False, "note": VERIFY_NOTE}]
        if lcsc:
            sourcing.append({"distributor": "LCSC", "sku": lcsc, "url": "", "verified": False,
                             "note": "LCSC part number from project BOM; verify stock/price"})
        part = {
            "schema": "seda-part/1",
            "id": pid,
            "name": f"{value} {pkg}".strip(),
            "category": category,
            "description": desc or f"{value} {pkg}",
            "mpn": mpn,
            "manufacturer": manufacturer,
            "datasheet": "",
            "lifecycle": "active",
            "ref_prefix": from_refs,
            "in_bom": not pcb_only,
            "on_board": True,
            "tags": [category.lower(), pkg.lower(), "drone_toy_fc"] + ([lcsc.lower()] if lcsc else []),
            "symbol": sym_def,
            "footprints": [footprint],
            "default_footprint": fp_id,
            "sourcing": sourcing,
        }
        if pcb_only:
            part["notes"] = ["PCB-only pad/footprint from the source project; no component to purchase."]
        parts.append(part)

    out = {"schema": "seda-part-catalog/1", "source": "drone_toy_fc KiCad project", "parts": parts}
    pathlib.Path(args.out).write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
    print("wrote", args.out, "parts:", len(parts))
    if problems:
        print("PROBLEMS:")
        for p in problems:
            print(" -", p)
    else:
        print("no pin/pad or footprint problems")


if __name__ == "__main__":
    main()
