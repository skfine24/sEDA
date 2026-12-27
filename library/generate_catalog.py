"""Generate the sEDA built-in component catalog (basic parts database) + 3D body metadata.

Writes JSON catalog files under library/builtin/ and updates the 3D `body` blocks of
the original hand-authored part files. Part sourcing entries are intentionally marked
unverified; validate exact MPN, stock and price with DigiKey before ordering.
"""
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent / "builtin"
VERIFY_NOTE = "library seed entry; verify exact MPN, stock and price before ordering"


def body(kind, size, offset=(0.0, 0.0), color=None, pins=None):
    b = {"kind": kind, "size_mm": [float(size[0]), float(size[1]), float(size[2])],
         "offset_mm": [float(offset[0]), float(offset[1])]}
    if color:
        b["color"] = color
    if pins is not None:
        b["pins"] = pins
    return b


def sourcing():
    return [{"distributor": "DigiKey", "sku": "", "url": "", "verified": False, "note": VERIFY_NOTE}]


def part(pid, name, category, description, mpn, manufacturer, ref_prefix, symbol, footprint, tags, in_bom=True, on_board=True, lifecycle="active", notes=None):
    p = {
        "schema": "seda-part/1", "id": pid, "name": name, "category": category,
        "description": description, "mpn": mpn, "manufacturer": manufacturer,
        "datasheet": "", "lifecycle": lifecycle, "ref_prefix": ref_prefix,
        "in_bom": in_bom, "on_board": on_board, "tags": tags,
        "symbol": symbol, "footprints": [footprint],
        "default_footprint": footprint["id"], "sourcing": sourcing(),
    }
    if notes:
        p["notes"] = notes
    return p


def pin2_symbol(name1="1", name2="2", etype1="passive", etype2="passive", half_w=3.81, half_h=1.27, names=None):
    n1 = names[0] if names else name1
    n2 = names[1] if names else name2
    return {
        "body_rect": [-half_w, -half_h, half_w, half_h], "units": 1,
        "pins": [
            {"number": "1", "name": n1, "electrical_type": etype1, "x": -(half_w + 2.54), "y": 0.0, "length": 2.54, "orientation": 0.0},
            {"number": "2", "name": n2, "electrical_type": etype2, "x": half_w + 2.54, "y": 0.0, "length": 2.54, "orientation": 180.0},
        ],
    }


def chip_footprint(fp_id, package, pad_x, pad_w, pad_h, court_x, court_y, body_def, height):
    return {
        "id": fp_id, "package": package, "description": f"{package} SMD chip", "default": True,
        "pads": [
            {"number": "1", "name": "1", "x": -pad_x, "y": 0.0, "width": pad_w, "height": pad_h, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
            {"number": "2", "name": "2", "x": pad_x, "y": 0.0, "width": pad_w, "height": pad_h, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        ],
        "courtyard": [{"x": -court_x, "y": -court_y}, {"x": court_x, "y": -court_y}, {"x": court_x, "y": court_y}, {"x": -court_x, "y": court_y}],
        "height_mm": height, "body": body_def,
    }


CHIP_GEOM = {
    "0402": {"pad_x": 0.5, "pad_w": 0.6, "pad_h": 0.62, "court_x": 1.25, "court_y": 0.75},
    "0603": {"pad_x": 0.8, "pad_w": 0.9, "pad_h": 0.95, "court_x": 2.05, "court_y": 1.1},
    "0805": {"pad_x": 1.0, "pad_w": 1.0, "pad_h": 1.3, "court_x": 2.4, "court_y": 1.45},
    "1206": {"pad_x": 1.5, "pad_w": 1.2, "pad_h": 1.6, "court_x": 3.1, "court_y": 1.8},
}

# ---------------------------------------------------------------------------
# Existing hand-authored files: add 3D body metadata
# ---------------------------------------------------------------------------
EXISTING_BODIES = {
    "r_0603.json": body("chip", [1.6, 0.8, 0.45]),
    "c_0603.json": body("chip", [1.6, 0.8, 0.8]),
    "led_0603.json": body("led", [1.6, 0.8, 0.6], color="#f2e7a8"),
    "conn_01x02.json": body("header", [2.5, 5.04, 2.5], offset=(0.0, -1.27), pins=2),
    "conn_01x04.json": body("header", [2.5, 10.12, 2.5], pins=4),
    "ams1117_33.json": body("ic", [6.5, 3.5, 1.7], offset=(0.1, 0.0), color="#23272d"),
    "attiny85.json": body("ic", [4.9, 3.9, 1.75]),
    "stm32f103c8t6.json": body("ic", [7.0, 7.0, 1.6]),
    "usb_c_16p.json": body("usbc", [8.9, 6.4, 3.2], color="#b8bcc4"),
}
for fname, bdef in EXISTING_BODIES.items():
    p = ROOT / fname
    data = json.loads(p.read_text(encoding="utf-8"))
    data["footprints"][0]["body"] = bdef
    p.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")

# ---------------------------------------------------------------------------
# Resistors: 4 packages x 22 values (E24-like set)
# ---------------------------------------------------------------------------
RES_VALUES = [
    ("0R", "0R", "0R"), ("10R", "10R", "10R"), ("22R", "22R", "22R"),
    ("47R", "47R", "47R"), ("100R", "100R", "100R"), ("220R", "220R", "220R"),
    ("330R", "330R", "330R"), ("470R", "470R", "470R"), ("1K", "1k", "1K"),
    ("1K5", "1.5k", "1K5"), ("2K2", "2.2k", "2K2"), ("3K3", "3.3k", "3K3"),
    ("4K7", "4.7k", "4K7"), ("5K1", "5.1k", "5K1"), ("10K", "10k", "10K"),
    ("22K", "22k", "22K"), ("33K", "33k", "33K"), ("47K", "47k", "47K"),
    ("68K", "68k", "68K"), ("100K", "100k", "100K"), ("470K", "470k", "470K"),
    ("1M", "1M", "1M"),
]
res_parts = []
for size, g in CHIP_GEOM.items():
    height = {"0402": 0.35, "0603": 0.45, "0805": 0.5, "1206": 0.55}[size]
    bw = {"0402": 1.0, "0603": 1.6, "0805": 2.0, "1206": 3.2}[size]
    bl = {"0402": 0.5, "0603": 0.8, "0805": 1.25, "1206": 1.6}[size]
    for code, val, mpn_code in RES_VALUES:
        mpn = f"RC{size}FR-07{mpn_code}L"
        pid = f"R_{size}_{code}"
        fp = chip_footprint(f"R{size}", size, g["pad_x"], g["pad_w"], g["pad_h"], g["court_x"], g["court_y"],
                            body("chip", [bw, bl, height]), height)
        res_parts.append(part(pid, f"Resistor {size} {val}", "Resistor",
                              f"{val} 1% 0.1W {size} thick film resistor", mpn, "YAGEO", "R",
                              pin2_symbol(), fp, ["resistor", size, "smd", "passive"]))

# ---------------------------------------------------------------------------
# Capacitors (MLCC)
# ---------------------------------------------------------------------------
CAP_SPECS = [
    ("0402", "100nF", "100n", "50V", "CL05B104KB5NNNC", 0.5, [1.0, 0.5, 0.5]),
    ("0402", "10nF", "10n", "50V", "CL05B103KB5NNNC", 0.5, [1.0, 0.5, 0.5]),
    ("0603", "1uF", "1u", "50V", "CL10A105KB8NNNC", 0.8, [1.6, 0.8, 0.8]),
    ("0603", "10uF", "10u", "6.3V", "CL10A106MQ8NNNC", 0.8, [1.6, 0.8, 0.8]),
    ("0603", "100nF", "100n", "50V", "CL10B104KB8NNNC", 0.8, [1.6, 0.8, 0.8]),
    ("0603", "22pF", "22p", "50V", "CL10C220JB8NNNC", 0.8, [1.6, 0.8, 0.8]),
    ("0805", "100nF", "100n", "50V", "CL21B104KBCNNNC", 1.25, [2.0, 1.25, 1.25]),
    ("0805", "1uF", "1u", "25V", "CL21A105KBFNNNE", 1.25, [2.0, 1.25, 1.25]),
    ("0805", "10uF", "10u", "25V", "CL21A106KAYNNNE", 1.25, [2.0, 1.25, 1.25]),
    ("0805", "22uF", "22u", "25V", "CL21A226MAQNNNE", 1.25, [2.0, 1.25, 1.25]),
    ("1206", "1uF", "1u", "50V", "CL31A105KBHNNNE", 1.6, [3.2, 1.6, 1.6]),
    ("1206", "10uF", "10u", "50V", "CL31A106KBHNNNE", 1.6, [3.2, 1.6, 1.6]),
    ("1206", "22uF", "22u", "25V", "CL31A226KAHNNNE", 1.6, [3.2, 1.6, 1.6]),
    ("1206", "47uF", "47u", "10V", "CL31A476MPHNNNE", 1.6, [3.2, 1.6, 1.6]),
]
cap_parts = []
for size, val, code, volt, mpn, height, bsize in CAP_SPECS:
    g = CHIP_GEOM[size]
    pid = f"C_{size}_{code}_{volt.replace('.', 'p')}"
    fp = chip_footprint(f"C{size}", size, g["pad_x"], g["pad_w"], g["pad_h"], g["court_x"], g["court_y"],
                        body("chip", bsize), height)
    cap_parts.append(part(pid, f"Capacitor {size} {val} {volt}", "Capacitor",
                          f"{val} {volt} X7R/X5R {size} MLCC", mpn, "Samsung Electro-Mechanics", "C",
                          pin2_symbol(), fp, ["capacitor", size, "smd", "passive", "mlcc"]))

# ---------------------------------------------------------------------------
# Inductors / ferrite beads
# ---------------------------------------------------------------------------
IND_SPECS = [
    ("L_0603_1uH", "Inductor 0603 1uH", "1uH", "LQM18PN1R0MFRL", "Murata", "Inductor", "L", "0603", 0.8, [1.6, 0.8, 0.8], ["inductor"]),
    ("L_0603_4u7", "Inductor 0603 4.7uH", "4.7uH", "LQM18PN4R7MFRL", "Murata", "Inductor", "L", "0603", 0.8, [1.6, 0.8, 0.8], ["inductor"]),
    ("L_0805_10uH", "Inductor 0805 10uH", "10uH", "LQM21PN100MG0L", "Murata", "Inductor", "L", "0805", 1.2, [2.0, 1.25, 1.2], ["inductor"]),
    ("L_1206_22uH", "Inductor 1206 22uH", "22uH", "LQH32CN220K23L", "Murata", "Inductor", "L", "1206", 1.6, [3.2, 1.6, 1.6], ["inductor", "power"]),
    ("L_0603_FB", "Ferrite bead 0603 120R", "120R@100MHz", "BLM18PG121SN1D", "Murata", "Ferrite Bead", "FB", "0603", 0.8, [1.6, 0.8, 0.8], ["ferrite", "bead", "emi"]),
    ("L_0805_FB", "Ferrite bead 0805 60R", "60R@100MHz", "BLM21PG600SN1D", "Murata", "Ferrite Bead", "FB", "0805", 1.2, [2.0, 1.25, 1.2], ["ferrite", "bead", "emi"]),
]
ind_parts = []
for pid, name, val, mpn, manu, cat, prefix, size, height, bsize, tags in IND_SPECS:
    g = CHIP_GEOM[size]
    fp = chip_footprint(f"L{size}", size, g["pad_x"], g["pad_w"], g["pad_h"], g["court_x"], g["court_y"],
                        body("chip", bsize, color="#2b2f36"), height)
    ind_parts.append(part(pid, name, cat, f"{val} {size} SMD {cat.lower()}", mpn, manu, prefix,
                          pin2_symbol(), fp, tags + [size, "smd", "passive"]))

# ---------------------------------------------------------------------------
# LEDs
# ---------------------------------------------------------------------------
LED_SPECS = [
    ("LED_0603_Red", "LED 0603 Red", "Red", "LTST-C191KRKT", "0603", "#f6c8c8", 0.6, [1.6, 0.8, 0.6]),
    ("LED_0603_Green", "LED 0603 Green", "Green", "LTST-C191KGKT", "0603", "#d9f2c8", 0.6, [1.6, 0.8, 0.6]),
    ("LED_0603_Blue", "LED 0603 Blue", "Blue", "LTST-C191KBKT", "0603", "#c8dcf6", 0.6, [1.6, 0.8, 0.6]),
    ("LED_0603_Yellow", "LED 0603 Yellow", "Yellow", "LTST-C191KSKT", "0603", "#f6ecc8", 0.6, [1.6, 0.8, 0.6]),
    ("LED_0805_Red", "LED 0805 Red", "Red", "LTST-C171KRKT", "0805", "#f6c8c8", 0.8, [2.0, 1.25, 0.8]),
    ("LED_0805_Green", "LED 0805 Green", "Green", "LTST-C171KGKT", "0805", "#d9f2c8", 0.8, [2.0, 1.25, 0.8]),
]
led_parts = []
for pid, name, color, mpn, size, lens, height, bsize in LED_SPECS:
    g = CHIP_GEOM[size]
    fp = chip_footprint(f"LED{size}", size, g["pad_x"], g["pad_w"], g["pad_h"], g["court_x"], g["court_y"],
                        body("led", bsize, color=lens), height)
    sym = pin2_symbol(names=("K", "A"), half_h=1.9)
    led_parts.append(part(pid, name, "LED", f"{color} LED {size} SMD", mpn, "Lite-On", "D",
                          sym, fp, ["led", "indicator", color.lower(), size, "smd"]))

# ---------------------------------------------------------------------------
# Diodes
# ---------------------------------------------------------------------------
def diode_part(pid, name, desc, mpn, manu, fp_id, package, pad_x, pad_w, pad_h, court_x, court_y, bsize, height):
    fp = {
        "id": fp_id, "package": package, "description": f"{package} diode", "default": True,
        "pads": [
            {"number": "1", "name": "K", "x": -pad_x, "y": 0.0, "width": pad_w, "height": pad_h, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
            {"number": "2", "name": "A", "x": pad_x, "y": 0.0, "width": pad_w, "height": pad_h, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        ],
        "courtyard": [{"x": -court_x, "y": -court_y}, {"x": court_x, "y": -court_y}, {"x": court_x, "y": court_y}, {"x": -court_x, "y": court_y}],
        "height_mm": height, "body": body("ic", bsize, color="#23272d"),
    }
    return part(pid, name, "Diode", desc, mpn, manu, "D", pin2_symbol(names=("K", "A")), fp,
                ["diode", package.lower(), "smd", "discrete"])

diode_parts = [
    diode_part("Diode_1N4148W", "Diode 1N4148W SOD-123", "100V 300mA fast switching diode", "1N4148W", "Diodes Incorporated", "SOD-123", "SOD-123", 1.55, 0.9, 0.8, 2.5, 1.3, [2.7, 1.6, 1.1], 1.1),
    diode_part("Diode_1N5819WS", "Schottky 1N5819WS SOD-323", "40V 1A Schottky barrier diode", "1N5819WS", "Diodes Incorporated", "SOD-323", "SOD-323", 1.1, 0.7, 0.6, 1.8, 1.0, [1.8, 1.25, 0.85], 0.85),
    diode_part("Diode_SS34", "Schottky SS34 SMA", "40V 3A Schottky rectifier", "SS34-E3/57T", "Vishay General Semiconductor", "SMA", "SMA", 2.2, 1.4, 1.5, 3.4, 2.0, [4.3, 2.6, 2.1], 2.1),
]

# ---------------------------------------------------------------------------
# Transistors (SOT-23)
# ---------------------------------------------------------------------------
SOT23_FP = lambda fp_id="SOT-23", bdef=None: {
    "id": fp_id, "package": "SOT-23", "description": "SOT-23 3-lead", "default": True,
    "pads": [
        {"number": "1", "name": "1", "x": -1.0, "y": -0.95, "width": 0.9, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "2", "name": "2", "x": -1.0, "y": 0.95, "width": 0.9, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "3", "name": "3", "x": 1.0, "y": 0.0, "width": 0.9, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
    ],
    "courtyard": [{"x": -2.2, "y": -1.7}, {"x": 2.2, "y": -1.7}, {"x": 2.2, "y": 1.7}, {"x": -2.2, "y": 1.7}],
    "height_mm": 1.0, "body": bdef or body("ic", [2.9, 1.3, 1.0]),
}

def sym3(names, types=None):
    types = types or ["passive", "passive", "passive"]
    return {
        "body_rect": [-5.08, -5.08, 5.08, 5.08], "units": 1,
        "pins": [
            {"number": "1", "name": names[0], "electrical_type": types[0], "x": -8.89, "y": 2.54, "length": 3.81, "orientation": 0.0},
            {"number": "2", "name": names[1], "electrical_type": types[1], "x": -8.89, "y": -2.54, "length": 3.81, "orientation": 0.0},
            {"number": "3", "name": names[2], "electrical_type": types[2], "x": 8.89, "y": 0.0, "length": 3.81, "orientation": 180.0},
        ],
    }

TRANS_SPECS = [
    ("Transistor_S8050", "S8050 NPN BJT SOT-23", "NPN 25V 0.5A BJT", "S8050", "Changjiang Electronics", ["B", "E", "C"]),
    ("Transistor_S8550", "S8550 PNP BJT SOT-23", "PNP 25V 0.5A BJT", "S8550", "Changjiang Electronics", ["B", "E", "C"]),
    ("Transistor_2N7002", "2N7002 N-MOSFET SOT-23", "N-channel 60V 115mA MOSFET", "2N7002LT1G", "onsemi", ["G", "S", "D"]),
    ("Transistor_AO3400A", "AO3400A N-MOSFET SOT-23", "N-channel 30V 5.7A MOSFET", "AO3400A", "Alpha & Omega Semiconductor", ["G", "S", "D"]),
    ("Transistor_BSS138", "BSS138 N-MOSFET SOT-23", "N-channel 50V 200mA logic level MOSFET", "BSS138LT1G", "onsemi", ["G", "S", "D"]),
    ("Transistor_BC847B", "BC847B NPN BJT SOT-23", "NPN 45V 100mA general purpose BJT", "BC847B,215", "Nexperia", ["B", "E", "C"]),
    ("Transistor_AO3401A", "AO3401A P-MOSFET SOT-23", "P-channel 30V 4A MOSFET", "AO3401A", "Alpha & Omega Semiconductor", ["G", "S", "D"]),
    ("Transistor_MMBT3904", "MMBT3904 NPN BJT SOT-23", "NPN 40V 200mA general purpose BJT", "MMBT3904LT1G", "onsemi", ["B", "E", "C"]),
    ("Transistor_MMBT3906", "MMBT3906 PNP BJT SOT-23", "PNP 40V 200mA general purpose BJT", "MMBT3906LT1G", "onsemi", ["B", "E", "C"]),
]
trans_parts = []
for pid, name, desc, mpn, manu, names in TRANS_SPECS:
    sym = sym3(names, ["input", "passive", "passive"])
    trans_parts.append(part(pid, name, "Transistor", desc, mpn, manu, "Q", sym, SOT23_FP(),
                            ["transistor", "mosfet" if "MOSFET" in desc else "bjt", "sot-23", "smd"]))

# ---------------------------------------------------------------------------
# Power regulators / LDOs
# ---------------------------------------------------------------------------
AMS_SYMBOL = lambda vname, ename="VIN": {
    "body_rect": [-5.08, -5.08, 5.08, 5.08], "units": 1,
    "pins": [
        {"number": "1", "name": "GND", "electrical_type": "power_in", "x": -8.89, "y": 2.54, "length": 2.54, "orientation": 0.0},
        {"number": "3", "name": ename, "electrical_type": "power_in", "x": -8.89, "y": -2.54, "length": 2.54, "orientation": 0.0},
        {"number": "2", "name": vname, "electrical_type": "power_out", "x": 8.89, "y": 0.0, "length": 2.54, "orientation": 180.0},
    ],
}
AMS_FP = {
    "id": "SOT-223", "package": "SOT-223", "description": "SOT-223-4 (tab = VOUT)", "default": True,
    "pads": [
        {"number": "1", "name": "GND", "x": -2.85, "y": 2.3, "width": 0.9, "height": 1.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "2", "name": "VOUT", "x": -2.85, "y": 0.0, "width": 0.9, "height": 1.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "3", "name": "VIN", "x": -2.85, "y": -2.3, "width": 0.9, "height": 1.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "4", "name": "VOUT", "x": 2.9, "y": 0.0, "width": 3.4, "height": 2.2, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
    ],
    "pin_map": {"2": ["2", "4"]},
    "courtyard": [{"x": -4.4, "y": -4.0}, {"x": 5.4, "y": -4.0}, {"x": 5.4, "y": 4.0}, {"x": -4.4, "y": 4.0}],
    "height_mm": 1.8, "body": body("ic", [6.5, 3.5, 1.7], offset=(0.1, 0.0), color="#23272d"),
}
def sot23_ldo_fp():
    fp = SOT23_FP()
    fp["courtyard"] = [{"x": -2.2, "y": -1.7}, {"x": 2.2, "y": -1.7}, {"x": 2.2, "y": 1.7}, {"x": -2.2, "y": 1.7}]
    fp["height_mm"] = 1.1
    fp["body"] = body("ic", [2.9, 1.3, 1.0], color="#23272d")
    return fp

TO220_FP = {
    "id": "TO-220-3", "package": "TO-220", "description": "TO-220 3-lead (vertical)", "default": True,
    "pads": [
        {"number": "1", "name": "IN", "x": -2.54, "y": 0.0, "width": 1.6, "height": 1.6, "shape": "rect", "smd": False, "drill_mm": 0.9, "plated": True},
        {"number": "2", "name": "GND", "x": 0.0, "y": 0.0, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.9, "plated": True},
        {"number": "3", "name": "OUT", "x": 2.54, "y": 0.0, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.9, "plated": True},
    ],
    "courtyard": [{"x": -5.8, "y": -6.2}, {"x": 5.8, "y": -6.2}, {"x": 5.8, "y": 1.5}, {"x": -5.8, "y": 1.5}],
    "height_mm": 9.0, "body": body("ic", [10.2, 4.5, 9.0], offset=(0.0, -3.4), color="#23272d"),
}
LM7805_SYM = {
    "body_rect": [-5.08, -5.08, 5.08, 5.08], "units": 1,
    "pins": [
        {"number": "1", "name": "IN", "electrical_type": "power_in", "x": -8.89, "y": 2.54, "length": 3.81, "orientation": 0.0},
        {"number": "2", "name": "GND", "electrical_type": "power_in", "x": -8.89, "y": -2.54, "length": 3.81, "orientation": 0.0},
        {"number": "3", "name": "OUT", "electrical_type": "power_out", "x": 8.89, "y": 0.0, "length": 3.81, "orientation": 180.0},
    ],
}
power_parts = [
    part("AMS1117-5.0", "AMS1117-5.0 LDO 5.0V", "Power", "1A low dropout linear regulator, 5.0V fixed, SOT-223", "AMS1117-5.0", "Advanced Monolithic Systems", "U", AMS_SYMBOL("VOUT"), AMS_FP, ["ldo", "regulator", "5v", "power", "sot-223"]),
    part("XC6206P332MR", "XC6206P332MR LDO 3.3V", "Power", "200mA low dropout regulator 3.3V SOT-23", "XC6206P332MR", "Torex Semiconductor", "U", sym3(["GND", "VOUT", "VIN"], ["power_in", "power_out", "power_in"]), sot23_ldo_fp(), ["ldo", "regulator", "3.3v", "power", "sot-23"]),
    part("MCP1700-3302E_TT", "MCP1700-3302E/TT LDO 3.3V", "Power", "250mA low quiescent current LDO 3.3V SOT-23", "MCP1700-3302E/TT", "Microchip Technology", "U", sym3(["GND", "VOUT", "VIN"], ["power_in", "power_out", "power_in"]), sot23_ldo_fp(), ["ldo", "regulator", "3.3v", "power", "sot-23"]),
    part("LM7805_TO220", "LM7805 5V regulator TO-220", "Power", "1.5A 5V linear voltage regulator TO-220", "LM7805CT/NOPB", "Texas Instruments", "U", LM7805_SYM, TO220_FP, ["regulator", "5v", "linear", "to-220", "power"]),
]

# ---------------------------------------------------------------------------
# ICs: op-amp, timer, DIP-8 / DIP-28 MCUs
# ---------------------------------------------------------------------------
SOIC8_FP = {
    "id": "SOIC-8", "package": "SOIC-8", "description": "SOIC-8 1.27 mm pitch", "default": True,
    "pads": [
        {"number": "1", "name": "1", "x": -2.7, "y": -1.905, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "2", "name": "2", "x": -2.7, "y": -0.635, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "3", "name": "3", "x": -2.7, "y": 0.635, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "4", "name": "4", "x": -2.7, "y": 1.905, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "5", "name": "5", "x": 2.7, "y": 1.905, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "6", "name": "6", "x": 2.7, "y": 0.635, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "7", "name": "7", "x": 2.7, "y": -0.635, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "8", "name": "8", "x": 2.7, "y": -1.905, "width": 1.55, "height": 0.6, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
    ],
    "courtyard": [{"x": -4.0, "y": -2.85}, {"x": 4.0, "y": -2.85}, {"x": 4.0, "y": 2.85}, {"x": -4.0, "y": 2.85}],
    "height_mm": 1.75, "body": body("ic", [4.9, 3.9, 1.75]),
}

def soic8_symbol(pin_defs):
    # pin_defs: list of 8 (number, name, type) in package pin order 1..8
    pins = []
    left = pin_defs[:4]
    right = pin_defs[4:]
    for i, (num, name, et) in enumerate(left):
        pins.append({"number": num, "name": name, "electrical_type": et, "x": -8.89, "y": 3.81 - i * 2.54, "length": 3.81, "orientation": 0.0})
    # right side bottom-to-top in library Y-up: pin5 bottom, pin8 top
    for i, (num, name, et) in enumerate(reversed(right)):
        pins.append({"number": num, "name": name, "electrical_type": et, "x": 8.89, "y": 3.81 - i * 2.54, "length": 3.81, "orientation": 180.0})
    return {"body_rect": [-5.08, -5.08, 5.08, 5.08], "units": 1, "pins": pins}

def dip_footprint(fp_id, package, n, row_spacing=7.62, pitch=2.54, pad_w=1.6, pad_h=1.6, drill=0.8, bsize=None):
    half = n // 2
    pads = []
    for i in range(n):
        num = str(i + 1)
        if i < half:
            x = -row_spacing / 2.0
            y = -(half - 1) * pitch / 2.0 + i * pitch
        else:
            x = row_spacing / 2.0
            y = (half - 1) * pitch / 2.0 - (i - half) * pitch
        pads.append({
            "number": num, "name": num, "x": round(x, 3), "y": round(y, 3),
            "width": pad_w, "height": pad_h, "shape": "rect" if i == 0 else "circle",
            "smd": False, "drill_mm": drill, "plated": True,
        })
    cy = half * pitch / 2.0 + 1.4
    cx = row_spacing / 2.0 + 1.5
    return {
        "id": fp_id, "package": package, "description": f"{package} through-hole", "default": True,
        "pads": pads,
        "courtyard": [{"x": -cx, "y": -cy}, {"x": cx, "y": -cy}, {"x": cx, "y": cy}, {"x": -cx, "y": cy}],
        "height_mm": 3.3 if "DIP" in package else 1.75,
        "body": body("ic", bsize or [6.35, half * pitch + 1.0, 3.3], color="#23272d"),
    }

LM358_SYM = soic8_symbol([
    ("1", "OUT1", "output"), ("2", "IN1-", "input"), ("3", "IN1+", "input"), ("4", "GND", "power_in"),
    ("5", "IN2+", "input"), ("6", "IN2-", "input"), ("7", "OUT2", "output"), ("8", "VCC", "power_in"),
])
NE555_SYM = soic8_symbol([
    ("1", "GND", "power_in"), ("2", "TRIG", "input"), ("3", "OUT", "output"), ("4", "RESET", "input"),
    ("5", "CTRL", "input"), ("6", "THRES", "input"), ("7", "DISCH", "passive"), ("8", "VCC", "power_in"),
])
LM393_SYM = soic8_symbol([
    ("1", "OUT1", "output"), ("2", "IN1-", "input"), ("3", "IN1+", "input"), ("4", "GND", "power_in"),
    ("5", "IN2+", "input"), ("6", "IN2-", "input"), ("7", "OUT2", "output"), ("8", "VCC", "power_in"),
])
# ATtiny85 DIP-8: reuse the existing symbol definition
attiny_data = json.loads((ROOT / "attiny85.json").read_text(encoding="utf-8"))
attiny_symbol = attiny_data["symbol"]
dip8_fp = {
    "id": "DIP-8", "package": "DIP-8", "description": "DIP-8 7.62 mm row spacing", "default": True,
    "pads": [
        {"number": "1", "name": "PB5", "x": -3.81, "y": -3.81, "width": 1.6, "height": 1.6, "shape": "rect", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "2", "name": "PB3", "x": -3.81, "y": -1.27, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "3", "name": "PB4", "x": -3.81, "y": 1.27, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "4", "name": "GND", "x": -3.81, "y": 3.81, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "5", "name": "PB0", "x": 3.81, "y": 3.81, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "6", "name": "PB1", "x": 3.81, "y": 1.27, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "7", "name": "PB2", "x": 3.81, "y": -1.27, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "8", "name": "VCC", "x": 3.81, "y": -3.81, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
    ],
    "courtyard": [{"x": -5.3, "y": -5.3}, {"x": 5.3, "y": -5.3}, {"x": 5.3, "y": 5.3}, {"x": -5.3, "y": 5.3}],
    "height_mm": 3.3, "body": body("ic", [6.35, 9.4, 3.3], color="#23272d"),
}

# ATmega328P-PU DIP-28
atmega_pin_defs = [
    ("1", "PC6-RESET", "input"), ("2", "PD0-RXD", "bidirectional"), ("3", "PD1-TXD", "bidirectional"),
    ("4", "PD2", "bidirectional"), ("5", "PD3", "bidirectional"), ("6", "PD4", "bidirectional"),
    ("7", "VCC", "power_in"), ("8", "GND", "power_in"), ("9", "PB6-XTAL1", "bidirectional"),
    ("10", "PB7-XTAL2", "bidirectional"), ("11", "PD5", "bidirectional"), ("12", "PD6", "bidirectional"),
    ("13", "PD7", "bidirectional"), ("14", "PB0", "bidirectional"), ("15", "PB1", "bidirectional"),
    ("16", "PB2-SS", "bidirectional"), ("17", "PB3-MOSI", "bidirectional"), ("18", "PB4-MISO", "bidirectional"),
    ("19", "PB5-SCK", "bidirectional"), ("20", "AVCC", "power_in"), ("21", "AREF", "passive"),
    ("22", "GND", "power_in"), ("23", "PC0", "bidirectional"), ("24", "PC1", "bidirectional"),
    ("25", "PC2", "bidirectional"), ("26", "PC3", "bidirectional"), ("27", "PC4", "bidirectional"),
    ("28", "PC5", "bidirectional"),
]
atmega_sym_pins = []
for i, (num, name, et) in enumerate(atmega_pin_defs):
    if i < 14:
        x, y, orient = -15.24, 16.51 - i * 2.54, 0.0
    else:
        x, y, orient = 15.24, -16.51 + (i - 14) * 2.54, 180.0
    atmega_sym_pins.append({"number": num, "name": name, "electrical_type": et, "x": x, "y": round(y, 2), "length": 2.54, "orientation": orient})
atmega_symbol = {"body_rect": [-12.7, -19.05, 12.7, 19.05], "units": 1, "pins": atmega_sym_pins}
atmega_fp = dip_footprint("DIP-28", "DIP-28", 28, row_spacing=7.62, pitch=2.54, pad_w=1.8, pad_h=1.6, drill=0.8, bsize=[6.35, 35.6, 3.3])
dip28_fp = {
    "id": "DIP-28", "package": "DIP-28", "description": "DIP-28 7.62 mm row spacing", "default": True,
    "pads": [
        {"number": p["number"], "name": p["name"], "x": p["x"], "y": p["y"], "width": 1.8, "height": 1.6,
         "shape": p["shape"], "smd": False, "drill_mm": 0.8, "plated": True}
        for p in atmega_fp["pads"]
    ],
    "courtyard": [{"x": -5.4, "y": -18.6}, {"x": 5.4, "y": -18.6}, {"x": 5.4, "y": 18.6}, {"x": -5.4, "y": 18.6}],
    "height_mm": 3.3, "body": body("ic", [6.35, 35.6, 3.3], color="#23272d"),
}
ic_parts = [
    part("LM358DR", "LM358DR dual op-amp SOIC-8", "IC", "Dual operational amplifier, SOIC-8", "LM358DR", "Texas Instruments", "U", LM358_SYM, SOIC8_FP, ["opamp", "analog", "soic-8"]),
    part("NE555DR", "NE555DR timer SOIC-8", "IC", "Precision timer, SOIC-8", "NE555DR", "Texas Instruments", "U", NE555_SYM, SOIC8_FP, ["timer", "analog", "soic-8"]),
    part("LM393DR", "LM393DR dual comparator SOIC-8", "IC", "Dual differential comparator, open-collector outputs, SOIC-8", "LM393DR", "Texas Instruments", "U", LM393_SYM, SOIC8_FP, ["comparator", "analog", "soic-8"]),
    part("ATtiny85-20PU", "ATtiny85-20PU MCU DIP-8", "MCU", "AVR 8-bit microcontroller, 8 KB flash, DIP-8", "ATtiny85-20PU", "Microchip Technology", "U", attiny_symbol, dip8_fp, ["mcu", "avr", "attiny", "dip-8"]),
    part("ATmega328P-PU", "ATmega328P-PU MCU DIP-28", "MCU", "AVR 8-bit microcontroller, 32 KB flash, DIP-28", "ATmega328P-PU", "Microchip Technology", "U", atmega_symbol, dip28_fp, ["mcu", "avr", "atmega", "dip-28"]),
]

# ---------------------------------------------------------------------------
# Connectors: 1xN 2.54mm headers + test point
# ---------------------------------------------------------------------------
def header_part(n):
    half = (n - 1) / 2.0
    pins = []
    for i in range(n):
        pins.append({"number": str(i + 1), "name": str(i + 1), "electrical_type": "passive", "x": 6.35,
                     "y": round(half * 2.54 - i * 2.54, 2), "length": 2.54, "orientation": 180.0})
    dy = half * 2.54 + 2.54
    sym = {"body_rect": [-3.81, -dy, 3.81, dy], "units": 1, "pins": pins}
    pads = []
    for i in range(n):
        pads.append({"number": str(i + 1), "name": str(i + 1), "x": 0.0, "y": round((i - half) * 2.54, 2),
                     "width": 1.7, "height": 1.7, "shape": "rect" if i == 0 else "circle", "smd": False,
                     "drill_mm": 1.0, "plated": True})
    len_y = (n - 1) * 2.54 + 2.5
    cy = half * 2.54 + 1.4
    fp = {"id": f"Header_1x{n:02d}_P2.54", "package": f"THT-1x{n:02d}-2.54mm", "description": f"{n}-pin 2.54mm header", "default": True,
          "pads": pads,
          "courtyard": [{"x": -1.4, "y": round(-cy, 2)}, {"x": 1.4, "y": round(-cy, 2)}, {"x": 1.4, "y": round(cy, 2)}, {"x": -1.4, "y": round(cy, 2)}],
          "height_mm": 2.5, "body": body("header", [2.5, round(len_y, 2), 2.5], pins=n)}
    mpn = f"PBC{n:02d}SAAN"
    return part(f"Conn_01x{n:02d}", f"Connector 1x{n:02d} 2.54mm", "Connector", f"{n}-pin 2.54 mm through-hole header",
                mpn, "Sullins Connector Solutions", "J", sym, fp, ["connector", "header", "2.54mm", "through-hole"])

conn_parts = [header_part(n) for n in [3, 5, 6, 8, 10, 12, 16]]
tp_fp = {
    "id": "TestPoint_1mm", "package": "SMD-TP-1mm", "description": "1 mm SMD test point", "default": True,
    "pads": [{"number": "1", "name": "1", "x": 0.0, "y": 0.0, "width": 1.0, "height": 1.0, "shape": "circle", "smd": True, "drill_mm": 0.0, "layer": "top"}],
    "courtyard": [{"x": -1.0, "y": -1.0}, {"x": 1.0, "y": -1.0}, {"x": 1.0, "y": 1.0}, {"x": -1.0, "y": 1.0}],
    "height_mm": 0.5, "body": body("chip", [1.0, 1.0, 0.5], color="#c9a227"),
}
tp_sym = {"body_rect": [-2.54, -1.27, 2.54, 1.27], "units": 1,
          "pins": [{"number": "1", "name": "TP", "electrical_type": "passive", "x": -5.08, "y": 0.0, "length": 2.54, "orientation": 0.0}]}
conn_parts.append(part("TestPoint_1mm", "Test point 1mm SMD", "Connector", "SMD test point pad (1 mm)", "TESTPOINT-1MM", "Generic", "TP", tp_sym, tp_fp, ["testpoint", "smd", "debug"]))

# ---------------------------------------------------------------------------
# Mechanical / timing: tact switch, crystals, mounting holes
# ---------------------------------------------------------------------------
tact_sym = pin2_symbol(half_h=3.81)
tact_fp = {
    "id": "TactileSwitch_6x6_THT", "package": "SW-TACT-6x6", "description": "6x6 mm tactile switch, 4 THT pins (1-2 / 3-4)", "default": True,
    "pads": [
        {"number": "1", "name": "1", "x": -3.25, "y": -2.25, "width": 1.8, "height": 1.8, "shape": "rect", "smd": False, "drill_mm": 1.0, "plated": True},
        {"number": "2", "name": "2", "x": 3.25, "y": -2.25, "width": 1.8, "height": 1.8, "shape": "circle", "smd": False, "drill_mm": 1.0, "plated": True},
        {"number": "3", "name": "3", "x": -3.25, "y": 2.25, "width": 1.8, "height": 1.8, "shape": "circle", "smd": False, "drill_mm": 1.0, "plated": True},
        {"number": "4", "name": "4", "x": 3.25, "y": 2.25, "width": 1.8, "height": 1.8, "shape": "circle", "smd": False, "drill_mm": 1.0, "plated": True},
    ],
    "pin_map": {"1": ["1", "2"], "2": ["3", "4"]},
    "courtyard": [{"x": -4.4, "y": -3.4}, {"x": 4.4, "y": -3.4}, {"x": 4.4, "y": 3.4}, {"x": -4.4, "y": 3.4}],
    "height_mm": 5.0, "body": body("box", [6.0, 6.0, 5.0], color="#22252b"),
}
crystal_sym = pin2_symbol(half_h=1.9)
crystal3225_fp = {
    "id": "Crystal_3225", "package": "3225", "description": "3.2 x 2.5 mm SMD crystal", "default": True,
    "pads": [
        {"number": "1", "name": "1", "x": -1.1, "y": 0.0, "width": 1.3, "height": 1.2, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
        {"number": "2", "name": "2", "x": 1.1, "y": 0.0, "width": 1.3, "height": 1.2, "shape": "rect", "smd": True, "drill_mm": 0.0, "layer": "top"},
    ],
    "courtyard": [{"x": -2.2, "y": -1.8}, {"x": 2.2, "y": -1.8}, {"x": 2.2, "y": 1.8}, {"x": -2.2, "y": 1.8}],
    "height_mm": 0.8, "body": body("box", [3.2, 2.5, 0.8], color="#c8c8c8"),
}
crystalhc49_fp = {
    "id": "HC-49S", "package": "HC-49S", "description": "HC-49S through-hole crystal, 4.88 mm pitch", "default": True,
    "pads": [
        {"number": "1", "name": "1", "x": -2.44, "y": 0.0, "width": 1.6, "height": 1.6, "shape": "rect", "smd": False, "drill_mm": 0.8, "plated": True},
        {"number": "2", "name": "2", "x": 2.44, "y": 0.0, "width": 1.6, "height": 1.6, "shape": "circle", "smd": False, "drill_mm": 0.8, "plated": True},
    ],
    "courtyard": [{"x": -6.0, "y": -3.0}, {"x": 6.0, "y": -3.0}, {"x": 6.0, "y": 3.0}, {"x": -6.0, "y": 3.0}],
    "height_mm": 3.5, "body": body("box", [11.0, 4.7, 3.5], color="#c8c8c8"),
}

def mounting_hole(dia, fp_id):
    p = fp_id
    c = dia / 2.0 + 0.5
    fp = {
        "id": fp_id, "package": f"NPTH-{dia}mm", "description": f"{dia} mm NPTH mounting hole", "default": True,
        "pads": [{"number": "", "name": "", "x": 0.0, "y": 0.0, "width": dia, "height": dia, "shape": "circle", "smd": False, "drill_mm": dia, "plated": False}],
        "courtyard": [{"x": -round(c, 2), "y": -round(c, 2)}, {"x": round(c, 2), "y": -round(c, 2)}, {"x": round(c, 2), "y": round(c, 2)}, {"x": -round(c, 2), "y": round(c, 2)}],
        "height_mm": 0.0,
    }
    return part(fp_id, f"Mounting hole {dia} mm NPTH", "Mechanical", f"{dia} mm non-plated mounting hole (board-only footprint)", "", "", "H",
                {"body_rect": [0.0, 0.0, 0.0, 0.0], "units": 1, "pins": []}, fp, ["mounting-hole", "npth", "mechanical", "hole"],
                in_bom=False, on_board=True, lifecycle="")

mech_parts = [
    part("TactileSwitch_6x6_THT", "Tactile switch 6x6 mm THT", "Switch", "6x6 mm momentary tactile switch, 4 THT pins", "TS-1187A-B-A-B", "XKB Connectivity", "SW", tact_sym, tact_fp, ["switch", "tactile", "button", "through-hole"]),
    part("Crystal_8MHz_3225", "Crystal 8 MHz 3225 SMD", "Crystal", "8 MHz SMD crystal, 3.2 x 2.5 mm", "ABM8-8.000MHZ-B2-T", "Abracon", "Y", crystal_sym, crystal3225_fp, ["crystal", "oscillator", "8mhz", "smd"]),
    part("Crystal_8MHz_HC49S", "Crystal 8 MHz HC-49S THT", "Crystal", "8 MHz HC-49S through-hole crystal", "HC-49S-8.000MHZ", "Generic", "Y", crystal_sym, crystalhc49_fp, ["crystal", "oscillator", "8mhz", "through-hole"]),
    mounting_hole(2.2, "MountingHole_2.2mm"),
    mounting_hole(4.3, "MountingHole_4.3mm"),
]

# ---------------------------------------------------------------------------
# Write catalog files
# ---------------------------------------------------------------------------
CATALOGS = {
    "catalog_resistors.json": res_parts,
    "catalog_capacitors.json": cap_parts,
    "catalog_inductors.json": ind_parts,
    "catalog_diodes_leds.json": diode_parts + led_parts,
    "catalog_transistors.json": trans_parts,
    "catalog_power.json": power_parts,
    "catalog_ics.json": ic_parts,
    "catalog_connectors.json": conn_parts,
    "catalog_mechanical.json": mech_parts,
}
all_ids = set()
for fname, parts in CATALOGS.items():
    for p in parts:
        assert p["id"] not in all_ids, f"duplicate catalog id {p['id']}"
        all_ids.add(p["id"])
    out = {"schema": "seda-part-catalog/1", "parts": parts}
    (ROOT / fname).write_text(json.dumps(out, indent=2) + "\n", encoding="utf-8")
print("catalog parts:", len(all_ids))
for fname, parts in CATALOGS.items():
    print(f"  {fname}: {len(parts)}")
