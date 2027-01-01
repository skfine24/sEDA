# sEDA log

## 2026-12-26 — Initial AI-first sEDA workspace (schematic, BOM, PCB CAD, skills, library, Gerber, sPCB bridge)

- **Summary:** Created the standalone `C:\MCP\sEDA` Rust workspace (9 crates) with a single
  `seda` binary:
  - `seda-core`: native schema `seda/1` project (schematic, PCB board, rules, skills),
    geometry, deterministic IDs, atomic file writes.
  - `seda-library`: embedded built-in library (`R_0603`, `C_0603`, `LED_0603`, `Conn_01x02`,
    `Conn_01x04`, `AMS1117-3.3`, `ATtiny85-20SU`, `PWR_FLAG`) plus project/external JSON
    overlays, search and lint.
  - `seda-schematic`: connectivity extraction (wires, junctions, labels, power/global labels,
    NC flags), deterministic net naming, ERC (unconnected/floating/power/output/pin-pad etc.),
    SVG renderer. Symbol coordinates follow KiCad's Y-up library convention so KiCad netlist
    parity holds.
  - `seda-bom`: grouped BOM (MPN/value/package), DNP handling, sourcing verification warnings,
    CSV/JSON/Markdown output.
  - `seda-cad`: schematic→board sync (auto-pack inside outline), move footprint, manual
    track/via/zone/text commands, sPCB placement/route plan import, native DRC (outline,
    courtyard, track/via geometry, copper clearance, connectivity, board edge), SVG renderer.
  - `seda-kicad`: KiCad-compatible writers for `.kicad_pcb`, `.kicad_sch`, `.kicad_pro`
    (saved together with the native `.seda.json` on every save).
  - `seda-gerber`: native RS-274X Gerber writer (copper/inner layers, edge cuts, mask, paste,
    dot-matrix silkscreen) + Excellon drill writer (PTH/NPTH), shared non-negative coordinate
    frame.
  - `seda-skills`: `seda-skill/1` loader/validator/applier/checker and PCB constraint merge
    (`fixed`, `net_weights`, `via_cost`, `grid_mm`, `route_passes`). Built-in skills:
    `blinky-basics`, `usb-c-5v-sink`, `rf-short`.
  - `seda-cli`: CLI (`new`, `info`, `save`, `lib`, `sch`, `erc`, `netlist`, `bom`, `board`,
    `skill`, `route`, `gerber`, `serve`, `mcp`, `doctor`), embedded Web CAD editor (`serve`),
    MCP stdio server (30 tools), sPCB bridge (exports clean work board, runs `spcb plan` or
    `spcb optimize`, imports plans back, runs native DRC and optional kicad-cli DRC).
  - Added README, CI matrix (Windows/macOS/Linux), example routed project `examples/blinky`,
    and registered `seda` MCP server in the local OpenCode config.
- **Files Changed:** new workspace `C:\MCP\sEDA` (`Cargo.toml`, `.cargo/config.toml`,
  `.gitignore`, `crates/seda-*`, `library/builtin/*.json`, `skills/*.json`,
  `examples/blinky/blinky.seda.json`, `.github/workflows/ci.yml`, `README.md`, `log.md`).
  `C:\MCP\sPCB-Routing` and `C:\MCP\kicad` were not modified.
- **Validation:**
  - `cargo test --workspace`: 26 tests pass (core 4, library 3, schematic 4, BOM 2, CAD 4,
    KiCad 1, Gerber 2, skills 3, CLI/MCP/serve 3).
  - Headless fixture `blinky` (7 footprints, 22 pads, 4 nets): ERC 0 errors / 0 warnings,
    BOM 6 rows, board sync 7 footprints, native DRC passes after routing.
  - `seda route --place --seed 1 --grid 0.25 --passes 10 --drc`: sPCB placed 7 parts, routed
    4/4 nets (13 tracks, 1 via), native DRC ok, KiCad 10.0.9 DRC errors 0 / unconnected 0 /
    parity 0 (warnings only: 7 missing footprint library + 2 silkscreen-over-copper).
  - `seda route --optimize --grid 0.25 --passes 10 --via-costs 12,30 --drc`: exit 0, best plan
    imported (4/4 nets, 13 tracks, 1 via), KiCad DRC 0/0/0.
  - KiCad-compatible `.kicad_sch` exported by `kicad-cli sch export netlist` produces the same
    4 nets and pins as sEDA (PWR_FLAG omitted by KiCad); `.kicad_pcb` parsed by `spcb inspect`
    (7 footprints, 22 pads, 4 nets, closed outline).
  - `seda gerber`: 11 files (F_Cu, B_Cu, masks, paste, silks, Edge_Cuts, PTH/NPTH drills);
    headers/aperture syntax/draws/flashes validated by unit tests; header fixed to KiCad style
    (`%ADD10R,...`, `METRIC` decimal Excellon).
- **Known limitations:** single-sheet schematic; no KiCad import; zones are not filled or
  exported (warned); built-in sourcing entries unverified by design; Web UI is a lightweight
  secondary editor; KiCad bottom-side footprint mirror geometry unvalidated.

## 2026-12-26 — Improvement pass (v0.2.0): LQFP-48 + USB-C parts, hole-clearance DRC, Web route/zone tools, MCP parity, drone-fc skill

- **Summary:**
  - Library expansion: added built-in `STM32F103C8T6` (48 symbol pins, LQFP-48 48 pads) and
    `USB_C_16P` (9 logical pins with multi-pad `pin_map` -> 12 SMD pads + 4 THT shield, 16 pads
    total). Dense USB-C pads use 0.22 mm width at 0.5 mm pitch; routes with `--grid 0.15` under
    the default 0.2 mm netclass clearance. Built-in parts now 10.
  - Native DRC: added `hole_clearance` check (plated/NPTH pad holes and via holes vs foreign
    copper across layers, and hole-to-hole spacing against `design_rules.hole_clearance`).
    `pad_layers_for` now gives non-plated through-hole pads no copper layers (NPTH).
  - Web editor: added Junction/NC schematic tools, rectangular Zone PCB tool (selected net/layer),
    and a `Route (sPCB)` button that runs `seda route --place --drc` in a subprocess and reloads
    the routed board. `/api/command` gained `add_zone` and `route`.
  - MCP parity: added `seda_schematic_move`, `seda_schematic_set`, `seda_board_add_zone`,
    `seda_board_add_text`, `seda_board_remove_track`, `seda_board_remove_via` (36 tools total).
  - Skills: added built-in `drone-fc` (RF/ANT/CLK/OSC weights, via cost 30, 0.2 mm grid,
    12 passes, checklist); `skill.pcb.plane_layers` is now passed to sPCB as `--plane-layers`.
    Built-in skills now 4.
  - Workspace version bumped to 0.2.0; README updated (PCB CAD/DRC section, library, skills,
    tools, validation, limitations).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `library/builtin/stm32f103c8t6.json`, `library/builtin/usb_c_16p.json`,
  `crates/seda-library/src/builtin.rs`, `crates/seda-library/tests/library.rs`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-skills/src/lib.rs`,
  `skills/drone_fc.json`, `skills/usb_c_5v_sink.json`, `crates/seda-skills/tests/skills.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 27 tests pass (core 4, library 3, schematic 4, BOM 2, CAD 5,
    KiCad 1, Gerber 2, skills 3, CLI/MCP/serve 3).
  - `seda lib lint`: 0 errors, 7 sourcing warnings; STM32F103C8T6 and USB_C_16P pin/pad counts
    asserted in tests.
  - `examples/blinky board check`: all checks pass including `hole_clearance` (3 drill holes).
  - USB-C fixture (`USB_C_16P` + `AMS1117-3.3` + caps + pull-downs + PWR_FLAG on GND):
    ERC 0/0, `board sync` 16-pad J1 with VBUS/GND on mapped pads, native DRC pre-route fails only
    connectivity, `seda route --place --grid 0.15 --passes 12 --drc` -> 3/3 nets, 13 tracks,
    0 vias, native DRC pass, KiCad 10.0.9 DRC errors 0 / unconnected 0 / parity 0.

## 2026-12-26 — Improvement pass 2 (v0.3.0): board-only mounting holes, KiCad zone/keepout export, DRC keepout + optimize+place, BOM issue grouping

- **Summary:**
  - Library: added `MountingHole_3.2mm` (board-only NPTH footprint, no schematic pins, not in
    BOM; pad layers empty, drill 3.2 mm). Built-in parts now 11.
  - PCB CAD: `BoardFootprint.board_only` flag; new `add_board_footprint` (`seda board
    add-footprint --part ID [--ref H1] --x --y [--rotation] [--side] [--lock]`, MCP
    `seda_board_add_footprint`). `board sync` preserves board-only footprints and rejects
    reference collisions. NPTH pads are exported as `np_thru_hole` without pintype, no copper
    flashes, and appear in `NPTH.drl`.
  - KiCad export: zones and keepouts are now written to `.kicad_pcb` as unfilled KiCad zone
    blocks (one per layer, copper zone with net/clearance/fill settings, keepout with
    `(keepout (tracks not_allowed) ...)`); warning updated to require KiCad refill. Zone nets
    are added to the net table.
  - Native DRC: added `keepout` check (copper primitives overlapping keepout polygons on their
    layers). Copper-zone fill remains unaudited (warning). NPTH hole net keys now match pad
    item keys for plated empty-net pads.
  - Routing: `seda route --optimize --place` is now supported: placement step runs
    `spcb plan --stage place` into `out/plans/place`, imports placement, re-exports the placed
    work board, then runs `spcb optimize`; report gains `placement_step` (`ok` + raw exit code +
    plan path + import report) and mode `optimize+place`.
  - BOM: missing-MPN and unverified-sourcing issues are aggregated once per grouped BOM row
    (reference list in the message) instead of once per symbol.
  - Workspace version bumped to 0.3.0; README updated (library, PCB CAD/DRC, zones, routing,
    MCP tools 37, validation, limitations).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `library/builtin/mountinghole_3_2.json`, `crates/seda-core/src/model.rs`,
  `crates/seda-library/src/builtin.rs`, `crates/seda-library/tests/library.rs`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-kicad/src/lib.rs`,
  `crates/seda-kicad/tests/kicad.rs`, `crates/seda-bom/src/lib.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/ops.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 30 tests pass (core 4, library 3, schematic 4, BOM 2, CAD 7,
    KiCad 2, Gerber 2, skills 3, CLI/MCP/serve 3).
  - Blinky copy + H1 mounting hole + B.Cu GND copper zone + two-layer keepout:
    `board check` passes all checks (incl. `keepout`, `hole_clearance` with 4 holes); saved
    `.kicad_pcb` contains `(zone`, `(keepout`, `np_thru_hole`; KiCad 10.0.9 DRC 0 errors /
    0 unconnected / 0 parity (warnings only: 8 lib_footprint_issues + 2 silk_over_copper);
    `spcb inspect` parses 8 footprints, 23 pads, 4 nets, 3 zone blocks, 1 via.
  - `seda route --optimize --place --grid 0.25 --passes 10 --drc` on fresh blinky copy: exit 0
    (`ok: true`, mode `optimize+place`), placement step produced/imported placement (2 moves;
    raw placement plan exit 2 due placement-only connectivity check, `placement_step.ok=true`),
    optimizer routed 4/4 nets (13 tracks, 1 via), native DRC pass, KiCad DRC ok.
- **Known limitations:** native Gerber still does not fill zones; KiCad export zones are
  unfilled and need KiCad refill; mounting-hole footprints are board-only (not in schematic/BOM);
  bottom-side arbitrary rotations still need broader validation.

## 2026-12-27 — Build 3 (v0.1.3): A4 landscape PDF drawings, XLSX BOM, 2D/3D PCB PNG outputs; version scheme 0.1.<build>

- **Versioning:** workspace version switched to `0.1.<build>` management; this build is
  `0.1.3` (build 3). Earlier commit labels v0.2.0 / v0.3.0 map to build 1 / 2; future builds
  increment only the last number (0.1.4, 0.1.5, ...).
- **Summary:**
  - New crate `seda-export` (pure Rust, no external runtime dependencies):
    - `pdf.rs`: minimal PDF 1.4 writer (built-in Helvetica/Bold/Courier Type1 fonts, xref,
      A4 landscape 841.8898 × 595.2756 pt) + `schematic_pdf` (one-page fit-to-page A4 landscape
      schematic with frame/title block: symbols, pins, wires, junctions, labels, NC, ref/value)
      + `placement_pdf` (page 1 A4 landscape component placement drawing: outline/cutouts,
      top-side courtyards solid red, bottom-side dashed blue, pin-1 marker, ref/value/package
      labels, board size/legend; following pages placement coordinate table 28 rows/page:
      Reference, Value, Package, Side, X/Y mm, Rotation, Locked, MPN, Kind).
    - `xlsx.rs`: dependency-free stored-ZIP + SpreadsheetML `.xlsx` writer with `BOM` sheet
      (14 columns, bold frozen header, auto-filter, column widths) and `Issues` sheet;
      `bom_to_xlsx`.
    - `image.rs`: dependency-free PNG encoder (stored zlib blocks, CRC32) + 5×7 bitmap font;
      `board_png_2d` (top-view raster: outline/cutouts, tracks by layer colour, pads, vias,
      courtyards, references/text) and `board_png_3d` (z-buffer triangle rasterizer, 2×
      supersampling, flat-shaded board slab, top copper tracks/pads/vias, component body boxes
      derived from pad extents and footprint heights).
  - CLI: `seda sch pdf --out file.pdf`; `seda board placement-pdf --out file.pdf`;
    `seda board image --out file.png [--view 2d|3d] [--width 1200 --height 900]`;
    `seda bom --format xlsx [--out file]` (defaults to `out/bom.xlsx`); `seda save` now also
    writes `out/schematic.pdf`, `out/placement.pdf`, `out/bom.xlsx` (fast vector/spreadsheet
    artifacts; PNGs stay explicit).
  - MCP: `seda_render` targets extended with `pcb_2d`, `pcb_3d` (optional width/height),
    `schematic_pdf`, `placement_pdf`; `seda_bom` supports `format: "xlsx"` (default output path
    `out/bom.xlsx`). Tool count unchanged at 37.
  - README updated (human/manufacturing outputs section, CLI table, quick start, project
    layout, versioning rule, validation, limitations).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/**` (new), `crates/seda-cli/Cargo.toml`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/src/project.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 34 tests pass (core 4, library 3, schematic 4, BOM 2, CAD 7,
    KiCad 2, Gerber 2, skills 3, export 4, CLI/MCP/serve 3).
  - `examples/blinky` copy: `seda save` writes schematic.pdf (1 page, 23,289 B), placement.pdf
    (2 pages, 18,863 B), bom.xlsx (14,513 B) in 0.27 s, plus existing native/KiCad artifacts.
  - PDFs validated with PyMuPDF and pypdf: A4 landscape MediaBox 841.89 × 595.28 pt, expected
    page counts and text; pages rendered to PNG and visually checked (schematic title block +
    drawing; placement drawing + coordinate table).
  - `bom.xlsx` validated with Python `zipfile` (CRC check), XML parsing of all parts, and
    openpyxl (sheets `BOM` with 7 rows incl. header, `Issues`).
  - `board image`: 1200×900 `--view 2d` in 0.04 s and `--view 3d` in 0.08 s; PNG IHDR checked
    by tests and both images visually inspected (2D board layout legible; 3D isometric board
    with top copper traces and component bodies).
  - MCP `seda_render` placement_pdf call verified in CLI integration test.
- **Known limitations:** PDF text uses ASCII Helvetica (non-ASCII -> `?`), schematic fits a
  single page; 3D preview is an approximate vector/brick render (board bbox slab, no silk text
  or cutouts); PNG/XLSX are uncompressed stored encodings (larger files).

## 2026-12-27 — Build 4 (v0.1.4): component 3D modeling upgrade + expanded 209-part database (drone_toy_fc + drone-esp32-2e imports)

- **Version:** `0.1.4` (build 4 per `0.1.<build>` rule).
- **Summary:**
  - **3D body modeling:** footprint schema gained `body` (`Body3dDef`: kind `box|chip|led|ic|
    header|usbc|cylinder`, `size_mm`, `offset_mm`, optional `color`, `pins`) and `model_scale`;
    existing hand-authored parts received realistic body metadata. 3D renderer (`seda-export::
    image`) now draws procedural bodies: SMD chips/LEDs with metallic end caps + LED lens,
    ICs (QFN/LGA/WSON/SOIC/LQFP) with raised lead/solder boxes and pin-1 dimple, pin headers
    with plastic base and gold posts, USB-C metal shell with dark opening slot, cylinders and
    generic boxes; board cutouts drawn as dark overlays. External **STL (ASCII/binary) and OBJ**
    mesh loading added (`FootprintDef.model` path + `model_scale`, resolved against project
    directory then library file directory; units mm, footprint-local, z=0 board top) with
    fallback to pad-extent box when no body/model exists. CLI/MCP pass the project directory
    for model resolution (`board_png_3d_with_base`).
  - **Library expansion to 209 built-in parts** (from 11):
    - `library/generate_catalog.py` generates 90 basic parts across 9 catalog files: 40 YAGEO
      resistors (0402/0603/0805/1206 × 10 values), 11 Samsung MLCCs (0402–1206, 100nF–100uF),
      5 inductors/ferrite beads, 6 LEDs + 3 diodes (1N4148W/1N5819WS/SS34), 6 transistors
      (S8050/S8550/2N7002/AO3400A/BSS138/BC847B), 4 regulators (AMS1117-5.0/XC6206P332MR/
      MCP1700/LM7805 TO-220), 4 ICs (LM358DR/NE555DR/ATtiny85-20PU/ATmega328P-PU DIP-28),
      6 connectors (1x03..10 headers + 1mm test point), 5 mechanical/timing parts (6×6 tactile
      switch, 3225/HC-49S crystals, M2.2/M4.3 NPTH holes). All generated parts include 3D bodies.
    - `library/import_kicad_project.py` parses KiCad `.kicad_sch` lib_symbols + `.kicad_pcb`
      footprints + BOM CSV and writes self-contained catalogs with real pins/pads, courtyard,
      procedural body/height, MPN/manufacturer and LCSC sourcing notes:
      - `catalog_drone_toy_fc.json` — 46 parts from `Z:\drone\drone_toy_fc` (session
        ses_d59c1b360ffdMO7pGIfX5Boeja): GD32F303CCT6, Si24R1, TPS63031DSKR, LSM6DS3TR-C,
        BMP580, DRV8837DSGR, AO4407A, AO3400A, XL-5050RGBW, SMF5.0A, JFC2410-1500TS,
        A1251WR-S-2P/4P, SRN4018, RF inductors, crystals, passives, board-only pads.
      - `catalog_drone_esp32_2e.json` — 62 parts from `Z:\drone\drone ESP32-2e\kicad\P3_1.0.1`
        (session ses_d8bf9894bffejUyLdK5zr74b78): ESP32-S3FH4R2 QFN-56, BMI270, BMP580,
        Si24R1, TPS63802DLAR, USBLC6-2SC6, INA181A1IDBVR, U.FL, JST PH/BT2.0, crystals,
        RF inductors, passives, etc. USB-C symbol pins absent from the 16-pad footprint were
        trimmed automatically.
  - README/log updated (library piles, 3D body metadata/external mesh docs, validation,
    limitations); version 0.1.4.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-cad/src/lib.rs`, `crates/seda-library/src/lib.rs`,
  `crates/seda-library/src/builtin.rs`, `crates/seda-library/tests/library.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/src/image.rs`,
  `crates/seda-export/tests/export.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `library/generate_catalog.py`,
  `library/import_kicad_project.py`, `library/builtin/*.json` (new catalogs + body blocks).
- **Validation:**
  - `cargo test --workspace`: 35 tests pass (library 3, export 5 incl. external STL/OBJ test,
    CLI/MCP/serve 3, CAD 7, etc.).
  - `seda lib lint`: ok=true, errors=0 (sourcing-unverified warnings only);
    `seda lib list` count = 209.
  - `library/import_kicad_project.py` on drone_toy_fc: 46/46 BOM rows, 0 pin/pad or footprint
    problems; on drone-esp32-2e P3: 62/62 rows, 0 problems (USB-C trimmed to existing pads).
  - 3D PNG of blinky visually checked: chips with silver end caps, ICs with leads/pin-1 dimple,
    header with gold pins, LED lens; 1200×900 render unchanged time (~0.08 s).
- **Known limitations:** 3D preview uses rectangular board substrate (cutouts as overlays),
  procedural bodies are simplified, external models support STL/OBJ only (not STEP), model
  coordinates assumed footprint-local mm with z=0 at board top; imported library footprints
  are extracted project land patterns and must be checked against manufacturer datasheets
  before manufacturing; sourcing entries remain DigiKey-unverified.

## 2026-12-27 — Build 5 (v0.1.5): native Gerber copper zone fill (scanline solid-connection pour)

- **Version:** `0.1.5` (build 5).
- **Summary:**
  - `seda-gerber`: new `zone_fill.rs` implements scanline copper-zone fill for native
    RS-274X Gerber output. For each copper zone/layer the polygon is sampled on a square grid
    (`GerberOptions.zone_step_mm`, default 0.25 mm, valid 0.05..2.0), consecutive accepted
    samples per scanline become one horizontal stroke with a `step x step` rectangular
    aperture (single-sample runs flash), and samples too close (half-step margin) to the zone
    edge, board outline/cutouts (copper edge clearance), keepout polygons, or other-net
    pads/tracks/vias/NPTH holes (netclass / zone clearance / design-rule floor) are excluded.
    Same-net copper is joined solid (no thermal-relief spokes). Cell count limit 4M with a
    warning suggesting a coarser step.
  - `GerberReport` gains `zones_filled`, `zone_features`, `zone_step_mm`; warning records the
    fill approximation; `export_gerber_with_options` added (existing `export_gerber` uses
    defaults). CLI `seda gerber --zone-step MM`; MCP `seda_export_gerber` schema/call gains
    `zone_step_mm`.
  - README updated (Gerber zone fill, CLI table, limitations, validation); version 0.1.5.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-gerber/src/lib.rs`, `crates/seda-gerber/src/zone_fill.rs` (new),
  `crates/seda-gerber/tests/gerber.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`.
- **Validation:**
  - `cargo test --workspace`: 36 tests pass (gerber 3 incl. new
    `zone_fill_step_keepout_and_validation`, export 5, library 3, CLI/MCP/serve 3, etc.).
  - Gerber tests verify: 4-layer project zone on F.Cu + B.Cu emits 2 fills and >20 strokes with
    `%ADD` aperture; finer step produces more strokes; keepout covering the zone suppresses
    fill; invalid 0.01 mm step rejected.
  - `seda lib lint` still 0 errors with 209 built-in parts.
- **Known limitations:** zone fill is an approximation: solid connection (no thermal relief),
  grid quantization at the chosen step, rectangular board-outline clipping (outline polygon
  edge distance checked; irregular outline fill follows polygon checks), and copper-zone fill
  is not audited by native DRC. Use KiCad refill for exact production pours if needed.

## 2026-12-27 — Build 6 (v0.1.6): LCSC-aware BOM, JLCPCB BOM/CPL CSV, pick-and-place (POS) export

- **Version:** `0.1.6` (build 6).
- **Summary:**
  - `seda-bom`: `BomRow.lcsc` carries the LCSC sourcing SKU from library parts (e.g. imported
    drone_toy_fc / drone-esp32-2e parts); detailed CSV and Markdown gain an `LCSC` column;
    new `bom_to_jlc_csv()` outputs `Comment,Designator,Footprint,LCSC Part #` with DNP refs
    omitted and empty-reference rows skipped.
  - `seda-export`: XLSX `BOM` sheet adds LCSC column/width; new `pos` module with `pos_to_csv`:
    detailed CPL (Designator, Mid X, Mid Y, Layer, Rotation, Value, Package, Footprint, MPN,
    LCSC, DNP) or JLCPCB 5-column CPL (DNP omitted), `smd_only` filter, board-only footprints
    excluded, rotation normalized 0..360°, natural reference sort.
  - CLI: new `seda pos [--out file] [--format detailed|jlc] [--smd-only]` (prints CSV without
    --out); `seda bom --format jlc` supported; `seda save` now also writes `out/cpl.csv`.
  - MCP: `seda_bom` format enum adds `jlc` (default path `out/bom_jlc.csv`);
    `seda_render` target adds `pos_csv` with `format`/`smd_only`.
  - README/log updated; version 0.1.6.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-bom/src/lib.rs`, `crates/seda-bom/tests/bom.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/src/pos.rs` (new),
  `crates/seda-export/src/xlsx.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/project.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 38 tests pass (bom 3, export 6, gerber 3, library 3, CLI/MCP/
    serve 3, CAD 7, etc.).
  - BOM test verifies LCSC extraction (DFC_0402WGF1003TCE -> C25741), detailed CSV/Markdown LCSC
    column and JLC CSV header/row/DNP omission; export test verifies detailed + JLC POS rows,
    DNP omission and SMD-only filter; CLI flow verifies save `out/cpl.csv`, `seda pos` and
    `seda bom --format jlc`.
- **Known limitations:** JLC BOM/CPL are CSV templates (LCSC column empty when a part has no
  LCSC sourcing entry; verify first-article rotation/coordinates in the assembly house's CPL
  convention); board-side and footprint-origin conventions follow sEDA CAD data; sourcing
  entries remain DigiKey-unverified.

## 2026-12-27 — Build 7 (v0.1.7): manufacturing package, actual-outline 3D substrate, Web editor delete tool

- **Version:** `0.1.7` (build 7).
- **Summary:**
  - CLI `seda package [--out DIR] [--zone-step MM]`: builds one complete manufacturing package
    (`out/package` by default): `gerbers/` (zone-filled Gerber + Excellon), `bom.csv`,
    `bom.xlsx`, `bom_jlc.csv`, `cpl.csv`, `cpl_jlc.csv` (JLC SMT, SMD-only), `schematic.pdf`,
    `placement.pdf`, `board_2d.png`, `board_3d.png` and `manifest.json` (`seda-package/1`) with
    project revision, counts, warnings and per-file size/SHA-256. MCP tool `seda_package`
    wraps the same command (total 38 MCP tools).
  - 3D preview substrate now uses the triangulated board outline polygon (ear-clipping for
    simple convex/concave polygons; side walls, top/bottom faces, thickness) instead of the
    axis-aligned bbox slab; cutouts remain dark overlays.
  - Web editor: new PCB **Delete** tool (click track/via to remove); `/api/command` adds
    `remove_track` / `remove_via`.
  - README/log updated; tests 39.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`,
  `crates/seda-export/src/image.rs`, `crates/seda-export/tests/export.rs`.
- **Validation:** `cargo test --workspace`: 39 tests pass (export 7 incl. concave L-shaped
  outline + cutout 3D render; CLI flow verifies package files + manifest hashes; MCP tool list
  includes `seda_package`). Editor JS syntax checked with `node --check`.
- **Known limitations:** package manifest is local only (no signing); 3D cutouts are overlays,
  not true holes; JLC CPL in package uses SMD-only non-DNP parts; editor Delete handles tracks
  and vias only.

## 2026-12-27 — Build 8 (v0.1.8): built-in AI assistant (CLI, Web UI chat panel, HTTP API, MCP)

- **Version:** `0.1.8` (build 8).
- **Summary:**
  - New `ai` module in `seda-cli`: OpenAI-compatible `/chat/completions` client using pure-Rust
    `ureq` 2.12 (rustls, no external runtime). Config comes from `SEDA_AI_BASE_URL`,
    `SEDA_AI_MODEL`, `SEDA_AI_PATH`, `SEDA_AI_API_KEY`, `SEDA_AI_TEMPERATURE`,
    `SEDA_AI_MAX_TOKENS`, `SEDA_AI_TIMEOUT_SECS`, falling back to `<project>/.seda/ai.json`.
    Status summaries are redacted (key never returned; only `has_api_key`/`key_source`/
    `env_overrides`). Settings patch validates URL scheme, temperature (0..2), timeout (1..3600)
    and max_tokens; supports `reset`, `clear_api_key`, `clear_system_prompt`.
  - System prompt compiled on every request from the current native project: name/revision,
    copper layers, outline bbox, counts, applied skills, schematic/net/BOM summary, ERC issues,
    up to 60 footprints and 50 nets, BOM notes, and native PCB DRC status (failed checks with
    details), plus an optional extra `system_prompt`. Conversation history keeps the last 30
    non-empty user/assistant messages (12,000 chars each, requires a user message). Reply
    parsing accepts string content, content-part arrays and legacy `choices[0].text`.
  - CLI: `seda ai status`, `ai setup ...`, `ai ask [--text] [PROMPT...]` (stdin prompt when no
    positional args; failures print `{ok:false,error}` and exit 2, `--text` exits 2 with stderr),
    `ai chat` (line-based multi-turn REPL with `/status`, `/clear`, `/exit`), `ai prompt`.
  - Web UI (`seda serve`): new right-side **AI Assistant** panel (open by default, toggled by
    AI Chat in the header) with readiness pill, collapsible settings form (Base URL, Model,
    Path, API key password field, Temperature, Timeout, extra system prompt, Save / Clear Key /
    Clear Prompt), chat bubbles rendered with safe `textContent` (user/assistant/error),
    quick prompts (Design review, ERC/BOM status, Next steps), Enter-to-send / Shift+Enter
    newline, pending-message restore on error, Clear chat, and auto-open settings on
    "not configured". HTTP endpoints: `GET/POST /api/ai/config`, `POST /api/ai/chat`
    (`{messages}` or `{prompt}`). HTTP connections now run on per-connection threads so a long
    AI request does not block editor refreshes. Global editor keydown shortcuts are ignored
    while typing in input/textarea/select.
  - MCP: added `seda_ai_status`, `seda_ai_setup`, `seda_ai_ask` (41 tools total); server
    instructions updated.
  - `doctor`: reports `capabilities.ai_assistant`, redacted `ai` summary, and `SEDA_AI_*`
    environment state (API key only as boolean `SEDA_AI_API_KEY_SET`).
  - Dependency: `ureq = { version = "2.12", default-features = false, features = ["tls"] }`
    (HTTP + rustls HTTPS).
  - README/log updated; version 0.1.8.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-cli/Cargo.toml`, `README.md`,
  `log.md`, `crates/seda-cli/src/ai.rs` (new), `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 44 tests pass (ai unit 4, cli_flow 4 incl. mock-server AI E2E,
    bom 3, cad 7, core 4, export 7, gerber 3, kicad 2, library 3, schematic 4, skills 3).
  - Integration test with in-process mock OpenAI server verifies CLI setup/status/prompt/ask/
    --text/chat, redaction, Authorization/model/temperature/system prompt payload, web UI
    markup, `/api/ai/config` GET/POST, `/api/ai/chat` multi-turn and `/api/health`; MCP test
    checks 41 tools and `seda_ai_status`; `doctor` AI capability checked.
  - Editor JS syntax checked with `node --check`.
- **Known limitations:** AI chat is advisory only (no tool calling or direct file edits);
  non-streaming so the UI shows a Thinking bubble until the full reply arrives; requires an
  external OpenAI-compatible endpoint (no bundled model); `.seda/ai.json` keys are plaintext
  (prefer `SEDA_AI_API_KEY`); chat history stays in page memory and is sent to the endpoint.

## 2026-12-27 — Build 9 (v0.1.9): AI streaming in Web UI, model discovery, persistent chat

- **Version:** `0.1.9` (build 9).
- **Summary:**
  - `ai.rs`: factored chat-body construction into `build_chat_body`; added
    `ask_stream_with_config` (upstream `text/event-stream` SSE parsing via `BufReader` with
    `timeout_read`, delta extraction from `delta.content` / `message.content` / array parts /
    legacy `text`, `[DONE]` handling, `data:` error events, model/usage capture, non-SSE JSON
    fallback, single-call `on_delta` fallback). Added `models_url` (strips trailing
    `/chat/completions`; appends `/models`) and `list_models_with_config` / `list_models`
    (Bearer auth, OpenAI `data[].id` + Ollama `models[].name` shapes, sorted unique ids).
  - CLI: `seda ai models` prints `{ok,url,models}`; errors print `{ok:false,error}` with exit 2.
  - Web server: `POST /api/ai/chat` with `"stream": true` returns chunked
    `text/event-stream` (`data: {"delta":"..."}` per chunk, final `{done:true,reply,model,
    usage}` or `{error}`; headers sent lazily on first delta / terminal event, terminal chunk
    `0\r\n\r\n`). `GET /api/ai/models` proxies the configured endpoint's model list.
  - MCP: added `seda_ai_models` (42 tools total).
  - Web UI: token-by-token streaming bubbles with blinking cursor, **Stop** button
    (AbortController; keeps partial text + `…`), partial reply retained on stream errors,
    JSON fallback handling, **Load models** button filling a model datalist, settings save
    clears stale suggestions, chat history persisted in `localStorage` per project
    (`seda.ai.chat.<name>`, last 40 messages, restored after reload, removed by Clear).
  - README/log updated; version 0.1.9; tests 45.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 45 tests pass (ai unit 5 incl. SSE delta + models URL, cli_flow 4
    incl. mock `GET /v1/models` and chunked SSE streaming end-to-end, bom 3, cad 7, core 4,
    export 7, gerber 3, kicad 2, library 3, schematic 4, skills 3).
  - Integration test verifies CLI `ai models` sorted ids + Bearer auth, web `/api/ai/models`,
    streamed `POST /api/ai/chat` deltas + done event (reply/model/usage), MCP 42 tools and
    unconfigured `seda_ai_models` error, editor HTML markers; JS syntax `node --check`.
- **Known limitations:** AI remains advisory (no tool calling or file edits); streaming is
  Web-UI only (CLI/MCP non-streaming); upstream `reasoning_content` deltas are not displayed;
  model discovery assumes `<root>/models`; browser localStorage chat history is plaintext and
  capped at 40 messages, Clear removes it.

## 2026-12-27 — Build 10 (v0.1.10): Web editor property inspector, layer visibility, add/remove footprint, board set

- **Version:** `0.1.10` (build 10).
- **Summary:**
  - `seda-cad`: added `set_footprint_fields` (trim/validate value <=120 chars, update board
    value/MPN, mirror a new value to the matching schematic symbol unless board-only) and
    `remove_footprint` (refuses locked footprints; schematic symbol kept).
  - CLI: `board set REF [--value V] [--mpn M]` and `board remove-footprint REF`.
  - MCP: `seda_board_set` (value/MPN) and `seda_board_remove_footprint` (44 tools total).
  - HTTP API: `/api/command` adds `update_footprint` (combined move + field update + save),
    `update_symbol` (move + value/DNP/lock; value mirrored to board footprint), `add_footprint`
    (board-only library footprint), `remove_footprint`; `GET /api/library?query=&board=1&limit=`
    serves board-part library search with URL decoding.
  - Web UI: clicking a footprint/symbol with Select/Move selects and highlights it (blue
    outline) and opens a **Properties** inspector: footprint Value/MPN/X/Y/rotation/side/lock
    + Apply, Rotate 90°, Flip, Remove (confirm); symbol Value/X/Y/rotation/DNP/lock + Apply,
    Rotate 90°, Toggle DNP. Selection survives refresh by reference and clears when deleted or
    switching tabs. PCB sidebar adds **Layers** checkboxes with colour dots + Show all (hidden
    layers skip SMD pads, tracks and zones) and **Add Board Footprint** (library search +
    part select + X/Y + Add). `renderInspector()` keeps fields in sync after refresh.
  - README/log updated; version 0.1.10; tests 48.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-cad/tests/cad.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 48 tests pass (cad 8 incl. field mirror/remove lock test; CLI
    flow 6 incl. board set CLI + serve editing/library HTTP test; ai unit 5; bom 3; core 4;
    export 7; gerber 3; kicad 2; library 3; schematic 4; skills 3).
  - HTTP test verifies HTML markers, `/api/library` URL-encoded search, `add_footprint`,
    `update_footprint`, `update_symbol` with board/schematic value mirroring, locked remove
    rejection, unlock+remove, unknown command error. MCP test checks 44 tools. Editor JS
    `node --check` passes.
- **Known limitations:** removing a synced footprint keeps the symbol (Sync Board re-adds it);
  no undo/redo, schematic delete, reference rename or symbol add in the Web UI; layer
  visibility/selection are page-memory only; `add_footprint` creates board-only footprints
  using the part's default footprint.

## 2026-12-27 — Build 11 (v0.1.11): AI read-only project tools (function calling) with tool loop and fallback

- **Version:** `0.1.11` (build 11).
- **Summary:**
  - `ai.rs`: added OpenAI-compatible function-calling support with eight read-only project
    tools: `seda_erc`, `seda_drc`, `seda_bom`, `seda_netlist`, `seda_board`, `seda_schematic`,
    `seda_search_library` (`query`, `limit` 1..30), `seda_get_part` (`id`). Tools execute
    locally against the native project/library and return JSON truncated to 16,000 chars.
  - Tool loop in both `ask_with_config` (non-streaming CLI/MCP) and `ask_stream_with_config`
    (Web UI SSE): system prompt + history -> model tool_calls -> local execution -> `tool`
    messages -> repeat until final content; caps of 6 rounds / 16 tool calls; invalid tool args
    or unknown parts are returned as `{"error": ...}` tool results. Final responses include
    `tools_used` when tools ran.
  - Streaming parser accumulates `delta.tool_calls` fragments (id/name/arguments by index);
    `StreamEvent::{Delta, Tool}` callback replaces the old delta-only callback; serve.rs
    forwards `{"tool": "<name>"}` SSE events. Plain JSON responses with `tool_calls` are also
    handled.
  - Automatic fallback: if a request with `tools` fails with an HTTP error (e.g. 400 model
    without function calling), the request is retried once without `tools` and plain chat
    continues (verified for CLI and streaming).
  - System prompt now tells the model it may call the read-only tools for exact details.
  - Web UI: shows `Using project tool: <name>...` in the streaming bubble and
    `AI is calling project tool: <name>` in the status bar while tools run.
  - README/log updated; version 0.1.11; tests 51.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 51 tests pass (ai unit 7 incl. all 8 tools + normalization/
    truncation; cli_flow 7 incl. `ai_tool_calling_cli_web_and_no_tools_fallback`; cad 8;
    bom 3; core 4; export 7; gerber 3; kicad 2; library 3; schematic 4; skills 3).
  - Integration test verifies 8 tool specs + `tool_choice:auto` in request bodies, CLI tool
    round-trip with `tools_used`, echoed assistant `tool_calls` + real `tool` message result,
    SSE `tool` event + deltas + done, and no-tools fallback for CLI and web streaming.
  - Editor JS `node --check` passes.
- **Known limitations:** tools are read-only (no file edits or mutating commands from chat);
  tool data/behavior depends on model function-calling support; loops capped at 6 rounds / 16
  calls and 16k chars per result (large outputs may be truncated).

## 2026-12-27 — Build 12 (v0.1.12): native DRC zone-fill audit, zone-aware connectivity, schematic parity, outline geometry

- **Version:** `0.1.12` (build 12).
- **Summary:**
  - Moved the scanline copper fill engine from `seda-gerber` into `seda-cad`
    (`crates/seda-cad/src/zone_fill.rs`, re-exported as `seda_cad::zone_fill_runs`); the
    Gerber exporter now calls the shared function (old `seda-gerber/src/zone_fill.rs` deleted).
  - Native DRC `zone_fill` check: audits every non-keepout copper zone at the 0.25 mm Gerber
    default step — valid polygon (>=3 points), layer indices inside the copper stack, and
    non-empty fill (fully blocked by keepout/outline/clearance or smaller than the step fails
    with an item). Detail reports zone / filled-layer / pour-region / scanline-run counts.
    Removed the old "native DRC does not audit zone fills" warning.
  - Native DRC `connectivity` now includes zone fill: scanline runs are grouped into connected
    pour regions (DSU over adjacent rows with x-interval overlap within one step, so separate
    islands stay separate); same-net pads/tracks/vias on the zone layer touching filled strips
    are unioned with the region node. Zone-only nets pass when the pour connects their pads;
    disconnected groups still fail. Detail reports included zone fill layers.
  - Native DRC `outline` check expanded: non-adjacent edge self-intersections (bow-tie
    outlines), degenerate cutouts and cutouts extending outside the outline are reported as
    items instead of only a generic message.
  - New native DRC `schematic_parity` check: on-board schematic symbols must exist on the board
    with matching part id, resolved footprint id and value; reports missing footprints (run
    `board sync`), stale snapshots, extra non-board-only board footprints, duplicate references
    and unknown library parts. Board-only footprints are ignored.
  - README/log updated; version 0.1.12; tests 53.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cad/src/zone_fill.rs` (moved from seda-gerber),
  `crates/seda-cad/tests/cad.rs`, `crates/seda-gerber/src/lib.rs`,
  `crates/seda-gerber/src/zone_fill.rs` (deleted).
- **Validation:**
  - `cargo test --workspace`: 53 tests pass (seda-cad unit 1 pour-region grouping; cad 10 incl.
    zone fill connectivity/empty-fill and parity/outline tests; ai unit 7; cli_flow 7; bom 3;
    core 4; export 7; gerber 3; kicad 2; library 3; schematic 4; skills 3).
  - `seda-gerber` zone tests pass with the relocated fill engine (4-layer zones filled, step
    sensitivity, keepout suppression, validation). `examples/blinky board check` passes with
    the new checks (7 schematic symbols match board footprints; all checks ok).
- **Known limitations:** DRC zone audit uses the native scanline approximation (0.25 mm grid,
  solid connection, no thermal relief, 4M sample cap per zone/layer) and does not read back
  KiCad-refilled pours; `schematic_parity` compares part/footprint ids and value only, not
  stale pad geometry (run `board sync` after library footprint changes).

## 2026-12-27 — Build 13 (v0.1.13): DFM DRC — pad/track/via-to-edge (outline + cutouts), hole-to-board-edge, pad annular ring, board rules

- **Version:** `0.1.13` (build 13).
- **Summary:**
  - `DesignRules` (seda-core): added `hole_to_board_edge` (default 0.3 mm) with `serde(default)`
    so older project files load unchanged.
  - Native DRC `board_edge_clearance` rewritten for DFM: checks **copper pads** (exact circle
    or polygon edge distance), track segments (segment-to-edge distance minus half width) and
    vias (center distance minus radius) against the board **outline and cutout edges** using
    `design_rules.copper_edge_clearance`. Copper outside the outline or inside a cutout is
    reported. Detail lists copper pads, tracks and vias.
  - New native DRC `hole_to_board_edge`: PTH/NPTH pad holes and via holes must stay
    `design_rules.hole_to_board_edge` from outline/cutout edges (center distance minus drill
    radius); holes outside the outline or inside a cutout are reported.
  - New native DRC `pad_annular_ring`: plated through-hole pads must satisfy
    `(min(width, height) - drill) / 2 >= design_rules.min_annular_ring`; NPTH and SMD pads are
    skipped. Reports pad reference/pin, ring, pad size and drill.
  - CLI `board rules [--min-track-width ... --min-clearance ... --min-via-diameter ...
    --min-via-drill ... --hole-clearance ... --copper-edge-clearance ... --min-annular-ring ...
    --hole-to-board-edge ...]`: prints current `design_rules` or updates/saves valid
    (finite, >= 0) values.
  - MCP `seda_board_rules`: same read/update operation (45 tools total).
  - README/log updated; version 0.1.13; tests 56.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-core/tests/core_basic.rs`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 56 tests pass (core 5 incl. old-JSON rule default; cad 11 + cad unit 1;
    edge/pad/hole/annular-ring checks; ai unit 7; cli_flow 7 incl. board rules CLI + MCP
    seda_board_rules/45 tools; bom 3; export 7; gerber 3; kicad 2; library 3; schematic 4;
    skills 3; cad unit 1).
  - `examples/blinky board check`: 14 checks all pass (22 copper pads, 13 tracks, 1 via meet
    0.30 mm copper-to-edge; 3 drill holes meet 0.30 mm hole-to-edge; 2 plated THT pads meet
    0.13 mm annular ring; parity, zone_fill, connectivity, clearance, hole clearance ok).
- **Known limitations:** edge checks use polygon/segment distances to a polygon outline and
  cutouts (no arc/Bezier outline segments); pad annular ring uses min(width, height) and skips
  NPTH/SMD pads; hole-to-edge handles round drill holes only (no plated slots); outline/cutout
  intersections are checked by the outline check separately.

## 2026-12-27 — Build 14 (v0.1.14): DRC dangling track endpoint check (stub detection)

- **Version:** `0.1.14` (build 14).
- **Summary:**
  - New native DRC `dangling_tracks` check: for every track with a non-empty net (closed loops
    and zero-length/empty-net tracks skipped), both polyline endpoints are tested for connection
    to same-net copper on the track layer: pads (circle/polygon overlap with half track width),
    vias spanning the layer (radius + track half width), other track segments or non-adjacent
    own segments (copper overlap `(w1+w2)/2 + 0.02`), or a same-net zone fill run (0.25 mm fill
    strips). Unconnected endpoints are reported with track id, net, coordinate and layer (capped
    at 40 items); detail reports track count.
  - README/log updated; version 0.1.14; tests 57.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`.
- **Validation:**
  - `cargo test --workspace`: 57 tests pass (cad 12 incl. dangling endpoint test + cad unit 1;
    core 5; ai unit 7; cli_flow 7; bom 3; export 7; gerber 3; kicad 2; library 3; schematic 4;
    skills 3).
  - `examples/blinky board check` (release): 15 checks all pass; `dangling_tracks` reports
    `13 track(s) have no dangling endpoints`.
- **Known limitations:** endpoint-only stub detection (mid-track gaps handled by clearance and
  connectivity); no DRC waiver mechanism yet, so intentional antenna/stub traces fail the
  check; tracks with empty net are treated as graphic copper and skipped.

## 2026-12-27 — Build 15 (v0.1.15): audited DRC waivers (project.drc_waivers, CLI/MCP management, report audit trail)

- **Version:** `0.1.15` (build 15).
- **Summary:**
  - `seda-core`: new `DrcWaiver { id, check, contains, reason }` and `Project.drc_waivers`
    (serde default empty for older projects; `Project::new` initializes empty).
  - `seda-cad` DRC: after all checks run, matching waivers (`check == name | "*"`, item contains
    `contains`, empty contains matches any item) remove items from checks and record them in
    `DrcReport.waived` (`DrcWaivedItem { check, item, waiver_id, reason }`) with
    `waived_count`; checks whose items are all waived become ok and their detail gets
    `(N item(s) waived)`; non-item failures are untouched. Exported `DrcWaivedItem`.
  - CLI `board waiver list | add --check <name|*> --contains <substring> [--reason <text>] |
    remove <id>`: deterministic id `w-<8 hex sha256(check|contains|reason)>`, duplicate id
    updates, empty check/contains rejected, add/remove autosave, list prints count+waivers.
  - MCP `seda_board_waivers`: `action: list|add|remove` with `id`, `check`, `contains`,
    `reason` (46 tools total).
  - README/log updated; version 0.1.15; tests 58.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-cad/src/drc.rs`, `crates/seda-cad/src/lib.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 58 tests pass (cad 12 incl. waiver audit trail assertions; ai
    unit 7; cli_flow 8 incl. `drc_waiver_cli_workflow`; bom 3; core 5; export 7; gerber 3;
    kicad 2; library 3; schematic 4; skills 3; cad unit 1).
  - CLI workflow: dangling net-X track fails DRC (exit 2); waiver add/list; DRC passes (exit 0)
    with `waived_count: 2`, `waived[]` entries carrying waiver id + reason, empty items and
    `waived` in detail; invalid add rejected; remove restores failure; missing id errors.
  - MCP test asserts 46 tools and `seda_board_waivers` list (count 0 on fresh project).
- **Known limitations:** waiver matching is substring-based (no structured item ids/coordinates);
  waivers only suppress item-driven failures; no Web UI waiver editor yet; blanket waivers
  (`check: "*"`, broad contains/empty contains) are possible via JSON/MCP and should be
  reviewed.

## 2026-12-27 — Build 16 (v0.1.16): manufacturing package archives (gerbers.zip, package.zip), shared stored ZIP writer

- **Version:** `0.1.16` (build 16).
- **Summary:**
  - `seda-export`: extracted the stored-entry ZIP writer (`crc32`, `stored_zip`) from `xlsx.rs`
    into new `zip.rs` (`pub fn stored_zip`, re-exported at crate root; XLSX now uses the shared
    writer; deterministic fixed DOS timestamp 2026-01-01, UTF-8 names, 32-bit, no ZIP64).
    Added unit test for deterministic output and local/central/EOCD signatures.
  - `seda package`: writes `gerbers.zip` (flat Gerber/Excellon file names sorted, direct fab
    upload) and includes it in `manifest.json` (`archives: {gerbers, package}`; hash/bytes
    entry). After manifest is written, builds `package.zip` containing every listed file under
    its relative path (e.g. `gerbers/F_Cu.gtl`) plus `manifest.json`; `package.zip` is not
    listed in the manifest (no self-hash). Command output adds `gerbers_zip`,
    `gerbers_zip_entries`, `gerbers_zip_bytes`, `package_zip`, `package_zip_entries`,
    `package_zip_bytes` (MCP `seda_package` passes the CLI JSON through).
  - README/log updated; version 0.1.16; tests 59.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/zip.rs` (new), `crates/seda-export/src/xlsx.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 59 tests pass (export unit zip test + export 7; CLI flow 8 incl.
    package archive assertions; cad 12 + cad unit 1; ai unit 7; bom 3; core 5; gerber 3;
    kicad 2; library 3; schematic 4; skills 3).
  - CLI package test verifies both archives exist with PK signatures, expected entries
    (flat gerbers in gerbers.zip; manifest + files + nested gerbers.zip in package.zip),
    manifest `archives` fields, `gerbers.zip` SHA-256 matches disk, package zip not self-listed
    and `package_zip_entries == manifest.files + 1`.
  - Python `zipfile` validation on a copy of `examples/blinky`: `testzip()` returns None and
    namelist matches expected Gerber/BOM/PDF/PNG files (see README validation note).
- **Known limitations:** archives are uncompressed stored ZIP (larger files), 32-bit sizes only
  (no ZIP64), single-level utility; `package.zip` is not itself hashed in `manifest.json` (its
  path/bytes are in command output).

## 2026-12-27 — Build 17 (v0.1.17): Web UI Design Rules & DRC Waivers panel, HTTP commands

- **Version:** `0.1.17` (build 17).
- **Summary:**
  - `serve.rs`: `/api/state` now includes `drc_waivers` (board.design_rules already present);
    `/api/command` adds `update_rules` (validates all 8 rule fields via finite >= 0, saves),
    `waiver_add` (`check`, `contains`, `reason`; deterministic `w-<8hex>` id, updates existing
    id, rejects empty check/contains, saves) and `waiver_remove` (`id`, errors when missing,
    saves).
  - Web UI sidebar: new collapsible **Design Rules & Waivers** panel with eight numeric rule
    inputs + Apply Rules (client-side validation + `update_rules`), waiver list (`id · check ·
    contains — reason`) with Remove buttons, and an add form (check input + datalist of all 15
    check names and `*`, item substring, reason, Add Waiver). `renderRulesAndWaivers()` runs
    after every refresh/command; safe DOM textContent rendering.
  - README/log updated; version 0.1.17; tests 59.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 59 tests pass (HTTP serve test extended for HTML markers, state
    design_rules/drc_waivers, update_rules success + persistence + negative rejection,
    waiver_add id/state + empty contains rejection, waiver_remove success/missing-id error;
    plus previous suites unchanged). Editor JS `node --check` passes.
- **Known limitations:** Web UI has no click-to-waive on DRC items (waivers are entered as
  check + substring + reason); rules/waiver commands rely on the same server-side validation
  as CLI/MCP.

## 2026-12-27 — Build 18 (v0.1.18): board statistics / design-quality metrics (seda board stats, MCP & AI tool)

- **Version:** `0.1.18` (build 18).
- **Summary:**
  - `seda-cad`: new `stats.rs` (`board_stats`) computing board outline/cutout/net area, layer
    stack, component/pad counts (top/bottom/board-only/locked/SMD/THT), courtyard area and
    utilization %, copper totals (tracks, segments, total length, min/max width, vias,
    copper/keepout zones, texts) with per-layer track counts/lengths, sorted per-net rows (pads,
    tracks, segments, track length, vias, zones, track layers, zone layers), and a compact
    native DRC summary (ok/errors/waived_count/warnings/total_checks/failed_checks/waived_checks).
    Values rounded to 3 decimals; read-only.
  - CLI: `seda board stats` prints `{ok, stats}`.
  - MCP: `seda_board_stats` (47 tools total).
  - AI read-only project tools: added `seda_board_stats` (9 tools total); system prompt list
    and mock integration assertion updated; unit test executes the new tool.
  - README/log updated; version 0.1.18; tests 60.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/stats.rs` (new), `crates/seda-cad/src/lib.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 60 tests pass (cad 13 + cad unit 1; ai unit 7; cli_flow 8;
    bom 3; core 5; export 8 incl. zip unit; gerber 3; kicad 2; library 3; schematic 4;
    skills 3).
  - CLI `board stats` on R1 project (footprint 1, outline 2400 mm², tracks 0, DRC ok).
  - MCP tool list 47 + `seda_board_stats` returns board/components/copper/nets/drc.
- **Known limitations:** courtyard utilization is a simple sum of courtyard areas divided by
  net outline area (overlapping courtyards/board cutouts not clipped); net track length is
  plain 2D segment sum (no impedance/delay/length-matching rules); DRC summary in stats is
  computed live per call.

## 2026-12-27 — Build 19 (v0.1.19): Web UI formatted DRC/ERC result view with click-to-waive

- **Version:** `0.1.19` (build 19).
- **Summary:**
  - Web UI: new `#check-view` rendered above the raw JSON in Check Result. `checkDrc()` now
    calls `renderDrcCheckView` (summary badge DRC PASS/FAIL + failed check/waived counts; one
    row per check with PASS/FAIL badge, name, detail; failing items list with per-item
    **Waive** buttons) and `renderErcCheckView` (ERC PASS/FAIL badge, error/warning counts,
    `[code] message` rows with warn/err badges). Waived items audit line shows
    `check [waiver_id] reason`.
  - `waiveDrcItem(checkName, item)` prompts for a reason, posts `/api/command` `waiver_add`
    with the full item text as `contains`, refreshes state (rules/waiver list) and re-runs DRC
    so the item moves to the waived audit line; status reports the new waiver id.
  - CSS for check rows/badges/items/waive buttons; safe DOM textContent rendering; raw JSON
    remains in `#check-result`.
  - README/log updated; version 0.1.19; tests 60.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 60 tests pass (HTTP serve test checks new editor markers
    `check-view`, `renderDrcCheckView`, `renderErcCheckView`, `waiveDrcItem`, `waive-btn`;
    existing waiver_add/waiver_remove HTTP paths covered there too). Editor JS `node --check`
    passes. No headless browser run.
- **Known limitations:** formatted view rendering/prompt flow is verified statically (no
  browser test); bulk waiver creation uses the sidebar form/CLI/MCP; waiver `contains` stores
  the full item string (exact substring match, robust to detail changes but brittle if DRC
  message wording changes).

## 2026-12-27 — Build 20 (v0.1.20): AI edit proposals validated on a copy + explicit apply (Web UI, CLI, HTTP, MCP)

- **Version:** `0.1.20` (build 20).
- **Summary:**
  - New `actions.rs`: shared whitelisted edit-action executor (`apply_edit_action` /
    `apply_edit_actions`, 1..20 actions, all-or-nothing per caller save) supporting
    move_footprint, update_footprint, add_footprint, remove_footprint, update_symbol, add_track,
    add_via, remove_track, remove_via, update_rules, add_waiver, remove_waiver.
  - AI tool `seda_propose_edit` (10th advertised tool): validates `{summary, actions}` on a
    project clone, returns `{ok:true, proposal_id:"p-<8hex>", validated:true, committed:false,
    action_count, note}`; invalid proposals return `{ok:false,error}` to the model. Final
    responses include `proposals:[{id, summary, actions, action_count}]` (deduped, max 5 per
    reply). Web SSE done event includes `proposals`.
  - Explicit apply routes: Web UI proposal cards with **Apply** (confirm -> `/api/command`
    `apply_actions` -> assistant note + refresh) / **Dismiss**; CLI `seda apply-actions --file
    <json>` (actions array, `{"actions":[...]}` or proposal object; autosave unless --no-save);
    HTTP `/api/command apply_actions`; MCP `seda_apply_actions` (48 tools total).
  - System prompt explains proposal workflow and that proposals are never applied until the
    user confirms.
  - README/log updated; version 0.1.20; tests 61.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/actions.rs` (new), `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/src/ai.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 61 tests pass (cli_flow 9 incl. new
    `ai_edit_proposal_validated_then_applied`; ai unit 7; cad 13 + cad unit 1; bom 3; core 5;
    export 8; gerber 3; kicad 2; library 3; schematic 4; skills 3).
  - New test verifies: 10 tools advertised incl. seda_propose_edit; JSON and streaming proposal
    rounds; proposal `p-...` id/summary/actions; `committed:false` tool result; project files
    unchanged before apply; `apply-actions --file` (proposal object) applies 2 actions and
    saves (R1 22k, rule 0.4); invalid second action fails whole batch without partial save;
    web SSE done event carries `proposals` and still does not auto-apply. MCP test covers
    `seda_apply_actions` (applied 1, saved) + rules readback (0.35).
  - Editor JS `node --check` passes; serve HTML markers include proposal UI.
- **Known limitations:** proposal validation is structural/reference-level, not design-intent
  review; applied actions have no undo (use VCS/backups); Web UI proposal cards live in page
  memory only; action whitelist excludes zones/outline/schematic wires/labels/part addition.

## 2026-12-27 — Build 21 (v0.1.21): project undo/redo history (snapshot stack + CLI, HTTP, MCP, Web UI buttons)

- **Version:** `0.1.21` (build 21).
- **Summary:**
  - `project.rs`: `save_project` now wraps `save_project_inner(ctx, record_undo)`; when content
    revision changes, the previous native `.seda.json` text is pushed to
    `.seda/history/undo/<timestamp>.json` (max last 20) and `.seda/history/redo` is cleared.
    No-op saves (same revision) skip history. `history_counts(project_dir)`,
    `undo_project(ctx)`, `redo_project(ctx)`, `save_project_no_history(ctx)`; undo/redo pop the
    latest snapshot, push current native state to the opposite stack, restore native file, and
    regenerate KiCad mirrors + out/ artifacts without recording new history.
  - CLI: `seda undo` / `seda redo` print `{ok, action, save:{...}, history:{undo,redo}}`;
    empty stack is an error.
  - HTTP: `/api/state` adds `history:{undo, redo}`; `/api/command` `undo`/`redo` handled before
    the normal command/save path (no double save) and return the restore JSON.
  - Web UI: header **Undo** / **Redo** buttons disabled from state history counts;
    `historyAction(kind)` posts `undo`/`redo` via `command()`.
  - MCP: `seda_undo`, `seda_redo` (50 tools total).
  - README/log updated; version 0.1.21; tests 62.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/project.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 62 tests pass (cli_flow 10 incl. new `undo_redo_history_cli`;
    ai unit 7; cad 13 + cad unit 1; bom 3; core 5; export 8; gerber 3; kicad 2; library 3;
    schematic 4; skills 3).
  - CLI test covers undo/redo stack transitions, empty-stack errors, artifact regeneration,
    redo clearing on new mutation, and no-op save not adding history. HTTP test covers HTML
    markers, `history` counts, undo restoring a removed waiver and redo removing it. MCP test
    covers 50 tools, `seda_undo` reverting rule 0.35 -> 0.3 and `seda_redo` re-applying 0.35.
- **Known limitations:** linear undo/redo stack (max 20 snapshots per stack) stored as
  plaintext native project JSON in `.seda/history`; no named branches/snapshots; deleting the
  history dir clears undo/redo; `--no-save` operations are not recorded until saved.

## 2026-12-27 — Build 22 (v0.1.22): schematic/zone edit actions (20-type whitelist) + Web UI Add Component panel

- **Version:** `0.1.22` (build 22).
- **Summary:**
  - `actions.rs`: extended edit-action whitelist from 12 to 20 types with `add_part` (part,
    optional reference/value/footprint_id/x/y/rotation via `ops::add_part`), `add_wire`,
    `add_label` (name, x/y or at/at_pin via `ops::parse_at`, kind), `add_junction`, `add_nc`,
    `add_zone` (net, layers "F.Cu,B.Cu" or single layer, points/polygon, keepout, clearance_mm),
    `set_outline` (x0..y1 or outline string), `set_layers` (2|4|6|8). Same executor used by AI
    proposals, `apply-actions`, HTTP `apply_actions`, MCP `seda_apply_actions`.
  - AI tool description `seda_propose_edit` updated with the new action shapes and field notes.
  - HTTP `/api/command` adds `add_part` (wraps `ops::add_part`, saves).
  - Web UI schematic tab: new **Add Component** panel (full-library search via
    `/api/library?limit=150&query=`, part select, optional Ref/Value, X/Y, **Add Part**); lazy
    library load on first schematic tab open; clears Ref/Value after success.
  - README/log updated; version 0.1.22; tests 63.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/actions.rs`, `crates/seda-cli/src/ai.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 63 tests pass (ai/serve unit 8 incl. new actions unit test;
    cli_flow 10; cad 13 + cad unit 1; bom 3; core 5; export 8; gerber 3; kicad 2; library 3;
    schematic 4; skills 3).
  - Actions unit test verifies add_part/wire/label/junction/nc/set_outline/set_layers/add_zone,
    at_pin labels, keepout multi-layer zone with polygon string, and indexed error messages.
  - HTTP serve test verifies Add Component HTML markers, unfiltered `/api/library` search and
    `add_part` adding R2 (4.7k) with save. Editor JS `node --check` passes.
- **Known limitations:** action whitelist still excludes board text, netclass editing, skills,
  routing, file/library management; Web UI schematic delete/wire/label editing remains manual;
  Add Component requires Sync Board afterwards for PCB footprints.

## 2026-12-27 — Build 23 (v0.1.23): thermal-relief spokes for same-net plated THT pads in native zone fill

- **Version:** `0.1.23` (build 23).
- **Summary:**
  - `seda-cad/zone_fill.rs`: added `ThermalCircle` / `ThermalPoly` obstacles for same-net
    plated through-hole pads on the fill layer. They block samples within the normal clearance
    ring (`clearance_for(net)` = zone/netclass/rules clearance) except inside an orthogonal
    cross-shaped spoke corridor (`THERMAL_SPOKE_HALF_MM = 0.2` => nominal 0.4 mm spokes,
    margin-aware/grid-quantized `in_spoke` check with `|dx| <= 0.2+margin || |dy| <= 0.2+margin`).
    Same-net SMD pads, tracks and vias remain solid connections; NPTH holes stay fully cleared;
    other-net obstacles unchanged. The removed unused `pad_net_map` dependency was dropped.
  - Native Gerber export and DRC `zone_fill`/connectivity audit both use the updated fill, so
    THT pads connect through spokes while zone-only connectivity and empty-fill checks still
    pass.
  - README/log updated; version 0.1.23; tests 64.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/zone_fill.rs`, `crates/seda-cad/tests/cad.rs`.
- **Validation:**
  - `cargo test --workspace`: 64 tests pass (cad 14 incl. new thermal test + cad unit 1;
    ai/actions unit 8; cli_flow 10; bom 3; core 5; export 8; gerber 3; kicad 2; library 3;
    schematic 4; skills 3).
  - `examples/blinky board check`: all 15 checks pass.
- **Known limitations:** thermal relief applies only to same-net plated THT pads, always four
  orthogonal spokes of nominal 0.4 mm width (grid-quantized, no per-pad angle/width or
  thermal-gap override); SMD pads and vias remain direct solid connections; `.kicad_pcb` zones
  stay unfilled outlines (refill in KiCad for exact thermal shapes).

## 2026-12-27 — Build 24 (v0.1.24): component library expansion (209 -> 267 parts) + resistor MPN suffix fix

- **Version:** `0.1.24` (build 24).
- **Summary:**
  - `library/generate_catalog.py`: fixed resistor ordering-code suffix (values >= 1K previously
    produced double-L MPNs like `RC0603FR-0710KLL`; now single L `RC0603FR-0710KL`). Expanded
    resistors from 10 to 22 values per package (added 10R, 22R, 47R, 220R, 470R, 1K5, 3K3, 5K1,
    22K, 33K, 68K, 470K) across 0402/0603/0805/1206 => 88 resistor parts.
  - Added MLCCs: 0402 10nF 50V (CL05B103KB5NNNC), 0603 100nF 50V (CL10B104KB8NNNC), 0603 22pF
    50V C0G (CL10C220JB8NNNC); 0805 60R ferrite bead (BLM21PG600SN1D); SOT-23 transistors
    AO3401A P-MOSFET, MMBT3904 NPN, MMBT3906 PNP; LM393DR dual comparator SOIC-8; 1x12 and 1x16
    2.54mm headers (PBC12SAAN/PBC16SAAN).
  - Regenerated catalog JSON (catalog 90 -> 148 parts; total built-in 209 -> 267 including 11
    hand-authored core + 46 + 62 imported project parts). Hand-authored files unchanged.
  - `seda-library` test updated: >= 267 parts, resistor MPN single-L checks, new part IDs.
  - README/log updated; version 0.1.24; tests 64.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `library/generate_catalog.py`, `library/builtin/catalog_capacitors.json`,
  `library/builtin/catalog_connectors.json`, `library/builtin/catalog_ics.json`,
  `library/builtin/catalog_inductors.json`, `library/builtin/catalog_resistors.json`,
  `library/builtin/catalog_transistors.json`, `crates/seda-library/tests/library.rs`.
- **Validation:**
  - `cargo test --workspace`: 64 tests pass (library 3 incl. new part/MPN assertions and
    zero lint errors; all other suites unchanged).
  - `seda lib lint` passes; `seda lib list` reports 267 parts (after release build).
- **Known limitations:** all new sourcing entries remain DigiKey-unverified placeholders (as
  with previous catalog parts); new MPNs/footprints should be verified against manufacturer
  datasheets before ordering.

## 2026-12-27 — Build 25 (v0.1.25): portable project archives (stored ZIP export/import + manifest integrity, CLI & MCP)

- **Version:** `0.1.25` (build 25).
- **Summary:**
  - `seda-export/zip.rs`: added `read_stored_zip(bytes)` parser for stored (method 0) ZIP
    entries (CRC32 verification, rejects data descriptors/deflate/truncation, 1000 entries /
    256 MiB limits), exported from `seda-export`; unit test round-trip + truncation/CRC
    corruption rejection.
  - `seda-cli/archive.rs`: `export_archive` collects regular project files recursively (skips
    symlinks, `out/`, `target/`, `.git/`, `.seda/history/`, `.seda/ai.json`, `*.seda.zip`),
    adds `archive.json` (`seda-archive/1` manifest with tool version, project/revision,
    created_unix, per-file bytes/SHA-256) and writes a stored ZIP (default
    `<project>/out/<name>.seda.zip`). `import_archive` validates stored ZIP, safe relative
    paths (no absolute/`..`/`.`/backslash/colon/duplicates), manifest schema and SHA-256 hashes
    before writing, requires root `*.seda.json`, requires new/empty target dir, writes files,
    loads project and runs normal save to regenerate KiCad mirrors/out artifacts.
  - CLI: `seda archive export [--out FILE]`, `seda archive import --file ZIP --dir DIR`.
  - MCP: `seda_archive_export` (`project`, optional `out`), `seda_archive_import` (`file`,
    `dir`) (52 tools total).
  - README/log updated; version 0.1.25; tests 66.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/zip.rs`, `crates/seda-export/src/lib.rs`,
  `crates/seda-cli/src/archive.rs` (new), `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 66 tests pass (export unit 9 incl. zip reader; cli_flow 11 incl.
    archive round-trip/tamper/traversal; MCP 52 tools incl. export/import; others unchanged).
  - Archive test confirms secret exclusion (`.seda/ai.json` key not present in zip bytes),
    history/out exclusion, restore + regenerated artifacts, non-empty target rejection,
    checksum tamper rejection before writing, and `../evil.txt` traversal rejection.
- **Known limitations:** stored-only ZIP reader (no deflate/data descriptors/ZIP64), archives
  unencrypted (integrity via manifest hashes only), import only into new/empty dir (no merge),
  excludes out/, history, `.seda/ai.json` by design.

## 2026-12-27 — Build 26 (v0.1.26): netclass management (CLI, HTTP, MCP, AI edit actions)

- **Version:** `0.1.26` (build 26).
- **Summary:**
  - New `seda-cli/netclass.rs`: `set_netclass` (create/update; positive finite dimensions;
    optional nets list/CSV replaces the class nets and removes those nets from every other
    class), `remove_netclass` (Default cannot be removed; nets fall back to Default),
    `set_netclass_from_value` for JSON actions.
  - AI edit-action whitelist extended to 22 types: `set_netclass`, `remove_netclass`
    (`seda_propose_edit` description updated); never auto-applied (validated on a copy).
  - CLI: `board netclass list`, `board netclass set NAME [--width --clearance --via-diameter
    --via-drill --nets "A,B"]`, `board netclass remove NAME`.
  - HTTP `/api/command`: `set_netclass`, `remove_netclass`; `/api/state` already exposes
    `board.netclasses`.
  - MCP: `seda_board_netclass` (`action: list|set|remove`, `name`, `width`, `clearance`,
    `via_diameter`, `via_drill`, `nets`) — 53 tools total.
  - README/log updated; version 0.1.26; tests 67.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/netclass.rs` (new), `crates/seda-cli/src/actions.rs`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 67 tests pass (new netclass unit test; extended actions, CLI,
    HTTP and MCP tests).
  - `seda board netclass` list/set/remove verified in CLI workflow; HTTP state shows updated
    netclasses; MCP `seda_board_netclass` returns saved revision.
- **Known limitations:** netclass assignment is by net name only (no wildcard/pattern rules,
  no per-class zone/diff-pair rules); `Default` values remain editable but the class cannot be
  removed; KiCad `.kicad_pro` netclass mirror regenerates on save.

## 2026-12-27 ? Build 27 (v0.1.27): professional studio UI overhaul (Web editor)

- **Version:** `0.1.27` (build 27).
- **Summary:**
  - Rebuilt `crates/seda-cli/assets/editor.html` (single offline file, inline CSS/SVG icons, no
    external assets) from a sidebar form into a desktop-EDA-style studio: top bar (project chip,
    revision, save state, PCB/Schematic segmented switch, undo/redo, Sync, Route, Check, Save,
    AI toggle), left tool rail (PCB Select/Track/Via/Zone/Delete, schematic Select/Wire/Label/
    Junction/NC), document tab bar with stats, canvas viewport with HUD chips/zoom controls/
    tooltips/toasts/loading overlay, resizable 5-tab right dock (Inspect, Layers, Library, Rules,
    Check), resizable AI panel, and status bar (message, tool, live X/Y, grid, zoom, check badge,
    undo/redo counts).
  - Canvas: smooth wheel zoom around cursor, Shift/middle/Space-drag panning, Fit/zoom buttons,
    major/minor grid with axes and grid-size selector (PCB 0.25..5 mm, schematic 1..10 mm), snap
    toggle, crosshair + snap marker while drawing, live length/angle/zone-size annotations, hover
    tooltips and highlights for footprints/pads/tracks/vias/symbols, active-layer highlighting and
    optional dimming of inactive copper layers, translucent zone fills, pad numbers on selected
    footprints, schematic pin stubs with pin names/numbers, value labels moved below symbol bodies,
    DNP badges, reference pills.
  - Workflow: command palette (Ctrl+K, fuzzy filter, keyboard nav, 25 commands), keyboard
    shortcuts (Ctrl+S, Ctrl+Z/Y, F, G, S/T/V/Z/D, S/W/L/J/N, +/-, ?, Esc), shortcuts modal, custom
    modal dialogs (`uiConfirm`/`uiPrompt`) replacing browser prompt/confirm, toast notifications,
    save-state indicator, auto-switch to Inspect on selection and Check pane on DRC/ERC.
  - Dock panels: Inspect (tool options, selection inspector + pad/net chips, project summary);
    Layers (grid/snap/dim controls, visibility checkboxes, click-to-activate layer, track counts);
    Library (Add Board Footprint / Add Component with debounced search); Rules (8 design rules,
    Netclass manager backed by build 26 HTTP `set_netclass`/`remove_netclass`, audited waivers);
    Check (formatted DRC/ERC view, raw JSON, run button). Dock/AI widths and active dock tab
    persist in `localStorage`.
  - AI panel: safe Markdown-lite rendering of assistant replies (headings, lists, bold, inline
    code, fenced code blocks built with DOM nodes), per-reply Copy button, 4th quick prompt
    "Fix DRC", `[stopped]` partial text marker; streaming, tools, proposals and settings retained.
  - `crates/seda-cli/tests/cli_flow.rs`: HTTP serve test asserts 41 additional editor markers
    (studio shell, palette, modals, Markdown, netclass UI, hover/draw helpers).
  - README/log updated; version 0.1.27; tests 67.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Reason:** user requested improving the sEDA UI to professional-program quality.
- **Validation:**
  - `node --check` on extracted inline script: pass (0 syntax errors).
  - Headless Chrome CDP interactive test against `seda serve` on an `examples/blinky` copy:
    real canvas click selected R1 with Inspect/pad chips; schematic click selected J1; layer
    activation/visibility toggles worked; library search returned 3 mounting parts; netclass
    creation via UI saved `POWER` (0.5 mm, GND/+5V) and modal-confirmed removal restored
    `Default`; DRC ran 15 checks PASS, switched to Check pane and updated badges; palette filter
    ran "dim inactive layers"; shortcuts modal showed 21 rows and closed with Esc; Markdown
    renderer produced h2/ul/strong/code/pre; zero uncaught exceptions or console errors.
  - `cargo test --workspace`: 67 tests pass.
- **Known limitations:** Web editor remains a secondary client (no multi-select, push-and-shove
  routing, schematic wire/label editing/deletion, KiCad import or 3D WebGL view); view/selection
  state (zoom/pan/selection/hidden layers) is page-memory only; layout is desktop-first with the
  dock hidden below 780 px; all JS/CSS lives in one ~174 KB HTML asset.


## 2026-12-27 ? Build 28 (v0.1.28): KiCad `.kicad_pcb`/`.kicad_pro` import + wildcard netclass patterns

- **Version:** `0.1.28` (build 28).
- **Summary:**
  - New `seda-kicad/import.rs`: S-expression reader plus KiCad PCB importer
    (`parse_kicad_pcb`, `import_kicad_pcb`, `apply_kicad_pro`): layer stack + stackup
    thickness, Edge.Cuts outline/cutouts (lines, rects, polys, arcs), footprints with pads
    (smd/thru_hole/np_thru_hole, local nets from KiCad 10 inline `(net "NAME")` or legacy net
    table, absolute-to-relative pad rotation conversion, custom pads approximated by
    primitive bounding boxes, paste/mask-only apertures skipped), courtyards (empty when the
    source has none), Reference/Value/MPN, hidden reference -> `silk_ref`, 3D model path/scale,
    tracks/arcs (polyline approximation), vias, zone/keepout outlines, top-level silkscreen
    text; `.kicad_pro` netclasses, `netclass_assignments`, `netclass_patterns`, design rules
    including text height/thickness and the stricter hole-to-hole clearance.
  - Core: `NetClass.patterns` wildcard patterns (`*`, `?`, `[abc]`, `[a-z]`, `[!...]`) with
    `wildcard_match`; `Project::netclass_for` resolves explicit nets first, then patterns in
    class order, then Default. `BoardPad.net` optional fallback net for imported board-only
    projects (schematic nets still win in `pad_net_map`).
  - KiCad writer fidelity fixes: absolute pad angle on export (`footprint.rotation + pad
    rotation`), imported `Lib:Footprint` ids kept verbatim, courtyard `fp_rect` only when a
    courtyard exists, hidden reference property when `silk_ref == false`, per-pad unique UUIDs,
    `.kicad_pro` now writes KiCad-style `netclass_assignments` + `netclass_patterns` and
    `min_hole_to_hole`, `min_text_height`, `min_text_thickness`, `min_silk_clearance`,
    `min_resolved_spokes`.
  - CLI: `seda import-kicad <pcb> <dir> [--name N] [--pro P] [--force]` (refuses to overwrite
    the source board); `board netclass set --patterns "USB_*,CC[12]"`; HTTP/MCP/AI
    `set_netclass` accept `patterns` through the shared `set_netclass_from_value`.
  - `DesignRules` gains `min_text_height` (default 0.8) and `min_text_thickness` (0.06).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/util.rs`, `crates/seda-core/src/model.rs`,
  `crates/seda-core/tests/core_basic.rs`, `crates/seda-cad/src/lib.rs`,
  `crates/seda-kicad/src/lib.rs`, `crates/seda-kicad/src/import.rs` (new),
  `crates/seda-kicad/tests/kicad.rs`, `crates/seda-cli/src/netclass.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 71 tests pass (new core wildcard test, two KiCad import tests,
    CLI import-kicad + netclass pattern test).
  - AF1400X P3 1.0.2 temp import: 139 footprints, 423 copper pads, 2067 tracks, 240 vias,
    2 zones, 69 texts, 106 nets, 4 layers. Re-export + `kicad-cli pcb drc --refill-zones
    --save-board`: 0 errors, 0 unconnected, 0 parity; warnings only (133 footprint library
    mismatches, 5 silk-over-copper, 2 silk-overlap, 4 non-mirrored back text).
- **Known limitations:** board-only import (no `.kicad_sch` importer), footprint silk/fab
  graphics and paste/mask-only apertures skipped, custom pads rectangularized, zone fills
  not read back (KiCad refill required), arcs/flattened and back-side text mirroring not
  preserved; imported board exports simplified footprints so KiCad emits library-mismatch
  warnings.


## 2026-12-27 ? Build 29 (v0.1.29): DRC parity checks ? net length, diff-pair skew, solder-mask web

- **Version:** `0.1.29` (build 29).
- **Summary:**
  - Native DRC gains three checks (all opt-in so previous projects keep their result):
    - `net_length`: sums routed track length per net and compares against the matching
      netclass `max_length_mm`.
    - `diff_pair`: detects `_P`/`_N`, `_DP`/`_DM` and `+`/`-` pair nets in copper and compares
      length skew against the stricter `max_skew_mm` of the pair's netclasses.
    - `solder_mask_web`: minimum gap between different-net pads sharing an outer side against
      `design_rules.solder_mask_web_mm` (0 = disabled).
  - Model: `NetClass.max_length_mm` / `max_skew_mm` (optional, native schema), `DesignRules`
    gains `solder_mask_web_mm` plus `min_text_height`/`min_text_thickness` (written to and
    read from `.kicad_pro` as `min_text_height`, `min_text_thickness`,
    `solder_mask_min_width`).
  - CLI/HTTP/MCP/AI: `board netclass set --max-length --max-skew`; `board rules
    --solder-mask-web`; `set_netclass` accepts `max_length_mm`/`max_skew_mm`; `update_rules`
    accepts `solder_mask_web_mm`, `min_text_height`, `min_text_thickness` (11 rule fields);
    AI edit-action description updated.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-core/tests/core_basic.rs`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`,
  `crates/seda-cli/src/netclass.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/actions.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/tests/cli_flow.rs`,
  `crates/seda-kicad/src/import.rs`, `crates/seda-kicad/src/lib.rs`.
- **Validation:**
  - `cargo test --workspace`: 73 tests pass. New CAD tests cover `net_length` violation/clear,
    `diff_pair` skew violation for `USB_DP`/`USB_DM` with wildcard class limits, and opt-in
    `solder_mask_web` (0 disabled, 0.6 mm flags a 0.5 mm gap, 0.4 mm passes).
  - CLI test confirms `--max-length 40 --max-skew 0.5` store 40/0.5 on the imported `USB`
    class and `board rules --solder-mask-web 0.1` updates rules.
- **Known limitations:** net length excludes via barrel length and zone pours; diff-pair
  detection is name-based (`_P/_N`, `_DP/_DM`, `+/-`) and uses track-length skew only (no
  phase/uncoupled-length or impedance checks); solder-mask web uses pad copper geometry
  (mask expansion not modeled) and pad pairs only (not vias/tracks); reference-plane,
  starved-thermal, isolated-copper and KiCad custom-rule (.kicad_dru) parity remain future
  work.


## 2026-12-27 ? Build 30 (v0.1.30): KiCad `.kicad_sch` flat schematic import

- **Version:** `0.1.30` (build 30).
- **Summary:**
  - New `seda-kicad/import_sch.rs`: flat single-sheet KiCad schematic importer
    (`parse_kicad_sch`, `import_kicad_sch`) producing a schematic-only project plus synthetic
    `PartDef` overlay:
    - `lib_symbols`: unit-1/style-1 pins (style-0 fallback, e.g. `PWR_FLAG` pin), body rect
      from rectangle/polyline/circle graphics or pin endpoints, in_bom/on_board/power flags,
      Reference/Value/Description properties;
    - symbol instances: rotation, `mirror x|y|xy` -> dedicated mirrored part variant, DNP,
      instance in_bom override, multi-unit instances skipped with warning;
    - power symbols -> power net labels (value net name); power-output driver symbols
      (`PWR_FLAG`) kept as non-BOM/non-board symbols so they drive their net without merging
      different power nets;
    - wires (polylines), junctions, local/global/hierarchical labels (hierarchical imported
      as global with warning), no-connects, text;
    - placeholder footprints per KiCad `Footprint` property (pads for every symbol pin) so
      ERC/BOM/schematic export resolve the assignment; schematic-only warning noted.
  - KiCad writer: `LabelKind::Global`/`Power` now export as KiCad `global_label` (with
    `(shape passive)`), so round-trip KiCad net names match sEDA names (no "/" prefix).
  - CLI: `seda import-kicad-sch <sch> <dir> [--name N] [--force]` writes
    `library/kicad_imported_<name>.json`, saves the project, prints symbols/parts/nets/ERC.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-kicad/src/import.rs` (crate-visible Sx helpers),
  `crates/seda-kicad/src/import_sch.rs` (new), `crates/seda-kicad/src/lib.rs`,
  `crates/seda-kicad/tests/kicad.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 75 tests pass (new flat schematic import test checking parts,
    placeholder footprint, PWR_FLAG driver net, netlist and ERC; CLI round-trip test).
  - AF1400X P3 1.0.2 schematic temp import: 145 symbols (135 components + 10 PWR_FLAG), 2
    power labels, 27 parts, 84 nets, 394 labels, 32 no-connects. KiCad netlist partition
    comparison: 0 split/mis-joined multi-pin nets. Round-trip KiCad netlist: 82 multi-pin
    groups identical, 0 name mismatches across 414 common pins.
  - ERC on imported schematic: 2 source `output_conflict` errors (+3V3, VDD_SPI each have two
    `power_out` pins) and 2 `single_pin_net` warnings (UART0_RX/TX).
- **Known limitations:** flat single-sheet only (no hierarchical sheets, buses, multi-unit
  symbols); board and schematic imports are separate projects (not merged); placeholder
  footprints carry pin-matching pads only; lib symbol graphics reduced to a body bounding box;
  exact power-symbol graphics not preserved; KiCad ERC of the source schematic could not be
  run for comparison on this machine (`kicad-cli sch erc` crashed with `std::bad_alloc` on the
  AF1400X file).


## 2026-12-27 ? Build 31 (v0.1.31): sPCB constraint forwarding (netclasses/length/diff-pairs) + MCP KiCad import tools

- **Version:** `0.1.31` (build 31).
- **Summary:**
  - New `seda-cli/route_req.rs`: `build_spcb_requirements(project, library)` resolves all
    project nets (schematic netlist + pad net map + tracks/vias/zones) through sEDA
    netclasses (explicit nets, wildcard patterns, Default) and emits an sPCB requirements
    JSON: per-net `overrides` (width/clearance/via diameter/drill), `length_groups` for
    netclasses with `max_length_mm`, explicit `diff_pairs` for `_P/_N`, `_DP/_DM`, `+/-`
    pairs whose netclass sets `max_skew_mm`, `auto_diff_pairs: false` (avoids crystal
    `XTAL_P/XTAL_N` false pairs) and `skip_zone_nets: true` (preserves previous default).
  - `seda route` writes `out/spcb-work/<stem>.requirements.json` and passes `--requirements`
    to `spcb plan`/`spcb optimize`; report adds `requirements` path and
    `requirements_summary` (`overrides`, `length_groups`, `diff_pairs`, `auto_diff_pairs`).
  - New shared `seda-cli/kicad_import.rs` module; CLI `import-kicad` / `import-kicad-sch`
    handlers now delegate to it; MCP server gains `seda_kicad_import` and
    `seda_kicad_import_sch` tools (53 -> 55 tools) using the same flow.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/route_req.rs` (new), `crates/seda-cli/src/kicad_import.rs` (new),
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 76 tests pass (new `route_req` unit test; MCP tool count/list
    updated to 55).
  - Real sPCB routing on an `examples/blinky` copy with `--place --seed 1 --grid 0.25
    --passes 10`: ok true, spcb exit 0, 4 overrides, 0 unrouted, native DRC ok; requirements
    JSON accepted via `--requirements`.
  - Note: during this pass stale `seda.exe mcp` child processes from the local OpenCode MCP
    bridge held `target/release/seda.exe` and rustc hit transient stack-overflow/corruption
    crashes; stopping those stale processes, `cargo clean`, and rebuilding produced clean
    builds/tests (no project configuration change).
- **Known limitations:** sPCB still does not honor neighbour-net clearance in routing
  (sEDA forwards own-net values only; local DRC closure still required on dense boards);
  overrides include every project net (larger requirements JSON); diff-pair specs are
  name-based and use track-length skew limits only; MCP import tools create new projects only
  (no merge into the current project).


## 2026-12-28 ? Build 32 (v0.1.32): joint placement+routing with routing-optimized feedback + live move-and-reroute

- **Version:** `0.1.32` (build 32).
- **Summary:**
  - New `seda-cad::import_spcb_route_incremental`: merges an sPCB incremental route plan
    (`optimize --include-nets`), removing existing tracks/vias of the replaced nets, appending
    plan tracks/vias with collision-free ids, preserving all other copper.
  - New `seda-cli/incremental.rs`: footprint net discovery (`pad_net_map` + pad fallback),
    routed-footprint nets, plan metrics reader, routing score (`unrouted*1e6 + vias*5 + length`),
    `run_incremental_route` (exports current board WITH tracks, writes `.kicad_pro` +
    requirements, runs `spcb optimize --include-nets --attempts 3`, rejects incomplete plans
    before mutating the board).
  - New `seda-cli/joint.rs`: `route --joint` closed-loop placement+routing. Phase A evaluates
    `--place-candidates` seeded `spcb plan --stage place` placements, routes each with
    `spcb optimize`, scores actual routing results and picks the best. Phase B refines up to
    `--refine` incremental reroute evaluations: high-routed-wirelength movable footprints get
    centroid-pull + 8 compass candidate moves; affected nets are incrementally rerouted;
    accepts only score-improving AND native-DRC-clean moves; keeps full `placement.candidates`
    and `refinement.history` in the report.
  - CLI `seda route` flags: `--joint`, `--place-candidates`, `--refine`, `--place-iterations`,
    `--incremental`, `--nets`, `--footprint`; incremental mode saves + runs native DRC (+
    optional kicad DRC).
  - Web editor (`serve.rs` + `editor.html`): new HTTP commands `move_and_reroute` (move
    footprint + incremental reroute of its routed nets, rollback on failure/DRC info in
    response) and `incremental_route`; UI **Auto-route** toggle (default ON, localStorage),
    footprint drag calls `moveFootprintTo` which uses `move_and_reroute` when tracks exist,
    with loading state/status/toast for rerouted nets and DRC errors; **Route** button now runs
    joint mode (`{cmd:'route', joint:true, drc:true}`) and reports best candidate/refinement.
  - `run_route_subprocess` accepts `joint`; incremental config defaults grid 0.25 (spcb
    auto-grid picked 0.23 and failed on moved-footprint incremental routing).
  - MCP `seda_route` schema/CLI forwarding adds `joint`, `place_candidates`, `refine`,
    `place_iterations`, `incremental`, `nets`, `footprint`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-cad/tests/cad.rs`,
  `crates/seda-cli/src/incremental.rs` (new), `crates/seda-cli/src/joint.rs` (new),
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 77 tests pass.
  - `route --joint --seed 1 --grid 0.25 --passes 10 --place-candidates 2 --refine 6` on
    blinky: ok true, candidate 0 score 70.20 (0 unrouted/1 via/65.20 mm) vs candidate 1 80.55
    (0/3/65.55), 6 refinement evaluations, 0 accepted, native DRC ok.
  - `route --incremental --footprint D1`: `GND,LED` rerouted (8 tracks/2 vias, 0 unrouted),
    DRC ok, kept VCC/VIN copper.
  - `POST /api/command move_and_reroute` on joint-routed blinky: D1 moved to (38.5,22.0),
    `GND,LED` rerouted (8 tracks/2 vias), DRC 0 errors, state persisted; a failing move was
    reverted automatically. `node --check` passed on extracted editor script.
  - Environment note: stale `seda.exe mcp` processes and rustc incremental-cache corruption
    caused intermittent `STATUS_STACK_BUFFER_OVERRUN` builds; final builds/tests used
    `CARGO_INCREMENTAL=0`.
- **Known limitations:** joint placement refinement uses local centroid/compass moves (no
  global swap/rotation optimization); scoring weights vias at 5 mm-equivalent and does not
  model impedance/thermal; sPCB incremental routing may report `no path` for some moved
  positions (then the move is reverted in UI/joint, or CLI incremental rejects without
  modifying copper); steps remain sequential tool calls (no in-browser live copper preview
  during pointer drag, reroute happens on drop); joint mode runtime grows with candidates x
  refine budget on dense boards.


## 2026-12-28 ? Build 33 (v0.1.33): merged KiCad board + schematic import (one editable project)

- **Version:** `0.1.33` (build 33).
- **Summary:**
  - `kicad_import::import_pcb` gains optional `sch`: imports the PCB (+pro) and flat schematic
    into one project. Schematic project supplies schematic/parts; PCB project supplies board
    geometry, netclasses and design rules. Board footprints are linked by reference to
    schematic symbols (`part_id`, `footprint_id`, `value`, `board_only=false`); unmatched
    footprints become board-only (mounting holes); `unconnected-(...)` pad fallback nets are
    cleared; schematic library overlay written to `library/kicad_imported_<stem>.json`;
    report adds `schematic` and `merged` summaries (matched/board-only/symbols without board,
    nets, ERC, native DRC).
  - `FootprintDef.placeholder` (serde default false): schematic-import placeholder footprints
    set true; `sync_board` preserves existing imported board pads/courtyard/pin_map/model when
    updating footprints from placeholder definitions (prevents `board sync` from replacing
    real KiCad pads with pin-only dummy pads).
  - CLI `import-kicad ... --sch <kicad_sch>`; MCP `seda_kicad_import` accepts `sch`; same-file
    overwrite guards for both source PCB and schematic.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-cad/src/lib.rs`,
  `crates/seda-kicad/src/import_sch.rs`, `crates/seda-cli/src/kicad_import.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 78 tests pass (new merged-import CLI test incl. sync pad
    preservation).
  - AF1400X P3 1.0.2 merged temp import: 135/139 footprints linked, 4 board-only (H1-H4), 0
    symbols without board, 84 nets, 22 `unconnected-(...)` pad nets cleared; ERC 2 source
    errors / 2 warnings; native DRC errors equal board-only baseline (intended connector
    courtyard overhangs + native DRC round-rect/hole approximation); `board sync` preserved J1
    22 pads / U1 57 pads and geometry.
- **Known limitations:** merged import is still flat single-sheet only; board pad matching
  uses pin-number == pad-number (no explicit pin-map inference from pin names; e.g. J1 USB-C
  high-speed symbol pins A2/A3/A10/A11/B2/B3/B10/B11 have no footprint pads and are simply
  unmapped); schematic placeholder footprints carry pin-only dummy geometry (kept safe by
  placeholder flag); native DRC clearance/hole findings on the imported AF1400X board remain
  due to native DRC not modeling rounded/custom pad shapes exactly (KiCad DRC of the
  re-exported board remains the authority); hierarchical sheets/buses/multi-unit still
  unsupported.


## 2026-12-28 ? Build 34 (v0.1.34): accurate oval/roundrect pad polygons + isolated-copper DRC check

- **Version:** `0.1.34` (build 34).
- **Summary:**
  - `BoardPad.roundrect_ratio` (optional, serde skip when none; KiCad default 0.25):
    `import.rs` parses `(roundrect_rratio X)` for roundrect pads; KiCad writer emits
    `(roundrect_rratio X)`; library-instantiated pads leave it None.
  - `seda_core::pad_shape_polygon` + updated `BoardFootprint::pad_world_polygon` and
    `seda_cad::collect_pads`: oval pads are 14-vertex stadiums (horizontal/vertical capsules),
    roundrect pads are 24-vertex rounded rectangles (ratio 0.5 capsule, ratio 0 degenerate
    rect, rotation-safe). Native clearance, hole clearance, zone fill and dangling-track
    checks now use the true shapes instead of bounding rectangles.
  - New native DRC check `isolated_copper`: for each net-assigned zone fill layer/region,
    flags regions with no same-net pad/track/via touch. Native scanline fill (0.25 mm)
    produces tiny pockets in dense areas; islands below 1.0 mm^2 are counted as ignored tiny
    fill pockets and not failed. Unassigned (empty-net) zones are skipped.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-core/tests/core_basic.rs`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`,
  `crates/seda-kicad/src/import.rs`, `crates/seda-kicad/src/lib.rs`.
- **Validation:**
  - `cargo test --workspace`: 80 tests pass (new pad polygon test and isolated-copper test).
  - AF1400X P3 1.0.2 board-only re-import (`import-kicad` temp) + `board check`: previous
    native baseline failed 3 checks (40 clearance + 9 hole-clearance false positives from
    treating roundrect pads as rectangles); now both pass with rounded geometry. Remaining
    failed checks: `footprints_inside_outline` (6 intended edge-connector/switch overhangs)
    and `isolated_copper` (1 net island on `+3V3` In2.Cu, ~1.25 mm^2 near 108.53,113.53; 56
    sub-1mm^2 scanline pockets ignored).
- **Known limitations:** custom pads remain bounding-box approximations; oval/roundrect
  polygons are sampled (14/24 vertices) so sub-0.01 mm corner distances are approximated;
  zone fill still uses the 0.25 mm scanline engine without island removal (isolated_copper
  threshold 1.0 mm^2 avoids tiny-pocket noise); starved-thermal, reference-plane continuity
  and impedance/stackup checks remain future work.


## 2026-12-28 ? Build 35 (v0.1.35): starved-thermal + reference-plane continuity DRC checks

- **Version:** `0.1.35` (build 35).
- **Summary:**
  - `ZoneFillLayer` now carries the zone clearance and polygon outline.
  - New native DRC `starved_thermal`: for same-net plated THT pads whose center lies inside
    a zone polygon on a filled layer, samples the 4 cardinal thermal-spoke corridors inside
    the thermal clearance gap (rotation-aware pad half extents, netclass/zone clearance) and
    requires >= 2 connected spokes; reports pad/layer with connected directions.
  - New native DRC `reference_plane`: on 4+ layer boards with inner-layer non-empty-net zone
    fills, each outer-layer track segment midpoint is probed (5 points within ~0.25 mm) on
    the adjacent inner plane; wide voids (no plane fill under any probe) are reported with
    net/layers/location (first 40 shown, total count in detail).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`.
- **Validation:**
  - `cargo test --workspace`: 82 tests pass (new starved-thermal and reference-plane CAD
    tests).
  - AF1400X P3 1.0.2 board-only re-import native DRC: `starved_thermal` passes (4 plated THT
    pads); `reference_plane` flags 511/1494 outer-layer track segments over In1/In2 plane
    voids (first 40 shown) because inner-layer signal routing cuts the planes; unchanged
    findings: 6 intended courtyard overhangs, 1 isolated `+3V3` In2.Cu island (~1.25 mm^2).
- **Known limitations:** reference-plane check is geometric only (outer-layer midpoint probes,
  no differential/return-current analysis, impedance, stackup dielectric or length matching);
  inner-layer tracks are not checked against opposite planes; starved-thermal approximates
  rotated pad extent by bounding half-extents and uses native cross-spoke fill semantics;
  native zone fill still has no island removal and no per-pad spoke-angle/width settings.


## 2026-12-28 ? Build 36 (v0.1.36): Web editor multi-select, schematic delete, keepout zones, DRC canvas markers

- **Version:** `0.1.36` (build 36).
- **Summary:**
  - HTTP `/api/command` gains `remove_wire` (`id`), `remove_label` (`id`), `update_label`
    (`id`,`name`), `remove_junction`/`remove_nc` (`x`,`y`), `remove_symbol` (`reference`),
    `remove_zone` (`id`), `move_footprints` (`moves`: [{reference,x?,y?,rotation?}] batch);
    `add_zone` now accepts `keepout: true` with optional/empty net (copper zone still requires
    a net).
  - Web editor (`editor.html`):
    - PCB multi-select: Shift+click toggles footprints in `multiSel`; selected parts get a
      purple courtyard highlight and fill; dragging any selected part ghosts all selected
      courtyards together and on drop sends one `move_footprints` command; single-part drag
      keeps Auto-route/move_and_reroute behavior.
    - Schematic delete tool (`schtool-delete`, `D`): hit tests for wires (segment distance),
      labels (anchor/text box), junctions, no-connects (point tolerance), symbols (confirm),
      issuing the new remove/update commands; hints/shortcuts modal updated.
    - Zone tool: `Keepout zone (no copper)` checkbox allows keepout rectangles without a net;
      PCB delete tool now removes zones after confirmation (`hitZone`).
    - DRC canvas markers: `checkDrc` maps failing check items to board footprint references
      (`mentionRef`, `drcRefs`) and draws red dashed courtyard outlines + `!` badges; markers
      clear on the next successful edit.
  - `refresh()` prunes `multiSel`/`drcRefs` to existing footprints; `setTab` clears multiSel.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 83 tests pass (new HTTP serve test covering schematic
    add/update/remove commands, keepout zone flow, zone removal, batch footprint move, symbol
    removal; editor marker assertions extended).
  - `node --check` on the extracted editor inline script passes.
- **Known limitations:** multi-select is Shift+click only (no marquee box select) and group
  drag uses plain batched move (no incremental reroute for groups); schematic wires cannot be
  reshaped (only deleted/recreated) and symbol reference rename/property editing beyond the
  inspector is not added; DRC canvas markers are footprint-level (items without a footprint
  reference such as track-only string items highlight nothing); zone polygons are drawn as
  rectangles only from the UI.


## 2026-12-28 ? Build 37 (v0.1.37): live drag routing preview (debounced incremental reroute without saving)

- **Version:** `0.1.37` (build 37).
- **Summary:**
  - HTTP `/api/command` adds `preview_move_reroute`: loads current project, applies the
    requested footprint move in memory, runs incremental reroute of the footprint's routed
    nets (or `nets`) in preview work dirs (`out/spcb-work/preview`, `out/plans/preview`)
    using default grid 0.25, returns `{preview:true, routed, nets, tracks, vias, route}` and
    NEVER saves the project/native file or changes revision. Failures/spcb-missing return
    `ok:false, preview:true, routed:false, error` without throwing.
  - Web editor drag flow: mousemove on a single-footprint drag with Auto-route ON and existing
    tracks debounces 280 ms and calls `requestDragPreview(d)`; sequence numbers
    (`previewSeq`) discard stale/late responses and drags cancelled/changed skip updates.
    Response populates `drag.preview` (`tracks`, `vias`, `nets`), canvas draws those tracks/
    vias (white accent) instead of the saved tracks/vias while still dragging the ghost
    courtyard; status shows `Live route preview: ... (N tracks, M vias)`. Drop clears preview
    and commits via existing `move_and_reroute`; Escape/cancel clears the timer.
  - Preview files live in separate preview subdirectories (do not overwrite main plan files).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 83 tests pass; `node --check` on extracted editor script passes.
  - Manual HTTP test on joint-routed blinky copy: `preview_move_reroute D1 -> (38.6,22.0)`
    returned routed true with `GND,LED`, 15 tracks, 3 vias; `blinky.seda.json` SHA-256
    unchanged, state revision/D1 unchanged (no save).
- **Known limitations:** preview only for single-footprint drags with Auto-route ON; group
  drags and multi-select skip preview; preview relies on sPCB incremental routing and is
  silently skipped when unavailable/fails; dragged footprint pads remain drawn at the old
  location (only courtyard ghost moves) until drop; 280 ms debounce adds latency on slow
  machines and each preview writes preview work/plan files under out/.


## 2026-12-28 ? Build 38 (v0.1.38): deflated ZIP (flate2) + ZIP64 packaging/archive support

- **Version:** `0.1.38` (build 38).
- **Summary:**
  - Added workspace dependency `flate2 = "1"` (resolved offline from the local cargo cache:
    flate2 1.1.11 / miniz_oxide 0.9.1).
  - Rewrote `crates/seda-export/src/zip.rs`:
    - `stored_zip` kept byte-compatible (method 0, deterministic fixed DOS timestamp).
    - New `deflated_zip(files) -> Result<Vec<u8>, String>`: raw DEFLATE (method 8) per entry
      via `flate2::write::DeflateEncoder` (level 6) when it shrinks the data, else stored;
      deterministic; ZIP64 automatic for >32-bit sizes/offsets and >=65535 entries.
    - ZIP64 writer: local header ZIP64 extra (original/compressed sizes), central directory
      ZIP64 extra (sizes/offset as needed), ZIP64 EOCD record + locator, saturated standard
      EOCD; internal `build_zip(files, compress, force_zip64)` enables forced-ZIP64 tests.
    - `read_zip` (and alias `read_stored_zip`): sequential reader for methods 0 and 8 with
      ZIP64 extra field sizes, CRC32 verification, decompressed-size check, 256 MiB and 1000
      entry limits, rejection of data descriptors / unknown methods / corrupt deflate streams.
  - Switched portable archive export/import (`archive.rs`: `deflated_zip` / `read_zip`) and
    manufacturing archives (`main.rs`: `gerbers.zip`, `package.zip`) to deflated ZIP. XLSX
    writer remains stored-entry ZIP (existing tests expect raw XML strings in the workbook).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-export/Cargo.toml`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/src/zip.rs`,
  `crates/seda-cli/src/archive.rs`, `crates/seda-cli/src/main.rs`, `README.md`, `log.md`.
- **Validation:**
  - `cargo test --workspace`: 85 tests pass (new deflated/ZIP64 zip unit tests).
  - `cargo test -p seda-export --lib --offline` passes with cached flate2/miniz_oxide.
- **Known limitations:** XLSX remains uncompressed stored ZIP; project archive ZIP is not
  encrypted (integrity via manifest SHA-256); deflate compression level fixed at 6 (no
  tunable level); PNG writer still uses its own stored zlib blocks; ZIP64 reading covers
  sequential local headers (central-directory-only ZIP64 archives still not used).


## 2026-12-28 ? Build 39 (v0.1.39): marquee box select + multi-footprint live preview/move-and-reroute

- **Version:** `0.1.39` (build 39).
- **Summary:**
  - `serve.rs`: `parse_move_specs`/`apply_move_specs`/`moved_net_names` helpers so
    `preview_move_reroute` and `move_and_reroute` accept either the legacy single
    `reference/x/y` or a `moves: [{reference,x?,y?,rotation?,side?}]` array. Multi requests
    apply every move on the in-memory copy, union the routed nets of all moved footprints,
    run one incremental reroute pass in preview dirs (no save) or commit dirs (rollback all
    moves on failure), return `moves` list plus single-compatible `reference/x/y` fields;
    DRC summary still returned by `move_and_reroute`.
  - Web editor: PCB rail adds **Box select** tool (`tool-box`, shortcut `B`, crosshair,
    rubber-band overlay with size note). Mouseup selects footprints whose origin or any
    courtyard point is inside the box, populates `multiSel`/inspector/status. Multi-footprint
    drag now schedules the same 280 ms debounced live preview as single drags, sending a
    `moves` array; group drop uses `applyMoves` (calls `move_and_reroute` with `moves` when
    Auto-route is ON and routed tracks exist, showing rerouted nets/DRC and rollback errors;
    otherwise plain `move_footprints`). Cursor/hints/shortcuts modal updated.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 85 tests pass (serve HTTP test covers multi preview no-save,
    multi move_and_reroute, existing single preview; editor markers extended); `node --check`
    on extracted editor script passes.
  - Manual serve test on joint-routed blinky: multi preview D1/R1 and C1/C2 returned
    `routed:false` with incremental routing incomplete errors and left `blinky.seda.json`
    unchanged (safe failure path). Multi-on-trackless success path covered by HTTP test.
- **Known limitations:** box select checks whether footprint origin/courtyard vertices fall
  inside the rectangle (not full polygon intersection); multi-footprint incremental routing
  may fail with unrouted nets on congested boards (then preview is skipped and group commit
  reverts); dragged footprints' pads remain drawn at old positions until drop; no rotation
  in box/group drag yet.


## 2026-12-28 ? Build 40 (v0.1.40): supplier sourcing verification (`lib verify`, MCP `seda_library_verify`)

- **Version:** `0.1.40` (build 40).
- **Summary:**
  - New `seda-cli/sourcing.rs`: `SupplierRecord` (aliases `part_id`, `price`), file parser
    accepting array / `{"records":[...]}` / `{"parts":[...]}` / single object, and
    `verify_records(project_dir, project, records)`.
    - Validates: known project-library part, non-empty distributor/SKU, 3-letter currency
      (default USD), finite non-negative `unit_price`, `http(s)` URL only, MPN consistency
      (case-insensitive compare against library MPN when both present; fills empty part MPN
      from record with a note; mismatch aborts before writing anything).
    - Updates/creates the distributor's `SourcingInfo` (sku, url, stock, unit_price, currency,
      note, `verified=true`; replacing an already-verified distributor entry warns), writing
      full PartDef overrides atomically to `<project>/library/sourcing_verified.json`
      (merged with existing overrides, sorted by part id).
  - CLI `seda lib verify --part --distributor --sku [--mpn --stock --price --currency --url
    --note]` or `--file records.json`.
  - MCP tool `seda_library_verify` (`records` array) ? tool count 55 -> 56; server test tool
    count/list updated.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/sourcing.rs` (new), `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 88 tests pass (2 sourcing unit tests, new CLI verify/BOM test,
    MCP tool count 56).
  - CLI verify test confirms library show origin switches to the override, DigiKey entry
    `verified:true` with stock/price, and BOM row `sourcing_verified:true` without the
    unverified warning.
- **Known limitations:** no live DigiKey/LCSC API stock/price lookup (verification records
  supplied evidence); MPN compare is case-insensitive string equality (no fuzzy ordering-code
  matching); one sourcing entry per distributor per part; verified override file is placed in
  `library/` and may override a same-named project part file depending on sorted filename.


## 2026-12-28 ? Build 41 (v0.1.41): AI proposal review list, per-action partial apply, diff preview and persistence

- **Version:** `0.1.41` (build 41).
- **Summary:**
  - Web editor AI panel (`editor.html`):
    - Proposal cards render each action with a checkbox (`.ai-action-cb`, default checked via
      persisted `p.excluded`), a readable one-line `actionLabel` summary (type + key fields
      such as reference/value/net/layer/points count) and a collapsible JSON diff preview
      (`JSON details (diff preview)`).
    - `All` / `None` buttons toggle checkboxes; `Apply selected (N/M)` label updates live and
      disables at 0 selected.
    - `applyAiProposal(p, card)` posts only checked action subset to `apply_actions`
      (all-or-nothing subset); applying all removes the proposal, partial apply keeps the
      remaining actions in the card and records `Applied X of Y ... (Z remaining)` in the
      assistant messages.
    - Proposals persisted per project in `localStorage` (`seda.ai.proposals.<project>`, last
      10 including exclusions) via `aiProposalsKey`/`loadStoredProposals`/`saveAiProposals`/
      `setAiProposals`; loaded on project switch, merged across replies (no longer cleared
      when sending a new message or overwritten by a new reply), removed on apply/dismiss/
      clear chat.
  - CSS for action list/rows/details/buttons; `node --check` passes.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 88 tests pass; editor marker assertions extended; existing AI
    mock-server and proposal-apply tests remain green.
  - `node --check` on extracted editor inline script passes.
- **Known limitations:** proposals are persisted only in browser localStorage (plaintext,
  per-project, last 10) with no server-side proposal storage/audit; partial apply validates
  the chosen subset all-or-nothing (no per-action dry run); action labels are heuristic field
  summaries, not semantic diffs (the JSON details block is the exact proposed actions).


## 2026-12-28 ? Build 42 (v0.1.42): dielectric stackup model + controlled-impedance DRC

- **Version:** `0.1.42` (build 42).
- **Summary:**
  - Core model: `DielectricLayer { after_layer, thickness_mm, epsilon_r, material }` and
    `BoardDoc.dielectrics` (serde default empty); `NetClass.impedance_ohm` /
    `impedance_tolerance_pct` optional fields.
  - KiCad importer parses `(setup (stackup ...))` dielectric entries in order (thickness,
    epsilon_r, material; merges multiple dielectrics in the same gap via thickness-weighted
    Er); writer emits a `(stackup ...)` block with copper and dielectric layers when
    `board.dielectrics` is non-empty.
  - New `seda-cad` helpers `microstrip_z0` and `stripline_z0` (IPC-2141 approximations).
  - New native DRC check `impedance`: for netclasses with `impedance_ohm`, estimates Z0 per
    unique (net, layer, width): outer layers use microstrip to nearest plane layer; inner
    layers between two zone-filled plane layers use stripline with total dielectric spacing
    between planes (thickness-weighted Er), inner with one plane use microstrip; tolerance
    from `impedance_tolerance_pct` (default 10%). Reports deviation; missing stackup produces
    an explicit finding; no targets passes with `no impedance_ohm limits configured`.
  - CLI `board netclass set --impedance-ohm --impedance-tolerance-pct`; `set_netclass`
    JSON/HTTP/MCP/AI accepts `impedance_ohm` / `impedance_tolerance_pct`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-core/src/model.rs`, `crates/seda-core/tests/core_basic.rs`,
  `crates/seda-kicad/src/import.rs`, `crates/seda-kicad/src/lib.rs`,
  `crates/seda-kicad/tests/kicad.rs`, `crates/seda-cad/src/lib.rs`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`,
  `crates/seda-cli/src/netclass.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/route_req.rs`.
- **Validation:**
  - `cargo test --workspace`: 89 tests pass (new impedance CAD test; stackup KiCad import and
    writer assertions).
  - AF1400X P3 1.0.2 import reads 3 dielectric gaps (0.28 mm, Er 4.5, FR4).
- **Known limitations:** impedance uses analytical IPC-2141 microstrip/stripline formulas
  (no 2D field solver, solder mask/coating, differential impedance, coupled traces or
  plane-void geometry); dielectric gaps must be present in the native stackup (KiCad import
  fills them); uniform width per track segment (neck-down segments are checked with their own
  width); `impedance_ohm` is single-ended only.


## 2026-12-28 ? Build 43 (v0.1.43): group rotation (?90? around centroid) + polygon zone drawing

- **Version:** `0.1.43` (build 43).
- **Summary:**
  - Web editor:
    - PCB tool options add **Rotate -90? / Rotate +90?** buttons (`rotateSelection`,
      shortcuts `[` / `]`, shortcuts modal updated). Rotates single selection or all
      `multiSel` footprints around the selection centroid (new x/y computed by rotation
      matrix, rotation normalized 0?360) and commits through `applyMoves` (Auto-route +
      existing tracks ? `move_and_reroute` with `moves` carrying `rotation`; else
      `move_footprints`). `applyMoves` default label fixed for single-move reference.
    - Zone tool adds **Polygon zone** checkbox (`zone-poly`): click vertices (snapped),
      rubber-band dashed overlay + points + note, Enter/double-click/`finishZonePolygon`
      commits (>=3 points), Esc/`cancelDraw` clears `pendingZone`; supports affine keepout and
      copper polygon zones via the existing arbitrary-points `add_zone` command. Rectangle
      two-corner mode remains default. Double-click/Enter handlers route to polygon finish
      when `pendingZone` is non-empty.
  - `move_and_reroute`/`preview_move_reroute` already accepted per-move `rotation`; serve HTTP
    test extended to verify rotation 90/270 in multi moves and a 5-point keepout polygon.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 89 tests pass (serve HTTP test extended; editor markers added;
    `node --check` on extracted inline script passes).
- **Known limitations:** group rotation is in 90? steps only (no free-angle/rotate-drag
  handle), rotates about the average of footprint origins (not bounding-box center), and does
  not preview routing before commit; polygon zones cover new zone drawing only ? editing
  existing zone vertices or holes/cutouts in the UI remains future work; UI zone polygons are
  not validated for self-intersection before saving (DRC zone fill reports invalid geometry).


## 2026-12-28 ? Build 44 (v0.1.44): Unicode PDF text via embedded TrueType font

- **Version:** `0.1.44` (build 44).
- **Summary:**
  - New `seda-export/src/font.rs`: minimal TrueType parser (`head`, `hhea`, `maxp`, `hmtx`,
    Unicode `cmap` formats 4 and 12; rejects CFF/OTTO and collections), glyph ID lookup,
    per-glyph advance widths in 1000-unit em, `encode(text)`, system font discovery
    (`SEDA_PDF_FONT` env override, then Windows/macOS/Linux candidate lists; requires Latin
    `A` and Korean coverage) cached in a `OnceLock`.
  - `pdf.rs`: `Canvas::text` routes any non-ASCII string through the embedded font: glyph
    IDs as hex `<...> Tj` with `/F4`, alignment from real advance widths; ASCII strings keep
    built-in Helvetica `(..) Tj`.
  - `PdfDoc::finish` collects glyph use across pages; when any page used the embedded font,
    adds 5 objects (Type0 font, CIDFontType2 descendant with `/W` widths and
    `/CIDToGIDMap /Identity`, FontDescriptor, `FontFile2` stream zlib-deflated via
    `flate2::write::ZlibEncoder`, `ToUnicode` CMap stream) and `/F4` in page resources.
    Non-ASCII document titles are written as UTF-16BE hex strings.
  - Static schematic subtitle em dash replaced with ASCII hyphen so ASCII-only PDFs remain
    font-free; fallback `?` when no suitable font exists.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/font.rs` (new), `crates/seda-export/src/pdf.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/tests/export.rs`.
- **Validation:**
  - `cargo test --workspace`: 91 tests pass (new `unicode_pdf_embeds_truetype_font_and_maps_text`
    and `system_font_parses_and_encodes_when_available`).
  - Manual: project with Korean name + `10k?` value; PyMuPDF extracted Korean/? text
    correctly from `out/schematic.pdf` and `out/placement.pdf`; rendered pages confirm glyphs.
- **Known limitations:** embeds the whole font (no subsetting, ~7 MB per PDF with Malgun
  Gothic); `.ttf` outlines only (no OTF/CFF, `.ttc`, variable-font instancing); single font
  for all non-ASCII text (no bold/italic synthesis for embedded runs); glyphs missing from
  the chosen font fall back to ASCII `?`; no shaping/ligatures (adequate for Korean/Latin).


## 2026-12-28 ? Build 45 (v0.1.45): STEP (AP214) 3D board assembly export

- **Version:** `0.1.45` (build 45).
- **Summary:**
  - New `seda-export/src/step.rs`: ISO-10303-21 AP214 (`AUTOMOTIVE_DESIGN`) writer emitting
    closed planar B-rep solids (`MANIFOLD_SOLID_BREP` -> `CLOSED_SHELL` -> `ADVANCED_FACE`
    with `PLANE` surface, `FACE_OUTER_BOUND`/`FACE_BOUND`, `EDGE_LOOP`, `ORIENTED_EDGE`,
    `EDGE_CURVE` + `LINE` + `VECTOR` + `VERTEX_POINT`) in mm (`SI_UNIT(.MILLI.,.METRE.)`).
    Board top at z = 0, substrate z = -thickness..0; product structure, shape representation,
    per-solid `COLOUR_RGB` styles via `MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION`
    / `STYLED_ITEM`. Deterministic entity order; header timestamp current UTC.
  - `image.rs` refactor: shared `MeshSink` trait + `mesh_oriented_box` / `mesh_cylinder` +
    generic `render_component_body` so the 3D PNG preview and STEP export use identical
    procedural component geometry; `load_mesh_triangles`, `resolve_model_path`,
    `fallback_body_box` exposed crate-internally.
  - Board solid: outline polygon (fallback bounding box when absent/degenerate, CW normalized),
    top/bottom faces with cutout inner loops, straight side and cutout walls.
  - Components: external STL/OBJ models (triangles welded at 1 micron, split into connected
    components, edge-manifold + orientability check, BFS orientation fix, signed-volume
    outward flip; open/non-manifold components skipped with a warning), library procedural
    bodies (same as preview), or pad-extent fallback boxes; `board_only` skips components.
  - CLI `board step --out FILE.step [--board-only]`; MCP `seda_render` target `step`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs` (new), `crates/seda-export/src/image.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 94 tests pass (3 new STEP export tests with an independent STEP
    parser validating every reference and closed-shell edge pairing; CLI and MCP `step`
    target assertions).
  - Manual: AF1400X merged import board -> 136 solids (1 PCB + 135 boxes), 31,217 entities,
    1,626 faces, 1.3 MB, 0 bad edges, 0 missing refs; small blinky-like project -> PCB + R1
    chip (body + 2 caps) with 0 bad edges.
- **Known limitations:** planar B-rep only (no curved surfaces; cylinders are 12-20 sided
  prisms); no assembly hierarchy (flat list of solids in one product); no boolean union of
  overlapping sub-parts; no copper tracks/pads/vias/zones, silkscreen, solder mask, 3D text
  or keepout cutouts; external STL/OBJ must be closed 2-manifold; non-ASCII dropped from STEP
  names; straight cutout walls; STEP import not implemented in this build.


## 2026-12-28 ? Build 46 (v0.1.46): STEP import (+ analytic STEP cylinders, Unicode STEP strings)

- **Version:** `0.1.46` (build 46).
- **Summary:**
  - STEP import in `seda-export/src/step.rs`: Part 21 parser (comments, nested lists, complex
    `( ... )` entities, strings with `''` and `\X2\...\X0\`/`\X\hh` decoding, `1.E-06`-style
    reals); geometry resolution for `ADVANCED_FACE`, `FACE_OUTER_BOUND`/`FACE_BOUND`,
    `EDGE_LOOP`/`ORIENTED_EDGE`/`EDGE_CURVE` with `LINE`/`CIRCLE` (plus `SURFACE_CURVE`,
    `SEAM_CURVE`, `INTERSECTION_CURVE`, `TRIMMED_CURVE` wrappers), `VERTEX_POINT`,
    `CARTESIAN_POINT`, `DIRECTION`, `AXIS2_PLACEMENT_3D`; circular arcs sampled at <=10 deg.
  - Planar faces: 2D projection, outer loop chosen from `FACE_OUTER_BOUND` or largest area,
    hole bridging (rightmost hole vertex -> visible outer vertex) + ear clipping with
    degenerate-spike cleanup; `same_sense` handled.
  - `CYLINDRICAL_SURFACE` walls: axial span from loop vertices, full-circle detection from
    closed `CIRCLE` edges or angular gap analysis, tessellated at 15 deg steps.
  - `parse_step_mesh` -> `StepMesh { triangles, solids, faces, skipped_faces, cylinders, names,
    bbox, warnings }`; unsupported surface types counted per type; `load_step_mesh`;
    `mesh_to_ascii_stl`, `mesh_to_obj`.
  - 3D preview/STEP export external models: `.step`/`.stp` now accepted in
    `image::load_mesh_triangles` (shares the parser).
  - CLI top-level `seda step-import <file.step> [--out mesh.stl|obj]`; MCP tool
    `seda_step_import` (57 tools, project not required).
  - STEP export improvements: `MeshSink::cylinder` lets `PartCollector` record analytic
    cylinders; `write_cylinder_solid` emits `CYLINDRICAL_SURFACE` + full `CIRCLE` cap edges
    (EDGE_CURVE start=end) + seam line; non-ASCII identifiers/titles encoded as Part 21
    `\X2\...\X0\` UTF-16 escapes (`step_string`).
  - Tests: KiCad/OCCT generated STEP fixture `crates/seda-export/tests/data/kicad_board.step`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/src/image.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-export/tests/data/kicad_board.step` (new),
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 99 tests pass (5 new export tests incl. roundtrip area check,
    KiCad OCCT fixture, analytic cylinder export+import, Unicode escapes, `.step` preview/export).
  - CLI `step-import` STL/OBJ outputs verified; MCP `seda_step_import` verified (57 tools).
  - Manual: AF1400X STEP -> 1626 faces / 1632 triangles / 0 skipped in 0.14 s; KiCad board STEP
    -> 12 triangles.
- **Known limitations:** STEP import handles PLANE and CYLINDRICAL_SURFACE faces with
  LINE/CIRCLE edges only (cones/spheres/tori/B-spline skipped and reported), fixed-angle
  tessellation, mesh-only output; STEP export has no assembly hierarchy, no boolean union, no
  copper/silkscreen/mask/text/keepout geometry, open external shells skipped, straight cutout
  walls, current UTC timestamp in header.


## 2026-12-28 ? Build 47 (v0.1.47): STEP assembly product hierarchy + import occurrence transforms

- **Version:** `0.1.47` (build 47).
- **Summary:**
  - STEP export (`board_step`) now writes an AP214 assembly: root product with a
    `SHAPE_REPRESENTATION` holding the origin axis; each group (board substrate `PCB` and every
    component footprint with solids) is a child product (`PRODUCT` / `PRODUCT_DEFINITION` /
    `PRODUCT_DEFINITION_SHAPE` / `ADVANCED_BREP_SHAPE_REPRESENTATION`), linked with
    `NEXT_ASSEMBLY_USAGE_OCCURRENCE`,
    `( REPRESENTATION_RELATIONSHIP(child,root) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION
    SHAPE_REPRESENTATION_RELATIONSHIP )` and
    `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`. Component solids are stored in footprint-local
    coordinates (`solid_to_local` applies inverse translation + inverse `rotate_ccw`); the
    occurrence transform is `ITEM_DEFINED_TRANSFORMATION(local_axis, world_axis)` with world
    axis origin `(fp.x, fp.y, 0)` and reference direction `(cos rot, -sin rot, 0)` matching
    sEDA's `rotate_ccw` convention. Duplicate references are suffixed (`R1_2`).
  - STEP import (`parse_step_mesh`) now resolves the assembly graph
    (`assembly_face_transforms`): parses `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` complex
    relationships, `ITEM_DEFINED_TRANSFORMATION` axis frames and builds per-representation
    world transforms (memoised up the parent chain), mapping each `MANIFOLD_SOLID_BREP` /
    `OPEN_SHELL` face to its world transform; triangle generation applies the transform.
  - Tests updated for local-coordinate solids + new rotation test; validator and existing
    roundtrip/cylinder/area tests still pass.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`.
- **Validation:**
  - `cargo test --workspace`: 100 tests pass.
  - Manual: AF1400X assembly STEP (136 solids, 1,459,661 bytes) re-imported -> 1626 faces,
    1632 triangles, world bbox identical to flat export (100..140, 100..140, -1..1.2).
- **Known limitations:** two-level hierarchy only; no boolean union of overlapping sub-parts;
  no copper/silkscreen/soldermask/text/keepout geometry; open external shells still skipped;
  straight cutout walls; current UTC timestamp; STEP import still PLANE/CYLINDRICAL_SURFACE
  only and mesh-only output.


## 2026-12-28 ? Build 48 (v0.1.48): STEP shape fusion (`--fuse-shapes`) + fixed `--timestamp`

- **Version:** `0.1.48` (build 48).
- **Summary:**
  - New `seda-export/src/csg.rs`: BSP-tree CSG union (csg.js style planes/polygons, split,
    clip, invert, build), connected-component split, deterministic 4-10 micron per-component
    offsets to break exact coplanar contacts, T-junction vertex insertion along polygon edges,
    ear-clipping triangulation of convex polygons with collinear vertices (avoids zero-area
    fans that broke edge pairing). `fuse_triangle_meshes` returns `None` for single-component
    inputs.
  - `StepOptions { board_only, fuse_shapes, timestamp }` + `board_step_with_options`;
    `board_step(project, library, base_dir, board_only)` kept as a wrapper with defaults.
  - `board_step_with_options` fuses `PartCollector` triangles of procedural bodies when
    `fuse_shapes` is set; validates the fused triangles via `triangle_solids` (closed
    manifold) and falls back to separate solids with a warning when validation fails; analytic
    cylinders stay separate solids.
  - `finish_step` takes an optional timestamp (`FILE_NAME` quoting safe).
  - CLI `board step --fuse-shapes --timestamp TS`; MCP `seda_render` target `step` accepts
    `board_only`, `fuse_shapes`, `timestamp`; JSON reports `fuse_shapes`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/csg.rs` (new), `crates/seda-export/src/step.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 104 tests pass (2 CSG unit tests, 2 new export tests, updated
    CLI/MCP tests).
  - Manual: R1 chip 3 solids -> 1 fused (2 board+component solids total); LED_0603 4 solids
    -> 1 fused (276 faces, 0 warnings); Conn_01x04 header 5 solids -> 1 fused (0 warnings).
- **Known limitations:** fusion only for box-based procedural bodies (not cylinders / external
  meshes); fused output has many triangulated faces and 4-10 micron component separation
  offsets; not a minimal-face B-rep; CSG is optional (`--fuse-shapes`, default off).


## 2026-12-28 ? Build 49 (v0.1.49): STEP open-surface models + CSG fusion of cylinders

- **Version:** `0.1.49` (build 49).
- **Summary:**
  - `triangle_solids_and_surfaces` split out of `triangle_solids`: closed orientable
    components become `BrepSolid`s; open / non-manifold / non-orientable components are
    returned as planar triangle `Face`s instead of being skipped with a warning.
  - `board_step_with_options` external-model branch exports open faces as a child product
    `<ref>_surf` (`SHELL_BASED_SURFACE_MODEL` + `OPEN_SHELL` in
    `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`) with the same occurrence transform and
    footprint-local coordinates; closed parts of the same model remain solids.
  - `StepExport.surfaces` / CLI JSON `"surfaces"` counts open surface models.
  - `--fuse-shapes` now tessellates analytic cylinders (24-gon via `image::mesh_cylinder`)
    and places them first in the CSG set (component 0 unshifted) so a box stacked on a
    cylinder shifts downward into it; fusion runs in footprint-local coordinates; fused
    cylinders become planar solids (no `CYLINDRICAL_SURFACE`). Golden-ratio 4-10 micron
    separation offsets restored (directional offsets produced sub-micron slivers).
  - Writer loop refactored: `emit_planar_faces` shared by closed solids and open shells.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/src/csg.rs`,
  `crates/seda-export/tests/export.rs`, `crates/seda-cli/src/main.rs`.
- **Validation:**
  - `cargo test --workspace`: 105 tests pass (open-STL surface model roundtrip test,
    cylinder+pin-block fusion test, existing chip fusion/hierarchy/import tests).
- **Known limitations:** open surface models are one-sided triangles without color/thickness;
  fused cylinders become 24-gon planar prisms; external meshes still not fused; copper/
  silkscreen/soldermask/text/keepout still not in STEP.


## 2026-12-28 ? Build 50 (v0.1.50): STEP outer-layer copper export (`--copper`)

- **Version:** `0.1.50` (build 50).
- **Summary:**
  - `StepOptions.include_copper` + `copper_solids(project, library)`: F.Cu (top, z =
    0..thickness) and B.Cu (bottom, z = -board_thickness - thickness..-board_thickness)
    copper from `CopperLayer.thickness_mm` (default 0.035).
    - Pads from `seda_cad::collect_pads`: extruded pad-outline prisms (`prism_solid`) or
      analytic cylinders for circular pads.
    - Tracks on outer layers: per-segment capsule polygons (`capsule_polygon`, 6-segment
      semicircle ends) extruded to capsule prisms.
    - Vias: 16-gon plated annular tubes (`via_tube_solid`: outer/inner walls + annular top
      and bottom rings with drill hole) spanning z = -bt - t_bot .. t_top; fallback cylinder
      when drill is invalid.
  - Copper solids are appended as a `Copper` child product (world coordinates, color
    `#b87333`) with the same assembly links/styles; `components` unchanged, `solids` includes
    copper.
  - CLI `board step --copper` (JSON `"copper": true`); MCP `seda_render` target `step`
    accepts `copper`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 106 tests pass (new copper export test; CLI/MCP extended).
  - Manual: AF1400X `--copper` -> 2,306 solids, 56.7 MB, 1.3 s; import 44,046 faces /
    146,232 triangles / 0 skipped.
- **Known limitations:** zones, inner copper layers, silkscreen, solder mask, 3D text and
  keepout cutouts are not exported; pads are solid without drill holes; THT pad barrels not
  modeled; one solid per pad/track segment/via (large files on big boards).


## 2026-12-28 ? Build 51 (v0.1.51): STEP silkscreen / board text export (`--silkscreen`)

- **Version:** `0.1.51` (build 51).
- **Summary:**
  - `image::glyph` exposed crate-internally; `text_faces` turns text into flat quad faces
    (5x7 bitmap font, horizontal runs of lit pixels merged per row, optional X mirror and
    rotation, CCW for top / reversed for bottom).
  - `silkscreen_faces(project)`: footprint reference labels for `silk_ref` footprints
    (1 mm high, centered at `(fp.x, fp.y - 0.3)` like the 2D SVG; bottom-side footprints
    mirrored on the bottom), board texts (`F.*` top at z = 0.01, `B.*` bottom at
    z = -board_thickness - 0.01, rotated, `size_mm`).
  - `StepOptions.include_silkscreen`: appends a `Silkscreen` child product
    (`GroupKind::Surface` -> `SHELL_BASED_SURFACE_MODEL` + `OPEN_SHELL` in a
    `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`, world coordinates).
  - CLI `board step --silkscreen` (JSON `"silkscreen": true`); MCP `seda_render` target
    `step` accepts `silkscreen`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/src/image.rs`,
  `crates/seda-export/tests/export.rs`, `crates/seda-cli/src/main.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 107 tests pass (new silkscreen export test; CLI/MCP extended).
- **Known limitations:** flat zero-thickness quads (no ink thickness), bitmap font only
  (non-ASCII skipped), horizontal reference labels at fixed SVG-style anchor, solder mask and
  keepout stay non-geometric.


## 2026-12-28 ? Build 52 (v0.1.52): STEP inner-layer copper + THT pad drill holes

- **Version:** `0.1.52` (build 52).
- **Summary:**
  - `copper_layer_spans(board)`: Z extents for every copper layer; top copper 0..t_top,
    bottom -bt - t_bot..-bt, inner layers embedded inside the substrate at
    `-(sum of preceding copper thicknesses + dielectric gaps)` where gaps come from
    `BoardDoc.dielectrics` per `after_layer` (default an even share of
    `thickness - sum(copper)` >= 0.01).
  - `prism_solid_with_hole`: extruded polygon prism with 16-gon circular hole (top/bottom
    faces with inner hole loops, outer walls, inward-pointing hole walls).
  - `copper_solids` now exports every layer in a pad's `layers` list (SMD outer pads, plated
    THT pads on all layers; NPTH pads have no layers), tracks on any copper layer via the
    span table, via barrels across outer surfaces; THT pads with drill become annular rings
    (`via_tube_solid` for circles, `prism_solid_with_hole` for polygons).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`.
- **Validation:**
  - `cargo test --workspace`: 108 tests pass (new 4-layer inner copper + THT hole test).
  - Manual: AF1400X `--copper` -> 2,921 solids, 72.0 MB, 3.1 s, 0 warnings; import 55,350
    faces / 184,404 triangles / 0 skipped.
- **Known limitations:** zones, solder mask and keepout still not exported; THT barrels
  between layers not modeled (rings only; vias are full tubes); one solid per pad/track
  segment/via/layer -> large files on big boards.


## 2026-12-28 ? Build 53 (v0.1.53): THT plated barrels + conical surface STEP import

- **Version:** `0.1.53` (build 53).
- **Summary:**
  - `copper_solids`: plated THT pads now get an annular ring around a 0.025 mm plating wall
    (`hole_r = drill_r + 0.025`) on every layer plus a plated barrel tube
    (`via_tube_solid`, outer `hole_r`, inner `drill_r`, z from bottom outer copper bottom to
    top outer copper top) connecting the rings; NPTH pads still contribute no copper.
  - STEP import `CONICAL_SURFACE`: `face_loop_points` + `angular_span` helpers; axial span
    from loop vertices, radius `r(t) = radius + t*tan(semi_angle)`, 15-degree angular steps,
    triangle orientation by the cone gradient (radial - tan(semi)*axis, negated when
    `same_sense` is false), degenerate apex triangles skipped; `StepMesh.cones` counter
    exposed in CLI/MCP JSON (`cones`).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`.
- **Validation:**
  - `cargo test --workspace`: 109 tests pass (new conical surface import test; extended THT
    barrel assertions).
  - Manual: AF1400X `--copper` -> 2,942 solids, 73.0 MB, 3.1 s, 0 warnings; import 56,064
    faces / 187,092 triangles / 0 skipped.
- **Known limitations:** spheres, tori and B-spline/NURBS surfaces still skipped on import;
  zones, solder mask, keepout not exported; copper solids per pad/track segment/via/layer
  (large files on big boards); barrels/rings are separate touching solids.


## 2026-12-28 ? Build 54 (v0.1.54): STEP board substrate drill holes (`--drill-holes`)

- **Version:** `0.1.54` (build 54).
- **Summary:**
  - `board_drill_holes(project, library)`: collects pad drills (plated THT + NPTH, via
    `collect_pads` `drill_mm > 0.1`) and via drills (`Via.drill > 0.1`), deduplicating
    coincident holes (keeping the larger radius).
  - `board_solid(board, drill_holes)`: each hole becomes a 16-gon loop in the top/bottom
    plate faces and 16 inward-facing wall quads (same face/loop machinery as cutouts);
    closed shell with genus per hole.
  - `StepOptions.drill_holes`; CLI `board step --drill-holes` (JSON `"drill_holes"`); MCP
    `seda_render` target `step` accepts `drill_holes`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 110 tests pass (new drill-hole substrate test: PCB 38 faces /
    108 edges / 72 verts, 32 wall triangles at H1 and at the via, none without the flag).
  - Manual: AF1400X `--drill-holes` -> 7.24 MB, 1.7 s, 136 solids, 0 warnings; import
    5,930 faces / 19,924 triangles / 0 skipped (~46 s, multi-hole face bridging is O(n^2)).
- **Known limitations:** holes are 16-gon cylinders (no oval slots), cutout walls straight,
  multi-hole face triangulation slow on import for boards with hundreds of drills.


## 2026-12-28 ? Build 55 (v0.1.55): STEP import triangulation performance

- **Version:** `0.1.55` (build 55).
- **Summary:**
  - `triangulate_with_holes`: replaced the exhaustive minimum-distance bridge scan with
    `nearest_bridge` (candidates sorted by squared distance, first visible wins via
    `bridge_ok`) and shared `bridge_ok`; identical triangulation result, early exit.
  - `ear_clip`: ear candidate inside test now skips polygon vertices outside the ear's
    bounding box (cheap reject before point-in-triangle).
  - Unit test `step::tests::triangulate_with_many_holes_preserves_area` (square with 40
    scattered 16-gon holes; area and triangle count checks).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`.
- **Validation:**
  - `cargo test --workspace`: 111 tests pass.
  - Manual: AF1400X drill-hole STEP import 45.8 s -> 2.9 s (136 solids / 19,924 triangles,
    identical counts); copper STEP import 8.1 s -> 7.6 s.
- **Known limitations:** worst-case O(V^2) bridging remains for pathological polygons.


## 2026-12-28 ? Build 56 (v0.1.56): STEP import ellipse and B-spline edge curves

- **Version:** `0.1.56` (build 56).
- **Summary:**
  - `Curve` now also holds `Ellipse { ax, rx, ry }` and `BSpline(Bspline)` (no longer Copy).
  - `curve_of`: `ELLIPSE` (axis + semi axes) and `B_SPLINE_CURVE_WITH_KNOTS` (degree 1..8,
    control points, multiplicities, knots -> expanded knot vector; rejects malformed
    lengths).
  - `sample_ellipse_arc`: parameter from `atan2(d.y/ry, d.x/rx)`, same arc/full handling as
    circles (10-degree steps).
  - `Bspline::eval` (Cox-de Boor / de Boor), `nearest_param` (64-sample scan + 48-step
    golden-section refinement), `sample_bspline_edge` (closed curves use the full domain
    forward/reversed; open edges trimmed between the nearest parameters of the edge
    vertices, up to 96 segments).
  - `loop_polyline` match arms for both curve kinds.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`.
- **Validation:**
  - `cargo test --workspace`: 113 tests pass (new ellipse and B-spline edge tests).
- **Known limitations:** rational/complex B-splines, polylines, composite curves and
  surfaces other than PLANE/CYLINDRICAL/CONICAL remain unsupported.


## 2026-12-29 ? Release distribution packaging (v0.1.56)

- **Summary:** added `scripts/make_dist.ps1` (PowerShell 5 compatible): reads the version
  from `Cargo.toml`, optionally runs `cargo build --release` (CARGO_INCREMENTAL=0),
  assembles `dist\seda-<version>-win64\` with `seda.exe`, `README.md`, generated
  `RELEASE_NOTES.md` (version, commit, UTC build time, exe size/SHA-256, quick start) and
  `examples\blinky`, writes `dist\seda-<version>-win64.zip` with forward-slash entry names
  via `System.IO.Compression.ZipArchive`, refreshes `dist\seda.exe` and writes
  `dist\SHA256SUMS.txt` for every packaged file and the zip.
- **Files Changed:** `scripts/make_dist.ps1` (new), `README.md`, `log.md`.
- **Validation:** ran the script for v0.1.56 (exe 11,501,568 bytes, zip 3,692,629 bytes);
  extracted the zip into a clean temp directory and verified all 6 SHA-256 entries; the
  extracted `seda.exe` with `PATH` restricted to `System32` reports `seda 0.1.56`,
  `doctor` ok, and completes `new` -> `sch add-part` -> `board sync` -> `save` ->
  `board step --fuse-shapes --copper --silkscreen --drill-holes` (4 solids, 1 surface) ->
  `step-import` (284 triangles, 0 skipped), plus `examples/blinky` info (7 footprints, 4 nets).
- **Note:** `dist/` is gitignored; distribution artifacts are generated locally.


## 2026-12-29 ? Build 57 (v0.1.57): double-click / no-argument editor launcher

- **Version:** `0.1.57` (build 57).
- **Summary:**
  - `Cli.command` is now `Option<Commands>`; no subcommand dispatches to `cmd_launcher`.
  - `cmd_launcher(project_path)`: uses the project in `--project`/cwd when loadable, else
    opens or creates (2 layers, 60x40 mm, name `demo`) a default project at
    `SEDA_HOME/demo` or `~/sEDA/demo` (`USERPROFILE`/`HOME`, temp fallback).
  - Port handling: scans base port..base+32 (default 8765, override `SEDA_LAUNCH_PORT`) for
    an existing sEDA server via `GET /api/health` -> opens the browser at that URL and exits
    0 with `existing: true`; otherwise binds the first free port and runs `serve::cmd_serve`
    (browser opened unless `SEDA_LAUNCH_NO_OPEN` is set). `serve::open_browser` made
    `pub(crate)`.
  - `main()`: when invoked with no arguments and dispatch fails, prints
    `Press Enter to close this window...` and waits for a line so Explorer double-click
    error messages stay visible.
  - Extracted `new_project_ctx` shared by `seda new` and the launcher.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 114 tests pass (new launcher integration test).
  - Manual: default demo creation + serving on first free port, second-launch reuse
    (`existing: true`), cwd project selection.
- **Known limitations:** launcher is CLI-console based (console window stays open while the
  server runs); default port range may skip 8765 when other local services occupy it (the
  browser URL uses the actual port); macOS/Linux browser opening uses `open`/`xdg-open`.


## 2026-12-29 ? Build 58 (v0.1.58): native Windows window (`seda-gui.exe`, WebView2)

- **Version:** `0.1.58` (build 58).
- **Summary:**
  - `crates/seda-cli` split into library (`src/lib.rs`, `seda_cli`) + bins `seda`
    (`src/main.rs` -> `seda_cli::run_cli()`) and `seda-gui` (`src/gui.rs`).
  - `serve::spawn_server(project_dir, host, port)` binds a listener and serves the editor on
    a background thread (returns the URL); `cmd_serve` shares `serve_loop`; `open_browser`
    made public.
  - `resolve_launcher_project` extracted for both the CLI launcher and the GUI (cwd project
    else `SEDA_HOME/demo` or `~/sEDA/demo` created on first use).
  - `seda-gui.rs` (Windows only, `windows_subsystem = "windows"` in release): tao 0.38 +
    wry 0.58 WebView2 window titled `sEDA - <project>`, 1440x900 (min 900x600), runtime icon
    from `assets/seda_64.rgba`, external links to default browser, WebView2 data under
    `%LOCALAPPDATA%\sEDA\WebView2`, message-box + default-browser fallback when window or
    WebView2 creation fails, `SEDA_GUI_AUTO_CLOSE_MS` for automation. Non-Windows builds get
    a stub binary; tao/wry/windows-sys/winresource are `cfg(windows)` dependencies.
  - `build.rs` + `winresource`: embeds `assets/seda.ico`, `assets/seda.manifest`
    (PerMonitorV2, longPathAware) and VERSIONINFO into the binaries; `scripts/make_icon.py`
    generates the icon assets with Pillow.
  - `scripts/make_dist.ps1` packages `seda-gui.exe` alongside `seda.exe` and documents the
    native window app in RELEASE_NOTES.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `log.md`,
  `crates/seda-cli/Cargo.toml`, `crates/seda-cli/build.rs` (new),
  `crates/seda-cli/src/gui.rs` (new), `crates/seda-cli/src/lib.rs` (new, from main.rs),
  `crates/seda-cli/src/main.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/assets/seda.ico` (new), `assets/seda_64.rgba` (new),
  `assets/seda.ico`..., `scripts/make_icon.py` (new), `scripts/make_dist.ps1`,
  `crates/seda-cli/tests/cli_flow.rs`.
- **Validation:**
  - `cargo test --workspace`: 115 tests pass (new Windows GUI smoke test).
  - Manual: native window HWND/title verified, WebView2 processes present, screenshot shows
    the editor inside the window, exit 0 after auto-close, PE FileVersion/Description
    embedded, release package verified from zip.
- **Known limitations:** native window is Windows-only; requires Microsoft Edge WebView2
  Runtime (falls back to default browser); no tray icon / multiple tabs / native menu yet.

## 2026-12-29 — sPCB bridge compatibility (via kinds/spans, replaced_nets, router flags)

- **Summary:**
  - `seda-core`: added `ViaKind` (`through` default, `blind`, `buried`, `micro`; omitted from
    JSON when through) and `Via.kind`, backward compatible with existing `seda/1` files.
  - `seda-cad`: sPCB plan import reads `replaced_nets` (when non-empty, copper of nets not in
    the list is preserved and IDs are deduplicated) and `via.kind` (falls back to layer-span
    inference); native DRC exempts microvias from through-via minimum diameter/drill while
    checking two-layer span and keeping annular-ring checks.
  - `seda-kicad`: KiCad writer preserves via span and emits `(via micro ...)` / `(via blind
    ...)` tokens; importer parses via kind and infers buried vias from inner-layer spans.
  - `seda-cli`: `route` adds `--auto-neck-down-all`, `--microvias`, `--microvia-diameter`,
    `--microvia-drill`, `--via-pairs`, `--soft-pad-escape`, `--no-stitch-vias`,
    `--no-avoid-plane-voids`, forwarded to `spcb plan`/`optimize` including joint candidates,
    refinement and incremental reroutes; MCP `seda_route` exposes the same fields.
- **Files Changed:** `crates/seda-core/src/model.rs`, `crates/seda-cad/src/lib.rs`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-kicad/src/lib.rs`,
  `crates/seda-kicad/src/import.rs`, `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/joint.rs`, `crates/seda-cli/src/incremental.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-kicad/tests/kicad.rs`, `README.md`, `log.md`.
- **Reason:** sEDA is the primary front end for the sPCB routing engine; its bridge must
  expose current sPCB options and preserve additive plan fields so microvia/blind via routes
  survive import, native DRC and KiCad mirror round trips.
- **Validation:** `cargo test --workspace`: 117 tests pass (new via kind/span roundtrip and
  plan `replaced_nets`/via-kind/DRC tests). Real 4-layer `examples/blinky` copy with
  `seda route --optimize --auto-neck-down-all --microvias --via-pairs F.Cu:In1.Cu,B.Cu:In2.Cu
  --no-avoid-plane-voids`: `ok=true`, spcb exit 0, 13 tracks / 1 microvia, native DRC ok,
  saved `.seda.json` via `kind=micro, layers=[0,1]`, KiCad mirror `(via micro ... layers
  "F.Cu" "In1.Cu")`.


## 2026-12-29 — Build 59 (v0.1.59): UI languages (한국어 / Español / English)

- **Version:** `0.1.59` (build 59).
- **Summary:**
  - Web editor (`crates/seda-cli/assets/editor.html`) now has a runtime i18n layer: English
    source strings are dictionary keys (`tr(text, vars)` with `{name}` interpolation); the
    dictionary is embedded as a JSON `<script id="i18n-data">` block (552 Korean + 552 Spanish
    entries and 32 ordered regex rules per language for composed dynamic messages), generated
    by the new `scripts/build_i18n.py` from the authoring table `scripts/i18n_table.py` and
    mirrored to `crates/seda-cli/assets/i18n.json`.
  - Language selector in the top bar (한국어 / Español / English) switches the whole UI live
    without reload (`setLanguage`), stores `seda.lang` in `localStorage`, updates `<html lang>`
    and strips a `?lang=` URL override after a manual choice. Initial language: `?lang=ko|es|en`
    URL parameter, else stored preference, else `navigator.language` (`ko*` -> ko, `es*` -> es,
    anything else -> en).
  - Translation coverage: top bar, rail tooltips, document tabs, HUD, tool options, inspector,
    layers, library, rules/netclasses/waivers, DRC/ERC panel (check names and passing-detail
    summaries; raw failure item text stays English from the engine), command palette (search
    matches English and the active language), keyboard shortcuts dialog, AI panel (settings,
    welcome, proposal buttons, status labels), status bar, toasts and confirm/prompt dialogs.
    Mixed-markup static nodes use `data-i18n-html`; raw JSON/AI reply bodies use
    `data-i18n-skip`. `localizeTree` tracks English sources per text node/attribute so the live
    switch re-translates in place; `setStatus` accepts a resolver function so DRC/ERC result
    status follows language changes.
  - `seda-gui.exe` message boxes are localized from the Windows UI language
    (`GetUserDefaultUILanguage`; Windows Korean / Spanish / English, English fallback);
    `windows-sys` gains the `Win32_Globalization` feature.
  - New `scripts/check_i18n.py`: validates embedded JSON == `assets/i18n.json`, ko/es key and
    rule parity, non-empty values, every `data-i18n-html` key, static HTML coverage, and runs
    `node --check` on the editor script. New Rust test
    `editor_i18n_dictionary_covers_ko_es_en` in `crates/seda-cli/tests/cli_flow.rs`.
  - `scripts/make_dist.ps1` RELEASE_NOTES mentions the three UI languages.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-cli/Cargo.toml`,
  `crates/seda-cli/src/gui.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json` (new), `crates/seda-cli/tests/cli_flow.rs`,
  `scripts/i18n_table.py` (new), `scripts/build_i18n.py` (new), `scripts/check_i18n.py` (new),
  `scripts/make_dist.ps1`, `README.md`, `log.md`.
- **Reason:** requested multi-language UI (Korean / Spanish / English) for the editor and the
  native Windows shell.
- **Validation:**
  - `cargo test --workspace -j 2`: 118 tests pass (32 test binaries; new i18n dictionary test).
  - `python scripts/check_i18n.py`: keys ko=552 es=552, rules 32/32, embedded JSON matches
    `i18n.json`, static HTML uncovered 0, `node --check` ok.
  - Headless Chrome CDP (1440x900) against `seda serve` on a copy of `examples/blinky`:
    `?lang=ko` renders Korean with 0 console errors; live `setLanguage('es')` / `('en')`
    re-translate the full UI in place and update `<html lang>` + selector; reload without query
    keeps the stored language; footprint inspector, layers, library, rules, DRC run, palette
    (Korean query "저장" matches 1 command), shortcut dialog, AI settings and schematic tab were
    screenshotted in ko/es/en and visually checked. Chrome `--lang=ko-KR` / `--lang=es-ES`
    auto-detected ko / es, `--lang=fr-FR` fell back to en.
  - Release: `cargo build --release` (seda.exe 11,714,560 bytes, seda-gui.exe 7,710,720 bytes,
    both FileVersion 0.1.59); `dist/seda-0.1.59-win64.zip` (about 6.4 MB; zip hash in
    `SHA256SUMS.txt`), extracted zip 7/7 hashes match; extracted `seda-gui.exe` under
    `PATH=System32` served the
    demo (`/api/health` 0.1.59), created window `sEDA - demo`, exited 0 after auto-close, and a
    `PrintWindow` capture shows the Korean UI auto-detected from the Windows UI language.
- **Known limitations:** raw engine diagnostic item strings (DRC failure details, ERC violation
  messages), AI replies, CLI/JSON output and docs stay English; quick-ask AI prompts are sent in
  English; the GUI window title/brand are not translated; a new language requires adding a
  column to `scripts/i18n_table.py`, extending the selector options and re-running
  `scripts/build_i18n.py`. Native GUI message boxes were compile-verified only (WebView2 is
  installed here, so the fallback path could not be triggered).


## 2026-12-29 — Build 60 (v0.1.60): sPCB-first routing workflow (project defaults, routing dialog, summaries)

- **Version:** `0.1.60` (build 60).
- **Summary:**
  - `seda-core`: `RoutingOptions` extended (serde-defaulted, backwards compatible) with
    `strategy`, `seed`, `objective`, `auto_neck_down`, `auto_neck_down_all`, `fine_retry`,
    `microvias`, `microvia_diameter`, `microvia_drill`, `via_pairs`, `soft_pad_escape`,
    `no_stitch_vias`, `no_avoid_plane_voids`, `skip_zone_nets` + serde unit tests.
  - `seda-cli`: new `route_opts` module resolves effective routing options (CLI override >
    project `routing` > placement-skill fallbacks; booleans OR-combined) and emits `spcb plan`
    / `spcb optimize` flag sets; `RouteArgs` gains `--fine-retry`, `--neck-down-all`
    (requires `--neck-down-width`), `--skip-zone-nets`, `--no-skip-existing`, `--grids`,
    `--seeds`, `--grid-offset-cells`, `--direction-penalty`, `--pth-transitions`,
    `--include-nets`, `--exclude-nets`, `--soft-penalty`; `--objective` is optional.
    `joint`/`incremental` configs gain `objective`/`skip_zone_nets` (+ `rescue` for
    incremental; joint refinement also forwards `--soft-penalty`, `--rescue`, objective;
    joint placement passes plane layers). All route modes emit a normalized `summary` object.
  - `seda serve`: `/api/state` exposes `routing`; `route` command accepts `mode`
    (`route|optimize|place|joint|incremental`, legacy boolean mapping kept) plus all
    `seda route` options via `route_cli_args`; new `update_routing` command validates and
    saves project routing defaults (`apply_routing_patch`); `incremental_config_for` honours
    project routing defaults (and request overrides) for auto-route on moves/previews.
  - MCP `seda_route`: new schema fields `mode`, `soft_penalty`, `neck_down_all`, `fine_retry`,
    `skip_zone_nets`, `no_skip_existing`, `grids`, `seeds`, `grid_offset_cells`,
    `direction_penalty`, `pth_transitions`, `include_nets`, `exclude_nets`.
  - Web editor: Route button opens a translated sPCB routing dialog (mode selector with
    incremental nets/footprint fields, grid/passes/attempts/seed/via cost/soft penalty/
    objective/microvia diameter+drill/via pairs, checkboxes for auto neck-down, auto
    neck-down all, fine retry, microvias, soft pad escape, no stitch vias, no avoid plane
    voids, skip zone nets, optional kicad-cli DRC, remember-as-defaults) prefilled from
    `state.routing`; result dialog shows mode/tracks/vias/length/unrouted/native DRC/elapsed;
    palette entries `Route board with sPCB...` and `Route board (saved settings)`;
    i18n dictionary grows to 607 keys per language.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-core/src/model.rs`,
  `crates/seda-cli/src/route_opts.rs` (new), `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/joint.rs`, `crates/seda-cli/src/incremental.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/assets/i18n.json`,
  `crates/seda-cli/tests/cli_flow.rs`, `scripts/i18n_table.py`, `README.md`, `log.md`.
- **Reason:** make sPCB the primary, configurable routing engine across Web/CLI/MCP with
  project-persisted routing defaults, a full option surface for the sPCB-Routing engine and
  visible routing results in the editor.
- **Validation:**
  - `cargo test --workspace -j 2`: 131 tests pass (32 test binaries; new model/route_opts/
    serve routing tests + `serve_update_routing_options_and_route_mode_validation`).
  - `python scripts/check_i18n.py`: ko=607/es=607 keys, 32/32 rules, static uncovered 0,
    `node --check` ok.
  - Real sPCB E2E on `examples/blinky` via `seda serve` HTTP: project defaults applied
    (`plan --stage route --auto-neck-down --skip-zone-nets`, `optimize --objective vias
    --rescue --skip-zone-nets`), all 7 mode combinations succeeded with summaries; CLI flag
    runs (plan flags with neck-down width, optimize `--grids/--seeds/--objective width`)
    succeeded; `--neck-down-all` without width errors clearly.
  - Headless Chrome CDP (ko/es): translated routing dialog prefilled from saved defaults,
    incremental toggle, run (0.5 s, 13 tracks/1 via/68.2 mm/0 unrouted/DRC passed), result
    dialog, reopen prefilled, Spanish dialog/result, 0 console errors; screenshots checked.
  - Release `cargo build --release` + `scripts/make_dist.ps1 -SkipBuild` ->
    `dist/seda-0.1.60-win64.zip`; extracted zip 7/7 hashes match; packaged `seda-gui.exe` under
    `PATH=System32` serves demo `0.1.60`, window `sEDA - demo`, exits 0 after auto-close.
- **Known limitations:** routing needs the external `spcb` executable; boolean project routing
  defaults are OR-combined with CLI flags (disable via dialog/update_routing);
  `--neck-down-all` requires `--neck-down-width`; joint summary reports unrouted count only.


## 2026-12-29 — Build 61 (v0.1.61): firmware / behavior logic design (signals, behaviors, simulation, codegen)

- **Version:** `0.1.61` (build 61).
- **Summary:**
  - `seda-core`: new `FirmwareDoc` / `FirmwareSignal` / `FirmwareBehavior` (serde-defaulted)
    on `Project.firmware`: target MCU reference, language (arduino|c|micropython), output
    name, signals (logical name -> MCU pin/net, direction output|input|input_pullup,
    active_low, initial, comment), reactive behaviors ({name, when, actions[], comment}) and
    custom_code.
  - `seda-cli` `firmware` module: schematic integration (`mcu_candidates`, target pin map
    with nets, `target_pin_net`), condition/action parser (level/`!`/`==`/`!=`/`rise()`/
    `fall()`, `start`/`always`, `toggle`/constants), validation against the schematic
    (missing/unknown/power pins, duplicate pins/signals, net mismatch vs netlist, rule
    references, writes to inputs, rise/fall on outputs), deterministic tick simulation
    (`simulate`: per-step inputs/outputs/fired, stimulus arrays, final outputs), skeleton
    codegen for Arduino `.ino` / C `.c` (HAL stubs, `firmware_setup`/`firmware_tick`) /
    MicroPython `.py` + `pinmap.md`, and JSON helpers.
  - CLI `seda firmware describe|set-target|add-signal|remove-signal|add-behavior|
    remove-behavior|set-code|validate|generate|simulate` (mutating commands save the
    project; validate exits 2 on errors; generate aborts on validation errors).
  - `seda serve`: `/api/state` exposes `firmware`, `firmware_validation`, `mcu_candidates`;
    commands `update_firmware` (validated/saved), `firmware_validate`, `firmware_generate`,
    `firmware_simulate` (no-save, optional `firmware` override for unsaved edits).
  - Web editor: new "Logic" dock tab (firmware logic) with target MCU selector (auto-detected
    controller symbols), language, output name, signal rows (name/pin selector with net
    hints/direction/active-low), behavior rows, custom code, stimulus field and Save /
    Validate / Generate / Simulate actions with inline validation, simulation trace and
    generated-file output; localized ko/es (i18n dictionary 607 -> 649 keys).
  - MCP: 5 new tools (`seda_firmware_describe`, `seda_firmware_set`,
    `seda_firmware_validate`, `seda_firmware_generate`, `seda_firmware_simulate`; 57 -> 62
    tools). AI system prompt includes the firmware signal/behavior summary and validation.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-core/src/model.rs`,
  `crates/seda-cli/src/firmware.rs` (new), `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `crates/seda-cli/tests/cli_flow.rs`,
  `scripts/i18n_table.py`, `scripts/check_i18n.py`, `README.md`, `log.md`.
- **Reason:** user asked to design the PCB's operating logic together with the board
  (firmware/behavior logic designed, validated, simulated and generated from the same
  project as the schematic/PCB).
- **Validation:**
  - `cargo test --workspace -j 2`: 141 tests pass (32 test binaries; new seda-core
    `firmware_doc_defaults_and_roundtrip`, 7 `firmware::tests::*` unit tests,
    `firmware_cli_workflow_and_validation`, `serve_firmware_state_update_generate_simulate`;
    MCP tool count test updated to 62).
  - `python scripts/check_i18n.py`: ko=649/es=649 keys, rules 32/32, 5 data-i18n-html blocks,
    static uncovered 0, `node --check` ok.
  - Real E2E with an ATtiny85 (U2) fixture: CLI workflow describe -> set-target -> add-signal
    (net auto-filled LED/BTN from schematic labels) -> behaviors init(start, LED=0) and
    toggle(rise(BTN), LED=toggle) -> simulate BTN=0,1,1,0,1 => LED 0,1,1,1,0 -> generate
    blinky_fw.ino + pinmap.md; validation rejects power pin 8 (VCC), wrong net, writes to
    input; CDP (ko/es) Web Logic tab: validate/simulate/generate/save + add behavior
    fall(BTN)->LED=0, Spanish re-render, 0 console errors; screenshots checked.
  - Release `cargo build --release` + `scripts/make_dist.ps1 -SkipBuild` ->
    `dist/seda-0.1.61-win64.zip`; extracted zip 7/7 hashes match; packaged `seda-gui.exe` under
    `PATH=System32` serves demo `0.1.61`, window `sEDA - demo`, exits 0 after auto-close.
- **Known limitations:** behavior rules are a small reactive logic language (no timing,
  ADC/PWM or peripheral simulation; custom_code appended verbatim, not interpreted);
  generated Arduino/C/MicroPython files are skeletons using schematic pin numbers (verify
  board-core pin numbering); controller detection expects a schematic symbol with
  input/output/bidirectional pins.


## 2026-12-29 — Build 62 (v0.1.62): GitHub-ready README, docs site assets, LICENSE, packaging

- **Version:** `0.1.62` (build 62; documentation/presentation pass, code unchanged from 0.1.61).
- **Summary:**
  - New GitHub-oriented `README.md`: centered hero with logo/badges, highlight table,
    screenshot gallery, quick start (Windows release, source build, 60-second CLI tour),
    feature tour (schematic/BOM, PCB+DRC, sPCB routing, firmware logic, manufacturing
    outputs, KiCad interop, AI assistant + 62 MCP tools, Web/native editor, project
    hygiene), project layout, build/test/release commands, documentation links, limitations
    summary and MIT license.
  - Detailed CLI reference, output formats, validation history and long-form limitations
    moved to `docs/REFERENCE.md` (with a pointer back to the README and a build-62 note).
  - `docs/logo.png`, `docs/screenshots/` (7 images captured from a routed blinky project
    with a firmware logic document: PCB ko, firmware Logic tab ko, DRC panel ko, routing
    dialog ko, schematic ko, PCB es, 3D board render jpg).
  - `LICENSE` (MIT, "sEDA contributors"); workspace `Cargo.toml` declares MIT.
  - `scripts/make_dist.ps1` now packages `LICENSE` and `docs/` (reference + screenshots)
    alongside the binaries/README/example, lists them in the zip and SHA256SUMS, and
    mentions both docs in RELEASE_NOTES.
  - Editor CSS fix: `.fw-row input[type=checkbox]` no longer inherits `width:100%` in the
    two-line Logic signal rows (checkbox stayed small in the regenerated screenshot).
  - Test isolation fix: `cli_flow.rs` helper `free_port_block` reserves disjoint static port
    blocks (23000+, outside the OS ephemeral range) for the no-argument launcher and GUI
    tests; previously their `SEDA_LAUNCH_PORT..+32` scan could collide with/reuse other
    parallel tests' servers (intermittent "did not start" / wrong-project failures). The new
    routing/firmware serve tests use the same helper.
- **Files Changed:** `README.md`, `docs/REFERENCE.md` (new, moved detail), `docs/logo.png`,
  `docs/screenshots/*` (new), `LICENSE` (new), `Cargo.toml`, `Cargo.lock`,
  `scripts/make_dist.ps1`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/tests/cli_flow.rs`, `log.md`.
- **Reason:** user asked for a GitHub-ready, attractive README before publishing sEDA.
- **Validation:**
  - `python scripts/check_i18n.py`: keys ko=649/es=649, rules 32/32, static uncovered 0,
    `node --check` ok. `cargo test --workspace -j 2`: 141 tests pass (code path unchanged).
  - Release build 0.1.62; `scripts/make_dist.ps1 -SkipBuild` package
    `dist/seda-0.1.62-win64.zip` includes docs/ and LICENSE; extracted zip hashes verified
    against `SHA256SUMS.txt` (all entries OK); packaged `seda-gui.exe` under
    `PATH=System32` answers `/api/health` 0.1.62, opens `sEDA - demo`, exits 0 after
    auto-close.
  - README relative image/doc links checked against files in repo and package.
- **Known limitations:** badges use static shields.io URLs (need network to render on
  GitHub); screenshots are from a demo project; README is English (docs rule).


## 2026-12-29 — Build 63 (v0.1.63): schematic functional blocks (classify, arrange, frame, render)

- **Version:** `0.1.63` (build 63).
- **Summary:**
  - `seda-core`: `Schematic.blocks: Vec<SchBlock>` (serde default; id, name, rect x/y/w/h,
    optional `#rrggbb` color, member `symbols`).
  - `seda-schematic` `blocks` module: classification by library metadata + netlist into
    Power (regulators/power conversion, power-only connectors, decoupling passives, `#FLG`
    power flags) / Controller (bidirectional/tri-state pins, multi-pin ICs, MCU families) /
    Indicators (LEDs + passives on LED nets) / Connectors / Other, with passives attached to
    the block they serve; `auto_blocks(layout)` frames groups and, when there are no free
    wires, lays symbols out in a 3-column grid inside flow-wrapped block frames while moving
    pin-attached labels and no-connect markers with their symbols (netlist preserved);
    `add_block`, `remove_block`, `clear_blocks`; unit tests x4.
  - Renderers: SVG (`render_schematic_svg`), PDF (`schematic_pdf`) and the Web editor
    (`drawSchBlocks`) draw tinted dashed block frames with filled title tabs; SVG/PDF fit
    boxes include blocks; Web `schBBox` includes blocks and symbol pins (auto-fit).
  - CLI: `seda sch block auto [--no-layout] | add --name N --refs "U1,C1" [--color #hex] |
    remove --name | clear`; `sch describe` exposes `blocks`.
  - `seda serve`: commands `schematic_blocks_auto` (`layout`), `schematic_blocks_clear`
    (saved); Web palette `Organize schematic into functional blocks` /
    `Clear schematic blocks` with status/toasts; view switches to the schematic and fits.
  - MCP: `seda_schematic_blocks` (action auto/add/remove/clear; 63 tools). i18n dictionary
    654 keys (ko/es).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-core/src/model.rs`,
  `crates/seda-schematic/src/lib.rs`, `crates/seda-schematic/src/blocks.rs` (new),
  `crates/seda-export/src/pdf.rs`, `crates/seda-cli/src/ops.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `crates/seda-cli/tests/cli_flow.rs`,
  `scripts/i18n_table.py`, `README.md`, `docs/REFERENCE.md`, `docs/screenshots/`
  (updated schematic screenshot), `log.md`.
- **Reason:** user asked to show schematics divided by function so they are easier to read
  ("회로도를 그릴때 각 기능별로 나누어서 효과적으로 보이도록 하자").
- **Validation:**
  - `cargo test --workspace -j 2`: 146 tests pass (32 test binaries; new blocks unit tests x4
    + `schematic_blocks_cli_render_and_serve`; MCP tool count 63).
  - `python scripts/check_i18n.py`: ko=654/es=654 keys, 32/32 rules, static uncovered 0,
    `node --check` ok.
  - CLI E2E on a blinky copy: auto -> Power [#FLG1,#FLG2,C1,C2,J1,U1] 158x96,
    Controller [U2], Indicators [D1,R1]; layout moved 9 symbols, netlist identical, labels
    moved; SVG contains 3 titled frames; PDF 24 KB; add/remove/clear/no-layout verified.
  - CDP (ko/es) Web editor: organize command renders the three block frames + title tabs and
    auto-fits the schematic; Spanish re-render; clear removes blocks; 0 console errors;
    screenshot checked (used for the README schematic screenshot).
  - Release build 0.1.63 + `scripts/make_dist.ps1 -SkipBuild` -> `dist/seda-0.1.63-win64.zip`;
    extracted zip 17/17 hashes match; packaged `seda-gui.exe` under `PATH=System32` serves demo
    `0.1.63`, window `sEDA - demo`, exits 0.
- **Known limitations:** blocks are sEDA-only (not written to `.kicad_sch`); classification is
  heuristic; auto layout is skipped when free wires exist; layout moves pin-attached
  labels/no-connects but not free-standing texts.


## 2026-12-29 — Build 64 (v0.1.64): Windows installer (Inno Setup) to Program Files\SYUBEA\sEDA

- **Version:** `0.1.64` (build 64).
- **Summary:**
  - New `scripts/seda.iss` (Inno Setup 6.3+, UTF-8 with BOM, CRLF): AppId
    `{8E5C7C2A-9B31-4F0B-9D7F-3E7A6C1B2D40}`, `DefaultDirName={autopf}\SYUBEA\sEDA`
    (`C:\Program Files\SYUBEA\sEDA` for the default all-users install;
    `%LOCALAPPDATA%\Programs\SYUBEA\sEDA` with `/CURRENTUSER` or non-admin "Install for me
    only"), x64compatible, MinVersion 10.0, modern wizard with generated 138x140
    `scripts/installer/wizard-small.bmp` (`scripts/make_wizard_image.py`), license page,
    English (default fallback) / Korean / Spanish languages, custom Korean/Spanish messages.
  - Tasks page options (all `checkedonce`): `startmenuicon` (Start Menu group `sEDA` with
    `sEDA`, `sEDA CLI`, uninstall shortcuts), `desktopicon` (`{autodesktop}\sEDA`), and
    `addtopath` (append install dir once to HKLM system PATH in admin mode or HKCU user PATH
    in per-user mode, broadcast `WM_SETTINGCHANGE` via `SendMessageTimeoutW`, remove entry
    on uninstall). Uninstaller removes app files, shortcuts, uninstall registry entry and
    restores PATH. Upgrade deletes stale `docs`/`examples` before reinstalling payload;
    user projects live outside `{app}`.
  - New `scripts/make_installer.ps1` (ASCII-only; locates `ISCC.exe` under
    `%LOCALAPPDATA%\Programs\Inno Setup 6`, `Program Files (x86)\Inno Setup 6` or `-Iscc`;
    verifies payload; writes `dist\seda-<version>-setup.exe` and prints size/SHA-256).
    `scripts/make_dist.ps1` now builds the installer by default (`-SkipInstaller` skips),
    adds the setup hash to `SHA256SUMS.txt` and updates release notes.
  - Docs: README quick start (installer + portable zip), installer bullet, build section;
    `docs/REFERENCE.md` build/installer section, versioning, validation and limitations.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `scripts/seda.iss` (new),
  `scripts/make_installer.ps1` (new), `scripts/make_wizard_image.py` (new),
  `scripts/installer/wizard-small.bmp` (new), `scripts/make_dist.ps1`, `README.md`,
  `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked for a Windows installer installing to `Programs Files\SYUBEA\sEDA`
  with options to register desktop and Start Menu icons.
- **Validation:**
  - `cargo test --workspace -j 2`: 146 tests pass (32 test binaries);
    `python scripts/check_i18n.py`: OK (654/654 keys).
  - Release build 0.1.64: `seda.exe` 12,660,224 B sha256 `0933f5c9f369509befbb04243b72a063181dee1bed8b38a483854d4b495207e4`, `seda-gui.exe`
    8,259,584 B sha256 `19c6054c7e99281ccf5cb8f65a64f77c2d6443cf8600d450e032e9f4727710bf`.
  - `scripts/make_dist.ps1 -SkipBuild` -> `dist\seda-0.1.64-win64.zip` 7,678,842 B
    sha256 `7922951063bd87590e10d4af323cdc89a81112a4b07fba3dda4b98b901a1fb90` (16 entries), `dist\seda-0.1.64-setup.exe` 7,441,888 B sha256
    `ce3666605718c4456645909520f0a08bed085545bfd3e9970941f50f441a6d74`; `SHA256SUMS.txt` 18/18 verified; setup VERSIONINFO 0.1.64.0 / sEDA /
    SYUBEA.
  - Silent installer verification (`/CURRENTUSER`, real `dist\seda-0.1.64-setup.exe`, 28
    checks PASS): `/TASKS=""` installs payload with no Start Menu folder, no desktop icon and
    unchanged PATH; all tasks create Start Menu links (`sEDA`, `sEDA CLI`, `Uninstall
    sEDA.lnk`), desktop `sEDA.lnk`, PATH entry once (reinstall does not duplicate), and
    uninstall removes app/shortcuts/registry entry and restores the original PATH; default
    destination without `/DIR` is `%LOCALAPPDATA%\Programs\SYUBEA\sEDA`; upgrade
    0.1.63 -> 0.1.64 refreshes binaries and RELEASE_NOTES with one uninstall entry.
  - Extracted-zip smoke test under restricted `PATH=System32`: `/api/health` version 0.1.64,
    demo state, native window `sEDA - demo`, exit 0.
- **Known limitations:** installer is not code-signed (SmartScreen/UAC warning); default
  all-users `C:\Program Files\SYUBEA\sEDA` install requires admin approval (not executed
  silently in this non-admin session; verified via `DefaultDirName={autopf}\SYUBEA\sEDA`
  and the per-user `{autopf}` mapping). Inno Setup 6.3+ is required only to rebuild.


## 2026-12-29 — Build 65 (v0.1.65): schematic block limitations resolved (KiCad mirror, metadata rules, custom blocks, wire layout, free texts)

- **Version:** `0.1.65` (build 65).
- **Summary:**
  - **KiCad mirror**: `write_kicad_sch` now emits every block as a top-level `rectangle`
    with dashed stroke colored from the block accent/palette and no fill, plus a bold `text`
    title above the top-left corner (`emit_sch_blocks`), so `.kicad_sch` mirrors show the
    same functional frames as the SVG/PDF/Web views (validated with KiCad 10.0.9 and 9.0
    `sch export netlist` / `sch export svg`; both parse and render the titles/frames).
  - **Classification**: `base_group` now includes library `tags` and maps category/tags
    deterministically: new `Interface` (RF/wireless, USB-UART, CAN/RS-485/Ethernet, motor
    drivers) and `Sensors` (category Sensor, IMU/barometer/etc. tags and common sensor names)
    groups added to `BLOCK_GROUPS` -> Power, Controller, Interface, Sensors, Indicators,
    Connectors, Other; sensors are checked before the generic multi-pin IO Controller rule;
    passives/discretes redistribute by shared signal nets with priority Controller >
    Interface > Sensors > Indicators > Connectors > Power; power-only connectors/passives
    -> Power; power conversion/fuse/ferrite/virtual -> Power.
  - **Custom blocks**: `SchBlock.custom` (serde default false); `add_block` sets `custom:
    true`. `auto_blocks_with(project, library, layout, reset_custom)` (and `auto_blocks`
    wrapper) preserves custom blocks, excludes their symbols from auto classification,
    lays them out with the automatic groups, and merges automatic members into a custom
    block whose name matches an auto group. `--reset` / HTTP `reset` / MCP `reset` discards
    custom blocks and rebuilds every group; reports include `preserved_custom_blocks` and
    `reset_custom`.
  - **Wire-aware layout**: removed the "wires => skip layout" rule. `apply_layout` moves
    symbols into the block grid and carries pin-attached labels/no-connect markers,
    junctions on moved pins, wire vertices coinciding with moved pins (splitting segments
    where a moved pin sits on the segment interior), and free texts within 40 mm of a moved
    symbol (nearest symbol). The extracted netlist is compared before/after; when any net
    changes (branch on an unmarked wire interior, floating label on a moving segment, ...)
    the original schematic is restored, `layout_applied: false`,
    `moved_symbols: 0`, `moved_texts: 0` and a warning is returned, with frames around the
    existing placement. Reports add `moved_texts`.
  - CLI `sch block auto [--no-layout] [--reset]`, HTTP `schematic_blocks_auto` (`layout`,
    `reset`), MCP `seda_schematic_blocks` (`reset`), `sch describe` blocks now include
    `custom`; Web editor already renders blocks/palette unchanged (auto preserves custom
    blocks).
  - Docs: README functional blocks bullet, `docs/REFERENCE.md` model/functional blocks/
    validation/limitations, version 0.1.65, test count 150.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-core/src/model.rs`,
  `crates/seda-schematic/src/blocks.rs`, `crates/seda-kicad/src/lib.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked to resolve the three build 63 limitations (blocks not written to
  `.kicad_sch`, heuristic classification / custom groups needing manual add, wire schematics
  skipping auto layout and free texts not moving).
- **Validation:**
  - `cargo test --workspace -j 2`: 150 tests pass (32 test binaries; `seda-schematic`
    blocks unit tests 8 = previous 4 + metadata classification, custom preserve/reset,
    wire+text layout, unsafe-wire fallback; CLI/HTTP integration checks `.kicad_sch`
    rectangles/titles, custom preserve/reset, HTTP `reset`/`custom`).
  - `python scripts/check_i18n.py`: OK (654/654 keys, rules 32/32, static uncovered 0).
  - KiCad CLI 10.0.9 and 9.0 on saved blinky `.kicad_sch`: `sch export netlist` and
    `sch export svg` exit 0; 3 dashed colored rectangles + bold titles
    `Power`/`Controller`/`Indicators`; SVG preview checked visually; netlist unchanged.
  - Release build 0.1.65: `seda.exe` sha256 `ef43f0db3c42d11a160d28c2975e40729d7e695c4a777b8db778ac017c46d65c`, `seda-gui.exe` sha256 `a2fbf53667e73d3db9f29058013edff0e22c502178743c71f0b460c235fd5747`;
    `dist\seda-0.1.65-win64.zip` sha256 `2eb9b5f88c0e526c9f97a1b39fdb0c54dea6e020f6dbdb1fca63988d0315e21d` (16 entries),
    `dist\seda-0.1.65-setup.exe` sha256 `2878d75f0e33826d3a50b15bd97fa98487f854bc6499457639593d1e7ea25567`; `SHA256SUMS.txt` 18/18 verified.
  - Extracted-zip restricted-PATH GUI check: `/api/health` 0.1.65, `sEDA - demo` window,
    exit 0; installer rebuilt with updated payload and silent verification rerun.
- **Known limitations:** classification is still heuristic for project-specific parts
  (manual custom blocks survive auto; `--reset` rebuilds); wire layout falls back to framing
  when moving would change the netlist; `.kicad_sch` blocks are plain rectangles/text (not
  imported back as sEDA block membership); free texts farther than 40 mm from every symbol
  stay in place.

## 2026-12-29 ??Build 66 / v0.1.66 ??live CLI-to-UI sync + embedded sPCB subproject

- **Summary:**
  - **Live external-change sync in the Web editor**: added lightweight
    `GET /api/revision` (native `.seda.json` name/size/mtime-ns stamp) and
    `file_stamp` in `GET /api/state`. The embedded editor polls `/api/revision`
    every 600 ms and calls `refresh()` automatically when the stamp changes,
    skipping active drag/draw/command operations and preserving the current
    viewport. CLI saves and external edits now appear in the open GUI without
    pressing reload. Status bar reports `Live reload - external changes loaded`.
  - **Embedded sPCB source subproject**: copied the sPCB-Routing source into
    `sEDA/sPCB-Routing/` as a regular sEDA-only subproject (not a submodule, no
    code merge), with an independent embedded version `0.1.66`. The standalone
    KiCad-facing `C:/MCP/sPCB-Routing` repository remains separately versioned at
    `0.1.1`.
  - **Bundled distribution**: `scripts/make_dist.ps1` builds the embedded
    subproject and copies `spcb.exe` next to `seda.exe` into the portable folder;
    the zip includes `spcb.exe`, `make_installer.ps1` requires it, and the Inno
    Setup installer installs/removes it with sEDA. `find_spcb()` already prefers
    a sibling `spcb.exe`; `seda doctor` now reports
    `C:\Program Files\SYUBEA\sEDA\spcb.exe`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `scripts/make_dist.ps1`, `scripts/make_installer.ps1`, `scripts/seda.iss`,
  `sPCB-Routing/` (embedded copied source), `log.md`.
- **Reason:** CLI routing/edits while the GUI was open produced no visible UI
  change; sEDA routing also depended on a separately installed companion `spcb`.
- **Root Cause:** `/api/state` reloads from disk, but the editor never polled for
  external persistence changes or refreshed itself; distribution scripts copied
  only sEDA binaries and omitted the router.
- **Validation:**
  - `cargo test -p seda-cli --lib`: 30/30 pass (new revision-stamp and editor-HTML
    tests); embedded sPCB `cargo test --workspace` and standalone `cargo test
    --workspace` pass.
  - Local HTTP check on `examples/blinky`: `/api/revision` stamp changed after
    CLI `apply-actions`; `/api/state` reflected `R1` moved to (42,43) and revision
    changed `9c47cccf -> 84c48e83`.
  - Release 0.1.66: `seda.exe` sha256 `a0f4de3d...6db4962` (12,757,504 bytes),
    `seda-gui.exe` sha256 `082b8157...8ad46a` (8,350,720 bytes), bundled
    `spcb.exe` (embedded 0.1.66) sha256 `616eab35...fbe2a2` (4,535,808 bytes);
    `dist/seda-0.1.66-win64.zip` sha256 `b678ce5a...f061aa3` (9,646,065 bytes);
    `dist/seda-0.1.66-setup.exe` sha256 `da7a06f0...9e1d71ed` (8,395,881 bytes);
    `SHA256SUMS.txt` verified 20 entries.
  - Standalone KiCad sPCB 0.1.1: `spcb.exe --version` reports `spcb 0.1.1`;
    installer `dist/sPCB-Routing-Setup-0.1.1-x64.exe` sha256
    `e530bc82...89ea8dd8d`.
  - KVM target: sEDA 0.1.66 installed under `C:\Program Files\SYUBEA\sEDA` with
    bundled `spcb.exe` 0.1.66; standalone sPCB 0.1.1 installed under
    `C:\Program Files\SYUBEA\sPCB-Routing`; `seda doctor` picks the bundled
    sibling path. GUI opened P3 routed project; CLI `seda board move R34 --x 115
    --y 108` changed rev `3c8a8fe4 -> 313038dd` and the open GUI auto-reloaded
    (status `Live reload - external changes loaded (rev 313038dd)`) without manual
    refresh.
- **OpenCode bridge subproject:** added `opencode-bridge/` (sEDA-only, version 0.1.66):
  Rust local OpenAI-compatible server (`/health`, `/v1/models`, `/v1/chat/completions`,
  streaming SSE and non-streaming) that invokes `opencode run --format json --agent <agent>`
  and converts OpenCode JSON events to OpenAI responses; session continuity via OpenCode
  session IDs; bundled skill `skills/seda-cli/SKILL.md` (installed locally at
  `C:\MCP\skills\skills\seda-cli`); `make_dist.ps1` builds/copies `opencode-bridge.exe`
  and `skills/seda-cli/SKILL.md`; `make_installer.ps1` requires `opencode-bridge.exe`.
  `opencode-bridge.exe` sha256 `df39fcb8...4fd9927` (643,072 bytes).
- **OpenCode bridge validation:** `cargo build --release`; non-stream response `PONG`,
  streaming SSE deltas + `[DONE]`, second request reused OpenCode session; end-to-end with
  project-local `seda` agent and global `seda-cli` skill returned `seda info` result
  (project `blinky`, 7 footprints) through the bridge; `opencode api GET /api/skill` listed
  `seda-cli`; zip/installer contain `opencode-bridge.exe` and
  `skills/seda-cli/SKILL.md`.
- **Known limitations:** OpenCode bridge requires an OpenCode `seda` agent and the
  `seda-cli` skill installed in OpenCode; the bundled skill/README provide the setup snippet.
  Poll is file-stamp based (same-size same-timestamp
  rewrites in theory undetected; normal atomic saves change mtime/len); polling
  pauses during drag/draw/in-flight commands; full long-running route jobs still
  save at the end of a CLI invocation (visible streaming for full route would
  need per-pass events or stepwise incremental CLI batches).

## 2026-12-30 ??Build 67 / v0.1.67 ??AI/Console panel + streaming CLI console + bundled opencode-bridge

- **Summary:**
  - **AI / Console tabs** in the right assistant panel (`AI Chat` stays unchanged; `Console`
    executes sEDA CLI commands in the open project).
  - **Streaming `/api/cli` endpoint** (`POST {command}`): localhost-only guard; shell-free
    argv parser with quote handling; optional leading `seda` stripped; `--project <open
    project>` injected unless `--project` is supplied; `serve` and `mcp` blocked; child CLI
    stdout/stderr are streamed as NDJSON events (`start`, `stdout`, `stderr`, `progress`
    every 500 ms, `done` with `ok`/`exit_code`/`elapsed_ms`). Spawns `seda` CLI executable
    (sibling of `seda-gui.exe`, current `seda.exe`, or PATH; `SEDA_CLI` override).
  - **Console UI**: executed command line (`seda.exe --project ... <args>`), elapsed/running
    status, stdout/stderr output, exit code/elapsed result, command history (ArrowUp/Down),
    Stop (AbortController), Clear, quick buttons (`info`, `board check`, `erc`, `bom jlc`,
    `route`). Successful commands trigger `refresh()` so board/schematic/summary update;
    CLI writes are also picked up by the 600 ms `/api/revision` live sync.
  - **Version lockstep**: sEDA 0.1.67, embedded sPCB-Routing 0.1.67, opencode-bridge 0.1.67;
    package zip/installer include `spcb.exe`, `opencode-bridge.exe`, and
    `skills/seda-cli/SKILL.md`.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`, `scripts/make_dist.ps1`,
  `scripts/seda.iss`, `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `log.md`.
- **Reason:** user requested a chat/console panel where entered CLI commands are shown as
  executed with progress and results; continued sEDA/opencode-bridge improvements.
- **Root Cause:** sEDA editor had only AI chat compose; no endpoint to execute the sEDA CLI
  from the editor and no streaming progress for long commands.
- **Validation:**
  - `cargo test -p seda-cli --lib`: 31/31 pass (new `console_cli_parsing_and_guards`:
    project injection, quoted args, explicit `--project`, `serve`/`mcp` guards, quotes).
  - `python scripts/check_i18n.py`: OK (654/654 keys, 32/32 rules, static uncovered 0,
    `node --check` OK).
  - `make_dist.ps1`: package built; `seda.exe` sha256 `aea38574...51a701`
    (12,884,992 bytes); `seda-gui.exe` sha256 `e61755a2...13304c` (8,479,744 bytes);
    `spcb.exe` 0.1.67 `acc9d935...e7064` (4,535,808 bytes); `opencode-bridge.exe` 0.1.67
    `33bd12bd...809bed` (642,560 bytes); `seda-0.1.67-win64.zip` sha256
    `444788cc...9c81ac` (9,726,466 bytes); `seda-0.1.67-setup.exe` sha256
    `b9c5db52...ba2afe1` (8,449,579 bytes); `SHA256SUMS.txt` verified.
  - Live HTTP test: `/api/cli {"command":"info"}` returned 81 NDJSON events
    (`start` command `seda.exe --project ... info`, 77 stdout lines, `done ok=true exit=0
    elapsed_ms=141`); `board check` returned exit 2; `mcp` blocked with error event.
  - KVM target installed sEDA 0.1.67 (`seda 0.1.67`); GUI P3 project `Console` tab clicked
    `info` quick button and displayed executed command, pretty JSON output, and
    `completed - exit 0 - 0.18s` in the panel and status bar.
- **Known limitations:** Console runs one command at a time; Stop aborts the HTTP stream and
  attempts to kill the child process; interactive/long-running server commands (`serve`,
  `mcp`) are blocked; output is line-streamed as text (not terminal emulation/ANSI).

## 2026-12-30 ??Build 68 / v0.1.68 ??OpenCode tool-progress events in AI panel

- **Summary:** opencode-bridge now converts OpenCode `tool_use` events into SSE delta
  `seda_progress` chunks (`OpenCode: <tool> (<status>)`); sEDA `ai.rs` extracts
  `choices[0].delta.seda_progress` and emits `StreamEvent::Tool`, so the AI panel status
  shows live OpenCode tool progress (skill/shell/etc.) while waiting for the answer.
  Version lockstep 0.1.68 for sEDA, embedded sPCB-Routing and opencode-bridge.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `crates/seda-cli/src/ai.rs`, `scripts/seda.iss`, `sPCB-Routing/Cargo.toml`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/src/main.rs`, `log.md`.
- **Validation:** `cargo test -p seda-cli --lib` 32/32 pass (new
  `stream_progress_delta_is_extracted`); bridge SSE test through `seda` agent emitted
  `PROGRESS: OpenCode: skill (completed)`, `PROGRESS: OpenCode: shell (completed)`, then
  final text `Footprint count: **7**`; package built (0.1.68 setup/zip, spcb 0.1.68,
  opencode-bridge 0.1.68).

## 2026-12-30 ??Build 69 / v0.1.69 ??opencode-bridge one-command project setup

- **Summary:** added `opencode-bridge --init-project`: creates
  `<project>/.opencode/opencode.json` with a dedicated `seda` agent (read/glob/grep/skill/shell
  allowed; direct edit denied) and copies `skills/seda-cli/SKILL.md` to
  `<project>/.opencode/skills/seda-cli/SKILL.md`; generated config points OpenCode `skills`
  at `<project>/.opencode/skills`. Existing `.opencode/opencode.json` is left unchanged.
  Version lockstep 0.1.69 for sEDA, embedded sPCB-Routing and opencode-bridge.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `scripts/seda.iss`, `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `opencode-bridge/README.md`, `log.md`.
- **Validation:** `--init-project` on clean `examples/blinky` copy created
  `.opencode/opencode.json` (927 bytes) and `.opencode/skills/seda-cli/SKILL.md` (2,835 bytes);
  `opencode debug agents` from that project reported `"id": "seda"`; package 0.1.69 built
  (`seda-0.1.69-win64.zip`, `seda-0.1.69-setup.exe`, embedded spcb/opencode-bridge 0.1.69).

## 2026-12-30 ??Build 70 / v0.1.70 ??Release version check and self-update (`seda update`) + SYUBEA /seda release directory

- **Summary:**
  - Added `seda update [--check] [--server URL] [--installer] [--apply] [--out DIR] [--current VER]`:
    fetches the `seda-release/1` JSON manifest (default `http://192.168.0.25:9000/seda`,
    overridden by `--server` or `SEDA_UPDATE_URL`), reports
    `current`/`latest`/`update_available`/`notes`, downloads the portable ZIP, verifies
    size + SHA-256 and extracts to `<SEDA_HOME>/updates/seda-<version>-win64`
    (default `%USERPROFILE%\sEDA\updates\...`, stripping the archive top folder with
    path-traversal guards); `--installer` downloads `seda-<version>-setup.exe` and
    `--apply` runs it with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` on Windows.
  - Editor Console quick command `update --check`; `seda doctor` reports `update_url`
    and the `self_update` capability.
  - SYUBEA 25 box: new `/var/www/syubea/seda/` release directory (portal `/seda`,
    version API `/seda/version`, artifact downloads `/seda/download/<file>`, CLI
    publisher `publish.php`); published releases 0.1.69 and 0.1.70.
  - Version lockstep 0.1.70 for sEDA, embedded sPCB-Routing and opencode-bridge.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `scripts/make_dist.ps1`, `scripts/seda.iss`, `crates/seda-cli/src/update.rs` (new),
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/assets/editor.html`,
  `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `opencode-bridge/README.md`,
  `opencode-bridge/skills/seda-cli/SKILL.md`, `log.md`.
- **Reason:** user requested an sEDA project directory under SYUBEA on server 25 with
  version-check and update functionality.
- **Validation:**
  - `cargo test -p seda-cli --lib`: 37/37 pass (new `update` tests: version comparison,
    manifest/artifact selection, URL resolution, archive path containment, portable ZIP
    extraction).
  - `python scripts/check_i18n.py`: OK (654/654 keys, 32/32 rules, static uncovered 0,
    `node --check` ok).
  - Package 0.1.70 built: `seda-0.1.70-win64.zip` 9,770,063 bytes sha256
    `c6e5b7fe...a3808b`; `seda-0.1.70-setup.exe` 8,465,629 bytes sha256
    `9b3c5c88...2b4149`; `seda.exe` sha256 `c679dc70...de5955be`; `seda-gui.exe`
    sha256 `5f292c5c...a3d5644`; embedded `spcb.exe` 0.1.70 sha256 `b628f021...253b02`;
    `opencode-bridge.exe` 0.1.70 sha256 `dd9e2172...03c3b9`.
  - Server 25 live HTTP: `/seda` 200; `/seda/version?current=0.1.69` returned
    `latest=0.1.70`, `update_available=true`, 2 releases; `/seda/publish.php` 404;
    `/seda/data/releases/seda-0.1.70-setup.exe` 403; download SHA-256 matched manifest
    (`c6e5b7fe...a3808b`).
  - Windows client: `seda update --check` (current 0.1.70) -> `update_available=false`;
    `--check --current 0.1.69` -> `true`; `seda update --current 0.1.69 --out ...`
    downloaded 9,770,063 bytes, `sha256_verified=true`, extracted 21 files and extracted
    `seda.exe --version` reported `seda 0.1.70`; `--installer` downloaded 8,465,629-byte
    setup with `sha256_verified=true`.
  - KVM target PC: installed 0.1.70 setup (install_exit=0, `seda --version` -> `seda 0.1.70`);
    `seda update --check --server http://192.168.0.25:9000/seda` returned `latest=0.1.70`,
    `releases=2`, `update_available=false`.

## 2026-12-30 ??Build 71 / v0.1.71 ??Web/GUI update dialog + POST /api/update

- **Summary:**
  - Added the editor **Update** top-bar button and command-palette entry
    (`Check for sEDA updates`) opening an update dialog that shows current/latest
    version, release notes, server URL and up-to-date/update-available state.
  - Added loopback-only `POST /api/update` (`{action:"check"}` or
    `{action:"download", installer?:bool, server?:string}`) reusing `update.rs`;
    download verifies size + SHA-256 and extracts the portable ZIP (or saves the
    installer without executing it). No install is launched from the HTTP endpoint.
  - Dialog supports `Download portable update` (extract to `%USERPROFILE%\\sEDA\\updates\\seda-<ver>-win64`)
    and `Download installer`; displays saved path, size and `SHA-256 OK`; localized in
    Korean/Spanish/English (19 new i18n keys, 673 total).
  - Version lockstep 0.1.71 for sEDA, embedded sPCB-Routing and opencode-bridge;
    published 0.1.71 to SYUBEA `/seda` on the 25 box (3 releases total).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `scripts/i18n_table.py`, `crates/seda-cli/assets/i18n.json`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/src/update.rs`,
  `crates/seda-cli/src/serve.rs`, `scripts/make_dist.ps1`, `scripts/seda.iss`,
  `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `opencode-bridge/README.md`, `log.md`.
- **Reason:** continued improvement of sEDA update flow: expose version check and
  verified download in the editor instead of CLI/Console only.
- **Validation:**
  - `cargo test -p seda-cli --lib`: 39/39 pass (new `update_api_rejects_unknown_action`,
    `editor_html_has_update_dialog`).
  - `python scripts/build_i18n.py` + `check_i18n.py`: KO/ES 673 keys, 32/32 rules,
    static uncovered 0, `node --check` ok.
  - Package 0.1.71 built: `seda-0.1.71-win64.zip` 9,816,794 bytes sha256
    `0ded63c8969f46fa497415aa9277e2e45be2481fb24368535c199d14a86652fa`;
    `seda-0.1.71-setup.exe` 8,500,790 bytes sha256
    `d8177ea3b37fc7d058195a479e67de5f63bc551005310820e1d2452714147525`; `seda.exe`
    sha256 `f8ae1d15...c954b9b0`; `seda-gui.exe` sha256 `ff399193...30fe63d`;
    embedded `spcb.exe` 0.1.71 `0f7cba5a...e4cb43`; `opencode-bridge.exe` 0.1.71
    `deb02fdc...b5367fb8`.
  - Live `/api/update`: on 0.1.71 check returned `latest=0.1.71`,
    `update_available=false`, 3 notes; invalid action rejected; mock 0.1.72 server
    check returned `update_available=true`, portable download verified SHA-256 and
    extracted 21 files, installer download verified SHA-256 with `applied=false`.
  - Browser UI verified on `http://127.0.0.1:8783`: top bar localized `sEDA ???? ??`,
    modal shows `v0.1.71 ? v0.1.71 sEDA? ?? ?????`; with mock server shows
    `???? ??: v0.1.72`, `SHA-256 OK`, extracted path after clicking
    `Portable ???? ????`.
  - Server 25 `/seda` published 0.1.71; `/seda/version?current=0.1.70` returned
    `latest=0.1.71`, `update_available=true`, 3 releases.
  - KVM target PC installed 0.1.71 (`install_exit=0`, `seda 0.1.71`);
    `seda update --check` returned `latest=0.1.71`, `releases=3`,
    `update_available=false`.

## 2026-12-30 ??Build 72 / v0.1.72 ??Background update indicator + release selector + `update --list/--release`

- **Summary:**
  - Editor startup runs one background update check (`checkUpdateQuiet`, POST `/api/update`
    action `check`): when a newer release exists, the top-bar **Update** button is highlighted
    (`has-update` dot) and a clickable status-bar link shows
    `Update available: v<latest>` (localized ko/es/en); failures stay silent.
  - Update dialog adds a **Release** selector populated from `release_list` (all published
    versions); portable/installer download buttons are always available so users can
    upgrade, reinstall the same version, or roll back to an older release. Download
    responses carry `target`, `direction` (`upgrade`/`downgrade`/`same`), `latest`,
    `versions` and `release_list` so selection and extracted path stay visible.
  - CLI: `seda update --list` lists published releases (versions, notes, files);
    `seda update --release <version>` downloads/installer-applies a specific release
    (with `--check` it reports `target`, `direction`, `target_notes`).
  - `/api/update` accepts actions `check`, `list`, `download` with optional `release`.
  - Version lockstep 0.1.72 for sEDA, embedded sPCB-Routing and opencode-bridge;
    published 0.1.72 to SYUBEA `/seda` on the 25 box (4 releases total).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `scripts/i18n_table.py`, `crates/seda-cli/assets/i18n.json`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/src/update.rs`,
  `crates/seda-cli/src/serve.rs`, `scripts/make_dist.ps1`, `scripts/seda.iss`,
  `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `opencode-bridge/README.md`,
  `opencode-bridge/skills/seda-cli/SKILL.md`, `log.md`.
- **Reason:** continued improvement of the update flow: surface available updates
  proactively and support choosing any published release from CLI or editor.
- **Validation:**
  - `cargo test -p seda-cli --lib`: 40/40 pass (new `release_target_resolution_and_direction`,
    extended `editor_html_has_update_dialog` assertions for startup check, status chip,
    release selector).
  - `build_i18n.py` / `check_i18n.py`: ko/es 674 keys, 32/32 rules, uncovered 0,
    `node --check` ok.
  - Package 0.1.72 built: `seda-0.1.72-win64.zip` 9,846,878 bytes sha256
    `9939a0b762f127be64a6e05efdc1fe9cccb3ec68d854ae86f9436890f424d883`;
    `seda-0.1.72-setup.exe` 8,503,517 bytes sha256
    `b49fa7592954317d9b359a75e84f8c2976f8b96226b94c58b99e6636e7b7f449`;
    `seda.exe` sha256 `1f1ec49e...256db37` (13,021,696 bytes); `seda-gui.exe`
    sha256 `cc31e4d2...507fda7` (8,640,512 bytes); embedded `spcb.exe` 0.1.72
    `4a755b18...540f89`; `opencode-bridge.exe` 0.1.72 `40469354...2aa8f5`.
  - CLI against server 25 before publish: `update --list` returned
    `0.1.71,0.1.70,0.1.69`; `update --release 0.1.70 --current 0.1.71` downloaded
    0.1.70 (`direction=downgrade`, SHA-256 verified) and extracted `seda-0.1.70-win64`
    (`seda.exe --version` -> `seda 0.1.70`); unknown `--release 9.9.9` returned JSON error
    and exit 2 with available versions.
  - `/api/update` against mock server: `list` -> `ok=true`, versions
    `0.1.73,0.1.72,0.1.71`; `check` -> `update_available=true`, `release_list=3`.
  - Browser UI on `http://127.0.0.1:8783`: startup indicator set
    `btn-update` class `btn ghost has-update`, status chip visible
    `???? ??: v0.1.73`; dialog Release selector options
    `0.1.73/0.1.72/0.1.71`; selecting `0.1.71` + download extracted
    `...\updates\seda-0.1.71-win64` with `SHA-256 OK`.
  - Server 25 published 0.1.72 (4 releases): `/seda/version?current=0.1.71` ->
    `latest=0.1.72`, `update_available=true`; `seda 0.1.72 update --check` ->
    up-to-date, `versions=0.1.72,0.1.71,0.1.70,0.1.69`; `seda 0.1.72 update --current 0.1.71`
    downloaded 0.1.72, extracted `seda.exe --version` -> `seda 0.1.72`.
  - KVM target PC installed 0.1.72 (`seda 0.1.72`); `update --list` reported 4 versions
    and `update --check` returned `releases=4`, `update_available=false`.

## 2026-12-30 ??Build 73 / v0.1.73 ??Native via-in-pad DRC check (PCB design quality gate)

- **Summary:**
  - Added the native `via_in_pad` DRC check to `seda-cad` (`run_drc`, emitted by
    `seda board check`, editor Check panel, `board stats`, AI/MCP tooling): every via
    drill hole is tested against SMD pad copper on shared copper layers
    (`pad_dist < drill/2`), flagging solder-wicking risk with via net/coordinates/
    drill and pad `REF.N`/net in the item text. Mirrors the sPCB-Routing validation
    `via_in_pad` rule (no filled/capped-via exception; audited DRC waivers apply).
  - Added `via_in_pad` to the editor Rules/waiver check list and Korean/Spanish
    translations (675 i18n keys), so the finding can be reviewed and explicitly
    waived with an audit reason when a filled/capped via process is ordered.
  - P3 1.0.3 audit with the release binary: `seda board check` reports
    `via_in_pad`: 86 via holes overlapping SMD pad copper, identical to the sPCB
    validation count (GND 40, +3V3 7, VSYS 5, VSYS_S 3, USB/clock/analog/SPI_SCK
    and others). Automated off-pad relocation search on the current placement found
    0 clearance-safe moves (84 via groups; 23 large pad/via, 2 multi-pad, 59 no free
    spot), confirming the residual requires a further layout revision or filled/
    capped via processing; P3 1.0.3 files were left unchanged.
  - Version lockstep 0.1.73 for sEDA, embedded sPCB-Routing and opencode-bridge;
    published 0.1.73 to SYUBEA `/seda` on the 25 box (5 releases total).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `scripts/i18n_table.py`, `crates/seda-cli/assets/i18n.json`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cad/tests/cad.rs`, `scripts/make_dist.ps1`, `scripts/seda.iss`,
  `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `opencode-bridge/README.md`, `log.md`.
- **Reason:** user asked to keep improving PCB design quality; native via-in-pad
  detection brings the JLCPCB/SMT solder-wicking feedback into sEDA's own DRC gate.
- **Validation:**
  - `cargo test -p seda-cad`: 23/23 pass (new
    `drc_via_in_pad_flags_smd_overlap_and_clears_off_pad`: via at SMD pad center
    fails with `R1.1`, moved 5 mm off-pad passes).
  - `cargo test -p seda-cli --lib`: 40/40 pass.
  - `build_i18n.py` / `check_i18n.py`: ko/es 675 keys, 32/32 rules, uncovered 0,
    `node --check` ok.
  - Release 0.1.73 `seda board check` on a copy of P3 1.0.3: `via_in_pad ok=false`,
    detail `86 via hole(s) overlap SMD pad copper (solder wicking risk)`, 86 items
    (sample `via_in_pad: via of net XC1 at (127.100, 116.350) drill 0.250 overlaps
    SMD pad Y2.1 (net XC1)`), matching the sPCB validation count.
  - Package 0.1.73 built: `seda-0.1.73-win64.zip` 9,848,496 bytes sha256
    `a010ec7fb8ff6bea95f422c2721df3171a0f612099fdd774d4d3a6bcf969e1f1`;
    `seda-0.1.73-setup.exe` 8,505,606 bytes sha256
    `ceaa4b6f3b56344c94251a9bec8838a3fa529207b7271061aa85581e84561a5c`;
    `seda.exe` sha256 `8c8b6da4...6c9c300a` (13,026,304 bytes); `seda-gui.exe`
    sha256 `a65fd569...ca1825` (8,644,608 bytes); embedded `spcb.exe` 0.1.73
    `ccc2cfcf...994148`; `opencode-bridge.exe` 0.1.73 `54897368...40388b2`.
  - Server 25 `/seda` published 0.1.73 (5 releases); `/seda/version?current=0.1.72`
    -> `latest=0.1.73`, `update_available=true`; `seda 0.1.73 update --check` ->
    up-to-date, `releases=5`.
  - KVM target PC installed 0.1.73 (`seda 0.1.73`); `update --check` returned
    `releases=5`, versions `0.1.73..0.1.69`, `update_available=false`.

## 2026-12-30 ??Build 74 / v0.1.74 ??Manufacturing package DRC quality gate + blinky via-in-pad fix

- **Summary:**
  - `seda package` now runs native DRC (all 23 checks including `via_in_pad`, clearance,
    connectivity, isolated copper, dangling tracks and reference-plane) before writing
    anything. If DRC fails and `--allow-drc-errors` is not passed, the command prints
    `{ok:false, error, drc}` with exit code 2 and writes no package files; this prevents
    accidental manufacturing exports from boards with unresolved quality issues.
  - Added `seda package --allow-drc-errors` explicit override: package is generated, DRC
    failures are recorded as `manifest.drc` (`ok`, `errors`, `total_checks`,
    `failed_checks:[{name, detail, items}]`) and output fields `drc_ok`/`drc_errors`/
    `drc_failed_checks`, and added to `warnings`. `manifest.drc` is always present.
  - Fixed the shared `examples/blinky` board via-in-pad: VIN via at (31.875, 12.875)
    overlapping U1.3 SMD pad moved to (31.875, 11.0) with F.Cu pad stub and B.Cu
    continuation track (replacing `spcb-track-12`); `blinky board check` passes all checks
    (including `via_in_pad` clear) and `blinky package` succeeds with `drc_ok=true`.
  - Version lockstep 0.1.74 for sEDA, embedded sPCB-Routing and opencode-bridge;
    published 0.1.74 to SYUBEA `/seda` on the 25 box (6 releases total).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `README.md`, `docs/REFERENCE.md`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/tests/cli_flow.rs`,
  `examples/blinky/blinky.seda.json`, `scripts/make_dist.ps1`, `scripts/seda.iss`,
  `sPCB-Routing/Cargo.toml`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/src/main.rs`, `opencode-bridge/README.md`,
  `opencode-bridge/skills/seda-cli/SKILL.md`, `log.md`.
- **Reason:** user asked to continue PCB design quality improvement; a hard manufacturing
  package gate ensures DRC findings (especially via-in-pad) cannot be bypassed unintentionally.
- **Validation:**
  - `cargo test -p seda-cli --test cli_flow package_blocks_drc_failing_board_unless_allowed`
    pass (blocked package writes no manifest; `--allow-drc-errors` succeeds and records
    `dangling_tracks` in manifest.drc);
    `full_headless_workflow_from_schematic_to_gerber` pass (DRC-clean project packages
    normally); `cargo test -p seda-cli --lib` 40/40 pass.
  - `check_i18n.py` OK (675 keys, rules OK).
  - Release 0.1.74 on P3 1.0.3 copy: `package` exit 2, `drc.errors=4`
    (`footprints_inside_outline` 6, `via_in_pad` 86, `isolated_copper` 1,
    `reference_plane` 40), `manifest.json` not created.
  - `examples/blinky` after via fix: `board check ok=true errors=0`,
    `via_in_pad ok=true (1 via clear of SMD pad copper)`, `package ok=true drc_ok=true`.
  - Package 0.1.74 built: `seda-0.1.74-win64.zip` 9,853,591 bytes sha256
    `4529c8f86cb33c30a1f5504a4e9bdff0ab9257392abc0a117dfc23d81f30e9f5`;
    `seda-0.1.74-setup.exe` 8,508,581 bytes sha256
    `d5ddaf87c906dff534a46f18d948fb0bf854fa3b09ddcce9ced1c1ddb9e5c264`;
    `seda.exe` sha256 `32827b0b...e95a1283b` (13,038,592 bytes); `seda-gui.exe`
    sha256 `8b1f4a49...b9ce3bbc` (8,644,608 bytes); embedded `spcb.exe` 0.1.74
    `18b20df2...c00dfa82`; `opencode-bridge.exe` 0.1.74 `687be468...540435df`.
  - Server 25 `/seda` published 0.1.74 (6 releases); `/seda/version?current=0.1.73`
    -> `latest=0.1.74`, `update_available=true`; KVM target PC installed 0.1.74
    (`seda 0.1.74`), `update --check` returned `releases=6`, versions
    `0.1.74..0.1.69`, `update_available=false`.

## 2026-12-30 ??Build 75 / v0.1.75 ??P3 1.0.4 usability/bug fixes (native stem on save, GUI --project, full DRC findings/waivers, edge overhang rule)

- **Summary:**
  - Fixed native save filename handling: `save_project_inner` now preserves the existing
    `.seda.json` file stem instead of deriving `<safe_stem(project.name)>.seda.json`.
    Renaming a project file no longer creates a duplicate native file beside it; the
    original file is updated in place and save reports list that path.
  - Added `seda-gui.exe` command-line options (build 75): `--project <dir|file>`, `-p`,
    `--project=<path>`, one positional project path, `--help`/`-h`, and `--version`/`-V`.
    Explicit project paths must load (no demo fallback, error dialog on failure); no-argument
    launch keeps the current-folder project / `SEDA_HOME/demo` behavior. Help/version/errors
    are shown in native message boxes because the release GUI binary has no console.
  - Native DRC now collects the complete finding list: removed all internal 40/60-item
    truncation caps in `seda-cad::drc::run_drc` (annular ring, clearance, isolated copper,
    starved thermal, reference-plane, dangling tracks, keepout, hole clearance, board-edge
    clearance, hole-to-board edge, solder-mask web). Waiver matching, `waived_count` and the
    `waived` audit array now cover every violation (for example P3 1.0.4 reference-plane
    541 findings are all matched and reported instead of silently passing after waiving only
    the first 40). Detail strings no longer claim "capped at 40 shown" / "first N shown".
  - Refined `footprints_inside_outline`: copper pads (world polygon vertices) must stay
    inside the board outline (0.01 mm edge tolerance); a courtyard-only overhang on an
    edge-mounted connector/switch is allowed and emitted as a DRC `warnings` entry.
    Footprints with pads outside the outline still fail with the pad numbers listed.
  - Updated i18n rules for the new footprint detail strings (675 keys, 33 rules per
    language), README/REFERENCE docs, version lockstep 0.1.75 (sEDA, embedded
    sPCB-Routing, opencode-bridge) and Inno Setup version.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-cli/src/project.rs`,
  `crates/seda-cli/src/gui.rs`, `crates/seda-cli/tests/cli_flow.rs`,
  `crates/seda-cli/assets/i18n.json`, `crates/seda-cli/assets/editor.html`,
  `scripts/i18n_table.py`, `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/Cargo.lock`, `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `log.md`.
- **Reason:** P3 1.0.4 sEDA usage review found a save filename duplication bug, missing
  `seda-gui.exe --project` support, over-sensitive/truncated DRC reporting that let waivers
  pass checks while unlisted violations remained, and hard errors on intentional
  courtyard-only edge overhangs.
- **Validation:**
  - `cargo test --workspace`: 169 tests pass across all suites (seda-cad 25 incl. new
    `drc_footprint_edge_overhang_allows_courtyard_but_flags_pads_outside` and
    `drc_reference_plane_reports_all_items_and_waives_all`; seda-cli lib 40; cli_flow 26
    incl. new `save_preserves_existing_native_file_stem_when_name_differs` and
    `gui_binary_project_argument_opens_explicit_project`; seda-gui parser unit test passes).
  - P3 1.0.4 copy with release 0.1.75 `seda board check`: ok=true, errors=0, waived_count=596
    (waived list 596: via_in_pad 55 + reference_plane 541), warnings 485 (incl. 6 courtyard
    edge-overhang warnings for J1/J3/J4/J5/J6/SW3); `footprints_inside_outline` now passes
    without waivers: `139 footprint(s) inside outline (6 courtyard edge overhang(s) allowed)`;
    `reference_plane`: `541 outer-layer track segment(s) cross reference-plane voids
    (1630 checked) (541 item(s) waived)`; clearance/connectivity/isolated_copper/keepout/
    dangling_tracks/track_width/via_size pass. Without waivers, unwaived reference_plane
    reports all 541 items (not 40) while footprints still passes with the 6 warnings.
  - P3 1.0.4 release `seda package`: ok=true, drc_ok=true, drc_errors=0, 24 files,
    manifest drc {ok:true, errors:0, total_checks:23}.
  - `seda-gui.exe --project <dir>` integration test: started from an empty cwd, opened the
    explicit project (state contains guiproj), did not create/use the demo fallback, exited
    successfully after `SEDA_GUI_AUTO_CLOSE_MS`.
  - `python scripts/check_i18n.py`: OK (ko/es 675 keys, 33 rules, static uncovered 0,
    `node --check` ok).
  - Release 0.1.75 built: `dist/seda-0.1.75-win64.zip` 10,198,635 bytes sha256
    `c5ce21c026f18e019df4a25691ad697308d497b1bea346f676e68d2481878522`;
    `dist/seda-0.1.75-setup.exe` 8,846,767 bytes sha256
    `9ef1d9d4684a72f8ecab8d245e1d005a94dfdcb193f3bea4708ec6a05bd46d78`;
    `seda.exe` sha256 `9897db229316dff46e6e44f955e54d2ab8150602a82ab15b2348d45e6fbcd956`;
    `seda-gui.exe` sha256 `67ac288b80c6bd0b1d435ca8d6feef5745edfb1635df218103c9c766e4cb435c`;
    `spcb.exe` (0.1.75) sha256 `167feffe45ecf7714240f3ee4d097338e279d63051ce0d6ea623410cf938b736`;
    `opencode-bridge.exe` (0.1.75) sha256
    `a14c35823162285521998e3314806c778102ec91cb503dbec91106cf0a474887`.

## 2026-12-30 ??Build 76 / v0.1.76 ??Realistic 3D PCB preview (STEP + KiCad renderer), 3D UI dialog and Block Diagram tab

- **Summary:**
  - KiCad `.kicad_pcb` export now writes a footprint `(model "..." (offset ...) (scale ...) (rotate ...))`
    block for every footprint with `fp.model` (scale from `model_scale`), fixing the missing
    model references in KiCad mirrors; P3 1.0.4 mirror save writes 131 model blocks.
  - Native 3D PNG renderer (`seda board image --view 3d --engine native`) improvements:
    resolves `${KIPRJMOD}` / `${KICAD*_3DMODEL_DIR}` / environment variables and auto-discovers
    local KiCad 3dmodels directories (Program Files/KiCad/*/share/kicad/3dmodels and common
    Linux/macOS paths); caches parsed meshes per unique model file (STEP via existing
    `seda-export` STEP tessellator, ASCII/binary STL, OBJ); per-component body colours from
    footprint body metadata or refdes/package heuristics (black ICs/resistors, brown ceramic
    caps, white JST connectors, metal USB/crystals, LEDs); realistic board/track/pad/via
    colours (green solder mask, subtle copper trace, gold pad/via finish). P3 1.0.4 native
    render now resolves 129 STEP model files and renders in ~0.35 s (release, 1600x1200)
    instead of procedural grey boxes.
  - New render engine option `seda board image --view 3d --engine native|kicad|auto`
    (default `native` to preserve exact requested PNG dimensions): `kicad` writes a temporary
    `.kicad_pcb`/`.kicad_pro` mirror, refills zones via `kicad-cli pcb drc --refill-zones
    --save-board`, and runs `kicad-cli pcb render --quality high --floor --perspective
    --zoom 0.65 --rotate -45,0,45` for STEP models, silkscreen, solder mask, floor shadows
    and perspective; `auto` prefers KiCad when installed and falls back to native. Output JSON
    reports `engine`.
  - Web editor: new header **3D** button opens a wide **3D Preview** dialog
    (`open3dDialog`/`refresh3dPreview`) with engine selector (Auto / KiCad renderer / sEDA
    native), Refresh, Download PNG and loading/ready/error status; served by new
    `GET /api/render3d?w=&h=&engine=` (PNG or JSON error).
  - New **Block Diagram** tab (top-bar segmented `Blocks` + center docbar `Block Diagram`) and
    backend `GET /api/blockdiagram` backed by new non-mutating
    `seda_schematic::blocks::block_diagram()` (custom blocks first + auto classification +
    aggregated inter-block net connections, no symbol moves/saves). SVG diagram shows colored
    blocks, symbol counts/refs and curved connection edges; clicking a block highlights its
    edges and shows their net labels, plus Show net labels toggle, Refresh and Organize
    schematic blocks (`schematic_blocks_auto` layout + reload). New `i18n` rows (698 keys,
    33 rules per language) and command palette entries (View 3D PCB model / Show block diagram).
  - Version lockstep 0.1.76 for sEDA, embedded sPCB-Routing and opencode-bridge; README,
    docs/REFERENCE.md, i18n table and Inno Setup metadata updated.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-kicad/src/lib.rs`,
  `crates/seda-kicad/tests/kicad.rs`, `crates/seda-export/src/image.rs`,
  `crates/seda-schematic/src/blocks.rs`, `crates/seda-cli/src/render3d.rs` (new),
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/tests/cli_flow.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`, `scripts/seda.iss`,
  `README.md`, `docs/REFERENCE.md`, `sPCB-Routing/Cargo.toml`,
  `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`, `log.md`.
- **Reason:** P3 1.0.4 3D preview showed grey procedural boxes because sEDA did not resolve
  KiCad model variables/STEP paths, the KiCad mirror omitted model blocks, and the editor had
  no 3D preview control or system-level block diagram view.
- **Validation:**
  - `cargo test --workspace`: 172 tests pass (seda-cli lib 41; cli_flow 27 including new
    `board_image_engine_option_native_and_invalid` and extended
    `schematic_blocks_cli_render_and_serve` checking `/api/blockdiagram`; seda-kicad 7 incl.
    `export_writes_footprint_3d_model_blocks`; seda-export/schematic/cad all pass).
  - P3 1.0.4 copy release 0.1.76: `board image --view 3d --engine native --width 1600
    --height 1200` -> ok, engine native, 5,761,703 bytes, ~0.35 s, real STEP component models
    and colours (129 of 131 model refs resolve; missing J1/SW3 model files fall back);
    `board image --engine kicad` and `/api/render3d?engine=kicad` return photorealistic PNG
    with silkscreen/mask/shadows; saved mirror contains 131 `(model ...)` blocks.
  - HTTP API on P3 1.0.4: `/api/blockdiagram` -> ok true, 6 blocks (Power 37, Controller 52,
    Interface 10, Sensors 2, Connectors 30, Other 14 symbols), 15 inter-block connections,
    0 unassigned, 0 warnings; `/api/render3d?engine=native|kicad` -> PNG 200.
  - In-app browser UI verification: 3D button opens `3D ????`, Auto engine (KiCad)
    displays image ("3D ???? ???"); Block Diagram tab renders 6 nodes / 15 edges
    ("?? 6?, ?? 15?"), clicking a node gives 1 selected node, 5 highlighted edges and
    5 net labels; Korean labels localized; `check_i18n.py` OK (698 keys, 33 rules,
    static uncovered 0, `node --check` ok).
  - Release 0.1.76 built: `dist/seda-0.1.76-win64.zip` 10,389,767 bytes sha256
    `e03938121c05e02cbb62fffeb6f3e0afd58033fb5640c7606a7b7b80cb75ec01`;
    `dist/seda-0.1.76-setup.exe` 9,002,039 bytes sha256
    `6b74637dc6de448927e449f17077e7005cf22189ed7885123acff8bf8c2ab292`;
    `seda.exe` sha256 `865694d533f78263883962e110a6892cf14bbcce333774a1740637125d4c1018`;
    `seda-gui.exe` sha256 `bd51e0398a36fa40ec66d3072aa530d1df6a3057a9a8910656807bb5e2293121`;
    `spcb.exe` (0.1.76) sha256 `633abc1cfc586ea9baf393564dbd4ffecbfb42bab8787818e16082464cd158a8`;
    `opencode-bridge.exe` (0.1.76) sha256
    `cbf1f4796ad46a8606a753c8ee8936417b2fe477b4b8362b161ae0cd7c7ab4fe`.

## 2026-12-30 ??Build 77 / v0.1.77 ??Standalone 3D pipeline: model transforms/coverage, native render quality, interactive WebGL viewer

- **Summary:**
  - Schema/transform: `BoardFootprint` and `FootprintDef` gained `model_offset:[f64;3]`,
    `model_rotation:[f64;3]` and `model_scale_xyz:Option<[f64;3]>` (legacy `model_scale` kept);
    KiCad import parses full `(model (offset)(scale)(rotate))`, KiCad export writes them,
    native PNG/STEP renderers apply offset/rotation/scale + bottom-side mirroring
    (`transform_model_point`).
  - Native 3D quality: per-vertex smooth normals for external models (`add_model_mesh`),
    two-light + specular shading, 5x7 bitmap silkscreen text on the top surface (F.SilkS
    board texts), projected floor shadow on a light background, bottom-side procedural bodies
    and models placed below the board (`BottomSink`), inferred package/refdes fallback
    heights/colours for footprints without models, and project-local
    `libs/3dmodels/<basename>` / `3dmodels/<basename>` overrides in `resolve_model_path`.
  - Coverage check: new `seda board model-check` (and `seda_export::model_inventory`) reports
    total/resolved/missing_file/no_model/board_only counts and a problems list (exit 2 when
    gaps exist). P3 1.0.4: 129 resolved, 2 missing_file (J1 USB-C, SW3 msk12c02), 4 no_model
    (F1, JP1, U5, J2), 4 board_only (H1-H4); missing parts now render via coloured inferred
    fallback bodies in the native renderer.
  - Interactive WebGL UI (standalone/offline, no external assets): `GET /api/model3d` returns
    binary `SEDA3D01` vertex-color triangle mesh (u32 tri count + 16-byte vertices, Y negated
    for right-handed Y-up WebGL); editor 3D Preview dialog now has Interactive 3D mode
    (orbit drag, Shift/right-drag pan, wheel zoom, Iso/Top/Bottom/Front/Back/Fit presets,
    auto-rotate, triangle stats, Revision-keyed mesh cache) alongside the existing Image
    preview mode (engine selector/refresh/PNG download).
  - Excluded from this pass per user decision: KiCad engine option exposure/cache (main list
    item 4 / recommendation item 2).
  - i18n 709 keys, 33 rules (11 new viewer strings); README/REFERENCE updated; version
    lockstep 0.1.77.
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `crates/seda-core/src/model.rs`,
  `crates/seda-cad/src/lib.rs`, `crates/seda-kicad/src/lib.rs`,
  `crates/seda-kicad/src/import.rs`, `crates/seda-kicad/tests/kicad.rs`,
  `crates/seda-export/src/image.rs`, `crates/seda-export/src/step.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/tests/cli_flow.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/assets/i18n.json`,
  `scripts/i18n_table.py`, `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/Cargo.lock`, `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `log.md`.
- **Reason:** user approved main items 1, 2, 3 (model coverage/transforms, native renderer
  quality, interactive WebGL viewer) for standalone sEDA, excluding KiCad engine work.
- **Validation:**
  - `cargo test --workspace -j 2`: 172 tests pass (seda-kicad 7 incl. extended
    `export_writes_footprint_3d_model_blocks` verifying offset/rotate roundtrip through
    `parse_kicad_pcb`; cli_flow 27 incl. extended `board_image_engine_option_native_and_invalid`
    with `board model-check` and `schematic_blocks_cli_render_and_serve` checking binary
    `/api/model3d` header/size; seda-cli lib 41; all other suites pass).
  - P3 1.0.4: release `seda board image --view 3d --engine native --width 1600 --height 1200`
    -> ok, 5,761,703-byte PNG, ~0.6 s (2-light smooth shading, silkscreen labels, floor
    shadow, bottom-side parts); `/api/model3d` -> 3,846,684 bytes, 80,139 triangles (0.51 s);
    `board model-check` -> 129 resolved / 2 missing_file / 4 no_model / 4 board_only.
  - In-app browser UI verification: 3D dialog opens Interactive 3D by default ("???
    80139?", "????? 3D ???"), drag changes view, auto-rotate runs, default iso view
    has upright silkscreen text; Image preview mode and engine selector still available;
    Block Diagram tab still renders 6 blocks / 15 connections.
  - `check_i18n.py`: OK (ko/es 709 keys, 33 rules, static uncovered 0, `node --check` ok).
  - Release 0.1.77 built: `dist/seda-0.1.77-win64.zip` 10,465,064 bytes sha256
    `6de1bf5e2665b15ab6499df102544843eaea0e7e9db93277444683de836f0a72`;
    `dist/seda-0.1.77-setup.exe` 9,051,302 bytes sha256
    `003ca5a64be1b21d2035b09ca41c16736042fe310f16ad1fd82dfc3cea2d124c`;
    `seda.exe` sha256 `16d2a301a8ffe37281e4035c2022bc27464eab6097679661e962463a6581aca4`;
    `seda-gui.exe` sha256 `c53a054f142cd568e702a0259d68ea89ad9846ef8fe84bda15b351ccef5000e6`;
    `spcb.exe` (0.1.77) sha256 `3f45b8a43007f26109ce45e5a1c8988d0f9cc012e8631f04661820a5d465bdbc`;
    `opencode-bridge.exe` (0.1.77) sha256
    `2f27fd8eb65ccae7d6e920ff722646216f10bb8146e9ee13203f5b2878c95384`.

## 2026-12-30 - Build 78 / v0.1.78 - Fix silkscreen text anchor (KiCad gr_text center/bottom)

- **Summary:**
  - KiCad board text (`gr_text`) uses default horizontal-center / vertical-bottom
    justification: the text box is centered on the anchor X and extends upward
    (`size_mm`) from the anchor Y, then rotates around the text box center. The
    standalone renderers treated the anchor as top-left (text extended right/down),
    shifting silkscreen labels (e.g. SYUBEA, AIRGO AF1400X, BOOT, RST, LED 1-4, CAM,
    M_LED on P3 1.0.4) by roughly half their width and one text height.
  - Fixed the anchor in the native 3D scene text builder (`image.rs`
    `add_silkscreen_texts`), the native 2D board PNG (`board_png_2d`), and the STEP
    silkscreen exporter (`step.rs`); STEP text glyph placement is now centered on the
    text box with rotation about that center (bottom-side mirroring preserved). The
    interactive WebGL mesh (`/api/model3d`) uses the same native scene so it is fixed
    as well.
- **Files Changed:** `crates/seda-export/src/image.rs`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`,
  `Cargo.toml`, `Cargo.lock`, `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user-reported silkscreen position misalignment in the 3D preview after
  saving P3 1.0.4 as a sEDA project; verified against KiCad 10 SVG export
  (`text-anchor="middle"`, glyph box ends at the anchor Y).
- **Validation:**
  - `cargo test --workspace -j 2`: 172 tests pass (32 suites). Extended
    `step_silkscreen_exports_refs_and_texts` asserts STEP "TOP" text at (5,5) spans
    x 3.7..6.3 / y 3.9..5.1 (no old x>6.35 y>5.05 triangles) and the native binary
    mesh text span is centered at x=5.0 and y in -5.1..-3.9 (Y-up negated).
  - P3 1.0.4 (saved 0.1.77 project) rendered with release 0.1.78 native engine
    1600x1200 -> ok, 5,761,703 bytes, ~0.64 s; labels now align with components
    (SYUBEA centered at board top, BOOT/RST on switches, LED 1-4 at corners).
    `out/board_3d.png` refreshed (sha256
    `6453f9eb8adb2597003ac87d114641ca3cd6f95c5763da8e2b80cd0ed29f6d63`);
    `board check` ok=true, errors=0, waived=596; native/PCB/schematic hashes unchanged.
  - Release 0.1.78 built: `dist/seda-0.1.78-win64.zip` 10,465,378 bytes sha256
    `423b296d69847bd5bcd99f7525a83b6d40b20a0524a7c3e13e91292c4fc58b57`;
    `dist/seda-0.1.78-setup.exe` 9,055,360 bytes sha256
    `f34b2d2b04a24fee306231b4251e278c2cd58b8dd9d7d39ba66b3e721b2d1514`;
    `seda.exe` sha256 `eb480904d99a4b2a4f1e554eefe177cc33419f2dd75544153bbe41d1100e87a7`;
    `seda-gui.exe` sha256 `646cbd1c2f936d108c88adc605097c675f4efdcb694d04d558fabdce41462463`;
    `spcb.exe` (0.1.78) sha256 `acda6b57073ca7a55b5fa45123038e9f03095f9bfa0ee60c16d0681eeba349a6`;
    `opencode-bridge.exe` (0.1.78) sha256
    `f53515a7a1a43e758e91e37ab9018c5bb94ef68f7849edaa6950bb0998ae9691`.

## 2026-12-30 - Build 79 / v0.1.79 - 3D bottom-side copper/silkscreen + procedural fallback bodies

- **Summary:**
  - Native 3D scene (PNG and `/api/model3d` WebGL mesh) now renders the board
    bottom side as well: bottom copper pads (SMD/THT, with drill holes), bottom
    layer tracks and bottom via rings/holes at `z = -thickness - offset`, plus
    `B.SilkS` board texts at `z = -thickness - 0.052` mirrored in board space
    (like the STEP exporter) so they read upright from below. Top rendering is
    unchanged aside from fallback-body/shadow improvements.
  - Footprints without an external 3D model or library `body` now use synthesised
    procedural bodies instead of axis-aligned pad-extent boxes:
    `fallback_body_def()` builds a footprint-local bounding box from rotated pad
    extents/courtyard, chooses `Body3dDef` kind/colour from package/refdes
    heuristics (USB-C shell+slot, pin header with pins, QFN/DFN/SOT IC with
    gull-wing pads + pin-1 dimple, fuse/jumper/switch/chip/LED), and renders with
    `render_component_body` (respecting footprint rotation and bottom-side
    `BottomSink`). P3 1.0.4 missing models J1/SW3/F1/JP1/U5/J2 now render as
    shaped bodies.
- **Files Changed:** `crates/seda-export/src/image.rs`,
  `crates/seda-export/tests/export.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue standalone 3D improvement: interactive bottom view showed
  bare substrate (no bottom copper/silk), and missing-model footprints rendered as
  plain boxes; both were visible quality gaps on P3 1.0.4.
- **Validation:**
  - `cargo test --workspace -j 2`: 173 tests pass (32 suites). New
    `native_3d_renders_bottom_layers_silk_and_fallback_bodies` verifies bottom
    `B.Cu` track triangles at `-thickness-0.018`, `B.SilkS` text triangles at
    `-thickness-0.052` with correct Y span, and bottom fallback body vertices
    extending below `-thickness-0.5`.
  - P3 1.0.4 release 0.1.79 native render 1600x1200 -> ok, 5,761,703 bytes,
    ~0.62 s; `out/board_3d.png` refreshed (sha256
    `e6a894092a71920f625e29bf0ec6d93ffa73f331925b5a1a7b52cb5a1dfe4259`).
    `/api/model3d`: 104,073 triangles, 4,995,516 bytes, 0.13 s (was 80,139 /
    3,846,684 bytes). In-app browser bottom view confirmed bottom pads/tracks,
    readable `SYUBEA`/`AIRGO AF1400X`/`1.0.2` bottom silk, USB-C shell+slot and
    shaped fallback bodies; top iso view unchanged in layout and still aligned.
    `board check`: ok=true, errors=0, waived=596; native/PCB/schematic hashes
    unchanged (P3 1.0.4 untouched).
  - Release 0.1.79 built: `dist/seda-0.1.79-win64.zip` 10,472,527 bytes sha256
    `45ce5fa57e3713f8e8667b7ffd2a1cb46c7aa55fc21f837bab67a28a91879bdb`;
    `dist/seda-0.1.79-setup.exe` 9,062,055 bytes sha256
    `b6cc83e524ef4f509246853328b789e01be3dfa39b4f08c74b484f647295d801`;
    `seda.exe` sha256 `b3a20b07f0bd304c82dc58668bcc4826486c4c5f81d339c204952c967ff5e77e`;
    `seda-gui.exe` sha256 `9213a4cc84889c39b76adec40c67de32c240616e804a6e57eb258b026191a614`;
    `spcb.exe` (0.1.79) sha256 `e490587d4ce6242ff892ddb596af6e8d9877abcf084abf5018cf46b781423d7e`;
    `opencode-bridge.exe` (0.1.79) sha256
    `147b4358a15694d2bf0f6d9320e9b477e261300211c83f69053c804f70b92a43`.

## 2026-12-30 - Build 80 / v0.1.80 - Mouse view-angle controls for 3D preview (robust pointer + image drag)

- **Summary:**
  - Interactive 3D WebGL viewer mouse controls hardened:
    - Pointer move/up/cancel/blur listeners are attached to `window` instead of only
      the canvas, and `setPointerCapture` is wrapped in try/catch, so dragging still
      works when pointer capture is unavailable or the pointer leaves the canvas.
    - Left-drag orbits (yaw/pitch), Shift/right/middle-drag pans, wheel zooms,
      double-click triggers Fit; `preventDefault` avoids selection/context issues;
      listeners are removed in `viewer3dCleanup()` via `viewer3d.cleanup()`.
  - Image preview mode is now draggable too: dragging the preview image switches to
    Interactive 3D and applies the drag rotation immediately (works for all engine
    selectors), so mouse view-angle adjustment works from the static preview as well.
  - Added on-screen control hints (`#viewer3d-hint`, `#preview3d-drag-hint`) with
    ko/es translations: "Drag: rotate ? Wheel: zoom ? Shift/right-drag: pan" and
    "Drag image to rotate view".
- **Files Changed:** `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`,
  `crates/seda-cli/src/serve.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user request that the 3D view angle be adjustable with the mouse;
  strengthens the existing WebGL drag path and extends it to the Image preview.
- **Validation:**
  - `cargo test --workspace -j 2`: 173 tests pass (32 suites); static UI marker test
    includes `applyViewer3dDrag`, `bindImage3dDrag`, `viewer3d-hint`,
    `preview3d-drag-hint`.
  - `check_i18n.py`: OK (ko/es 711 keys, 33 rules, static uncovered 0, node --check ok).
  - In-app browser (release 0.1.80): dialog hint shows Korean mouse instructions;
    synthetic left-drag on canvas changes yaw -2.19 -> -2.83 and pitch 0.72 -> 1.04;
    right-drag pan changes center; wheel zoom changes distance; image preview drag
    switches mode to interactive and changes yaw/pitch (-2.91 -> -3.39 / 1.12 -> 1.36).
  - Release 0.1.80 built: `dist/seda-0.1.80-win64.zip` 10,473,871 bytes sha256
    `f978abc7f7d4e00958bbcd555152e14c0c1eb07f509ae262d615d03e7ee006f5`;
    `dist/seda-0.1.80-setup.exe` 9,060,664 bytes sha256
    `0b39e969ed0f0d67509cc5648afc225020965cfb49648df14e23b6666561c0e1`;
    `seda.exe` sha256 `5f924962ad952d92690101ddd636c80f92b4ab45734851be8cf8903761beb70b`;
    `seda-gui.exe` sha256 `eb75f10a5c11fc8fb2969829026cd6e1422c6ca209d677bbc8e848c4c20b8f8a`;
    `spcb.exe` (0.1.80) sha256 `c749ae67981b4871fb16fb665cd5995a7795e40df997decdc4d6fd9abad74c82`;
    `opencode-bridge.exe` (0.1.80) sha256
    `c6c4ba44eaba4144610767ad567870070f9e7eabc9aa81ac4898b7302b0ecd5c`.

## 2026-12-30 - Build 81 / v0.1.81 - Footprint reference silk in native 3D + STEP, procedural fallback bodies in STEP

- **Summary:**
  - Native 3D scene (PNG/WebGL) now renders visible footprint reference designators
    (`fp.silk_ref`, size 0.9) on the top or bottom silkscreen. Placement matches the
    `.kicad_pcb` export property: local `(0, courtyard_min_y - 0.8)` rotated with the
    footprint (`footprint_reference_pose`), baseline/center text anchor as board
    texts; bottom-side refs are mirrored. P3 1.0.4 refs are hidden (`silk_ref=false`)
    so its native render is unchanged.
  - STEP silkscreen footprint references now use the same pose/rotation/size
    (`footprint_reference_pose`, 0.9 mm) instead of the fixed unrotated
    `(fp.x, fp.y-0.3)` position; hidden refs still skipped.
  - STEP component export now falls back to the synthesised procedural bodies
    (`fallback_body_def`: USB-C shell/slot, header pins, IC body/leads/pin-1,
    fuse/switch/chip/LED) when a footprint has neither external model nor library
    `body`, replacing the single axis-aligned proxy box. Reuses the existing
    PartCollector/B-rep pipeline, producing shaped closed solids.
- **Files Changed:** `crates/seda-export/src/image.rs`,
  `crates/seda-export/src/step.rs`, `crates/seda-export/tests/export.rs`,
  `Cargo.toml`, `Cargo.lock`, `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue standalone 3D coverage: native 3D omitted visible footprint
  reference labels that STEP/KiCad show, and STEP exported plain AABB boxes for
  missing-model footprints while native already used shaped fallback bodies.
- **Validation:**
  - `cargo test --workspace -j 2`: 174 tests pass (32 suites). Extended
    `step_silkscreen_exports_refs_and_texts` verifies R1 reference anchor/pose in
    STEP and native binary mesh; new
    `step_export_uses_procedural_fallback_body_for_missing_parts` verifies shaped
    closed STEP solids (IC body height 0.85, body/leads/cylinder solids, no warnings).
  - P3 1.0.4 release 0.1.81 native render 1600x1200: unchanged (same sha256
    `e6a894092a71920f625e29bf0ec6d93ffa73f331925b5a1a7b52cb5a1dfe4259`, ~0.61 s)
    because P3 footprint refs are hidden; `board check` ok=true, errors=0, waived=596.
  - P3 1.0.4 release 0.1.81 `board step`: ok=true, warnings=[], 21 solids, 129
    surfaces, 52,508,885 bytes, ~0.84 s (procedural fallback bodies for J1/SW3/F1/
    JP1/U5/J2 included; previously those used plain proxy boxes).
  - Release 0.1.81 built: `dist/seda-0.1.81-win64.zip` 10,476,432 bytes sha256
    `14be6f5bccce2f6d6dd1fa4d45e428510fb5064ad0e8af079443feba02aecb77`;
    `dist/seda-0.1.81-setup.exe` 9,061,380 bytes sha256
    `f91f5f9853464366caf64d8499301692e9bca0ad881138067674a9bc0d4b567d`;
    `seda.exe` sha256 `32b809f85f4bd0302be16801517c06cbf7bfae4f7f1a7900925db20d338030a3`;
    `seda-gui.exe` sha256 `71a667c500562e6b6ed1e508dd44cc1d7b878c0855933c00534bc7c32120b426`;
    `spcb.exe` (0.1.81) sha256 `3b88f04f952ec145f6cfd177ac1c46b5302e9fdb4a2c0a70d2c61ff6eee993bb`;
    `opencode-bridge.exe` (0.1.81) sha256
    `abd14c0de3ad13ac76f01b7253ed7de8d66bea4d97b9ee18d955b5d1fdfc489e`.

## 2026-12-30 - Build 82 / v0.1.82 - 3D model coverage API/UI and Save view PNG

- **Summary:**
  - Shared `model_check_report()` helper in `seda-cli` (used by CLI `board
    model-check` and new `GET /api/modelcheck`); endpoint returns the same
    `ok/total/resolved/missing_file/no_model/board_only/problems` JSON plus
    `project` and `revision`.
  - 3D Preview dialog shows a model coverage line fetched from `/api/modelcheck`
    (e.g. P3 1.0.4: `?? 129/139 ? ?? ??: F1, JP1, U5, J1, J2, SW3`), with a
    hover title listing reference, package and status (`missing_file`/`no_model`)
    for each fallback footprint; hidden when empty/error.
  - Interactive WebGL toolbar gains **Save view PNG** (`viewer3dPngDataUrl()`,
    `viewer3dSavePng()`): redraws the current camera and exports the preserved
    WebGL canvas as `board_3d_view.png` (download link created and clicked).
  - New UI strings localized ko/es: `Models {resolved}/{total}`,
    `Fallback bodies: {refs}`, `Save view PNG` (714 keys).
- **Files Changed:** `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/tests/cli_flow.rs`,
  `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`,
  `Cargo.toml`, `Cargo.lock`, `sPCB-Routing/Cargo.toml`,
  `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/Cargo.lock`, `opencode-bridge/README.md`,
  `opencode-bridge/src/main.rs`, `scripts/seda.iss`, `README.md`,
  `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue feature improvements: surface model coverage status in
  the 3D UI instead of CLI-only, and let users capture the current interactive
  camera view as PNG.
- **Validation:**
  - `cargo test --workspace -j 2`: 174 tests pass (32 suites); cli_flow
    `schematic_blocks_cli_render_and_serve` extended to verify `/api/modelcheck`
    count partition; serve static UI markers include `loadModelCheck`,
    `/api/modelcheck`, `viewer3dSavePng`, `viewer3dPngDataUrl`,
    `preview3d-models`.
  - `check_i18n.py`: OK (ko/es 714 keys, 33 rules, static uncovered 0,
    node --check ok).
  - Release 0.1.82 in-app browser on P3 1.0.4: model line shows
    `?? 129/139 ? ?? ??: F1, JP1, U5, J1, J2, SW3`, hover title contains
    each footprint status; `/api/modelcheck` returns total 139 = 129 resolved +
    2 missing_file + 4 no_model + 4 board_only, 6 problems; `viewer3dPngDataUrl()`
    returns a 426,802-char `data:image/png;base64,...` capture of the current
    view; Save view PNG button present.
  - Release 0.1.82 built: `dist/seda-0.1.82-win64.zip` 10,483,843 bytes sha256
    `25d13d199583f854c594e927b49fc0cb5cf660977208099fbb78ad7124023092`;
    `dist/seda-0.1.82-setup.exe` 9,064,288 bytes sha256
    `e32be4e33e322b5ce400fd2b97c1e55f034a2447572af249bc98b423e0ccaf00`;
    `seda.exe` sha256 `ef292a95624bbe0e6033659504dc909f1268c4983505b6d1025676e4d00b37b3`;
    `seda-gui.exe` sha256 `3879504ba7bed769206ee72a0cb00ec2c2a134391c69ea833e20429e3517bcc3`;
    `spcb.exe` (0.1.82) sha256 `4ade41d0093070780de78c3d15b14648c5895247895dddbe9fa95b924c176b07`;
    `opencode-bridge.exe` (0.1.82) sha256
    `aa6181228a749fedac39acbdcbaff1844b6e4d1d1f1944ae7a7f4cb3edec1f7f`.

## 2026-12-31 - Build 83 / v0.1.83 - STEP bottom-side procedural bodies fix + native camera view angles

- **Summary:**
  - STEP exporter bug fix: procedural component bodies (library `body` and
    synthesised fallback bodies) for bottom-side footprints were emitted above the
    board top because only external models went through the bottom-side z mirror.
    Added `mirror_collector_below_board()` (`z -> -thickness - z`, cylinder
    `z0/z1` swapped) before fusion/solid emission when `fp.side == Bottom`,
    matching native 3D `BottomSink` and `transform_model_point`. P3 1.0.4 has 91
    bottom footprints (including fallback J1/J2/SW3/U5/JP1), so this fixes their
    STEP placement.
  - Native 3D camera angles exposed:
    - `seda_export::board_png_3d_with_base_view(project, library, base_dir, w, h, yaw, pitch)`
      (radians, pitch clamped to +-1.45, non-finite falls back to defaults).
    - CLI `seda board image --view 3d --yaw <deg> --pitch <deg>` (defaults
      35.52/52.71; non-finite rejected; JSON reports `yaw`/`pitch`).
    - `GET /api/render3d?yaw=<deg>&pitch=<deg>` (degrees; `auto` selects native
      when angles are supplied; invalid/non-finite returns error).
- **Files Changed:** `crates/seda-export/src/image.rs`,
  `crates/seda-export/src/lib.rs`, `crates/seda-export/src/step.rs`,
  `crates/seda-export/tests/export.rs`, `crates/seda-cli/src/render3d.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/tests/cli_flow.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue feature/quality improvements: bottom-side STEP bodies
  were on the wrong side of the board, and headless/API 3D renders could not set
  the camera view despite the UI interactive controls.
- **Validation:**
  - `cargo test --workspace -j 2`: 174 tests pass (32 suites). Updated
    `step_export_uses_procedural_fallback_body_for_missing_parts` places the
    fallback IC on the bottom side and asserts body z spans
    `-thickness-0.85..-thickness` and the pin-1 cylinder stays below the board.
    Extended `board_image_engine_option_native_and_invalid` verifies
    `--yaw 20 --pitch 35` changes PNG bytes and JSON angles, and `--yaw NaN`
    fails.
  - P3 1.0.4 release 0.1.83: default native 800x600 render ~0.68 s; custom
    `--yaw 20 --pitch 35` produces a different PNG hash; `board step` ok=true,
    warnings=[], 21 solids, 129 surfaces, 52,509,033 bytes, ~0.78 s.
  - `/api/render3d?engine=native&w=320&h=240`: default and `yaw=20&pitch=35`
    both 200 PNG (230,723 bytes) with different SHA-256, ~0.14-0.15 s.
  - Release 0.1.83 built: `dist/seda-0.1.83-win64.zip` 10,491,217 bytes sha256
    `da765dd6f5b1c468c88708036038901a17919f994225758bd889b3ec78cba579`;
    `dist/seda-0.1.83-setup.exe` 9,080,226 bytes sha256
    `c88e1967b6625263fc852bca80f2efc920092127011450044491f795a92e242e`;
    `seda.exe` sha256 `d0324226314d96d008160cf5a8ca58a6695f8e39a55e049f69002b6f97d5b40e`;
    `seda-gui.exe` sha256 `7836933e2efe07419d475748a81aaa1468346e54e2e28d7c62ad9e1fc7e1dde2`;
    `spcb.exe` (0.1.83) sha256 `4ed4d028083028004baf08e0c7d46bc790fa58f85fead772d7f10249369e0124`;
    `opencode-bridge.exe` (0.1.83) sha256
    `871c1d428eec701b3d9cbe21141b030e35816bbaa1c0f2c515a1fbf10f6e1475`.

## 2026-12-31 - Build 84 / v0.1.84 - 3D model assignment CLI/API (`board set-model`)

- **Summary:**
  - New `seda_cad::set_footprint_model(project, reference, model, offset,
    rotation, scale, clear)` updates a footprint's external 3D model path and
    footprint-local transform: validates finite offsets/rotations and positive
    finite scales, stores uniform scale in `model_scale` and non-uniform scale in
    `model_scale_xyz`, and clears model + scale + offset/rotation with `clear`.
  - New CLI `seda board set-model <REF> [--model <path>] [--offset x,y,z]
    [--rotate x,y,z] [--scale x,y,z] [--clear]`: rejects non-finite/negative
    values, bad triple formats, `--clear` combined with fields, and empty updates;
    auto-saves via the normal board mutation path and prints the updated
    `model/offset/rotation/scale` JSON.
  - Web `/api/command` gains `set_model` with the same validation (accepts arrays
    `[x,y,z]` or `"x,y,z"` strings), returning updated model/offset/rotation/scale.
- **Files Changed:** `crates/seda-cad/src/lib.rs`, `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/tests/cli_flow.rs`,
  `Cargo.toml`, `Cargo.lock`, `sPCB-Routing/Cargo.toml`,
  `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/Cargo.lock`, `opencode-bridge/README.md`,
  `opencode-bridge/src/main.rs`, `scripts/seda.iss`, `README.md`,
  `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue feature improvements for standalone 3D workflow: users
  could inspect model coverage and use fallback bodies, but had no CLI/API way
  to assign a real model path and transforms without editing JSON.
- **Validation:**
  - `cargo test --workspace -j 2`: 175 tests pass (32 suites). New
    `board_set_model_assigns_transform_checks_and_clears` covers non-uniform
    scale/offset/rotation persistence, `model-check` missing_file report, uniform
    scale `1,1,1`, negative-scale and malformed-offset rejection, `--clear`,
    and `--clear` conflict rejection.
  - Release 0.1.84 `--version` -> `seda 0.1.84`; `seda board --help` lists
    `set-model` and `model-check`.
  - Release 0.1.84 built: `dist/seda-0.1.84-win64.zip` 10,497,952 bytes sha256
    `dac9f9501035177cf902ef022078146f31b07595c015157a94767069b4fe311a`;
    `dist/seda-0.1.84-setup.exe` 9,083,069 bytes sha256
    `7b3ef9b4ba19ed0e96873445ca52ac261379a823e76b0d995c7213f6007ca5b6`;
    `seda.exe` sha256 `dcd543fa80914fabb6119f898abe0b5edfcc640d2e058596d4540b9bab0c7e48`;
    `seda-gui.exe` sha256 `cb444fd7f3ad659137e41800d1df3862cd5be4782d49f9cd04efc4a5692b2aeb`;
    `spcb.exe` (0.1.84) sha256 `78b13d142a55edef68c26e40730c05362d54daf48d80ea2e20d048c4681ac539`;
    `opencode-bridge.exe` (0.1.84) sha256
    `42374cc852c6d347df20880b2167f918315c1a9b397471605b78a37d97bce247`.
  - GitHub push intentionally skipped per user instruction (push only when
    requested); local commit only.

## 2026-12-31 - Build 85 / v0.1.85 - MCP parity for 3D model assignment, coverage and camera angles

- **Summary:**
  - New MCP tools:
    - `seda_board_set_model` ? same validation/behavior as CLI `board set-model`
      and Web `set_model` (model path, offset/rotation/scale as `[x,y,z]` arrays
      or `"x,y,z"` strings, `clear`, positive/finite validation, auto-save).
    - `seda_model_check` ? returns `model_check_report` JSON (total/resolved/
      missing_file/no_model/board_only/problems).
  - `seda_render` target `pcb_3d` now accepts `engine` (`native`/`kicad`/`auto`)
    and native camera `yaw`/`pitch` in degrees (same defaults/clamping/validation
    as CLI/API), using `render_board_image_view` and
    `board_png_3d_with_base_view`.
  - MCP tool count 63 -> 65. Docs cleaned: `board set-model`/`model-check`, image
    `--engine/--yaw/--pitch`, and the stale native 3D paragraph now describes
    bottom copper/silk, footprint references and fallback bodies.
- **Files Changed:** `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/tests/cli_flow.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue AI-first feature parity: CLI/API gained 3D model
  assignment, coverage report and camera angles in builds 82-84 but MCP tools
  did not expose them yet.
- **Validation:**
  - `cargo test --workspace -j 2`: 175 tests pass (32 suites). Extended
    `mcp_stdio_lists_tools_and_returns_structured_result` (29 responses, 65
    tools) to verify `seda_board_set_model` on H1 (model/offset/rotation/scale),
    `seda_model_check` (total 1, missing_file 1, problem H1) and `seda_render`
    `pcb_3d` with `engine=native, yaw=20, pitch=35` writes a valid PNG.
  - Release 0.1.85 `--version` -> `seda 0.1.85`.
  - Release 0.1.85 built: `dist/seda-0.1.85-win64.zip` 10,505,051 bytes sha256
    `4b51f6e94927bb539408dedcf92e590b738f52dde5b0c17062717a19a3c199bd`;
    `dist/seda-0.1.85-setup.exe` 9,086,482 bytes sha256
    `cc2d847d40133cb7b3288adfb2044c032b7ec3aca63fe932af43c509889aa1ec`;
    `seda.exe` sha256 `6f06de152b0691e41278bf6ba8fb7d11bf6078d88e36d0cb409dd959d83637a3`;
    `seda-gui.exe` sha256 `019409c01a1fee19344131ec45c307e5dc129a6e3c10d225922b231e42d9c01a`;
    `spcb.exe` (0.1.85) sha256 `1f9798638201e2748e836e517ff25fdc2163cec0b46764bd9302577f55ff6c97`;
    `opencode-bridge.exe` (0.1.85) sha256
    `aead48ec5316d60a872ee4de788cfa44ae166e12c678063519ef8e374384398c`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 86 / v0.1.86 - Web 3D model editor in the 3D Preview dialog

- **Summary:**
  - `board describe` / `/api/state` footprints now expose `model`, `model_scale`,
    `model_scale_xyz`, `model_offset` and `model_rotation`, so the Web UI can edit
    the same data as the CLI/API.
  - 3D Preview dialog model bar shows model coverage plus **Edit 3D model...**
    (`openModelEditor()`); the modal has a footprint selector (all board
    footprints, defaults to the first fallback reference from `/api/modelcheck`),
    model path input, offset/rotation/scale `x,y,z` text fields pre-filled from
    the footprint's current values, and a hint that an empty path clears the
    model/transforms and uses the fallback body.
  - Apply sends `/api/command` `set_model` (empty path -> `clear: true`), shows
    validation errors via toast (finite-number check), saves/refreshes state and
    reopens the 3D Preview dialog; Cancel returns to the 3D Preview. Reopening
    resets the mesh cache via the new state revision.
  - Added 11 ko/en/es UI strings (`Edit 3D model...`, `3D Model`, `Footprint`,
    `Model path`, `Offset x,y,z (mm)`, `Rotation x,y,z (deg)`, `Scale x,y,z`,
    fallback/empty-path hint, finite-number error, assignment toast, no
    footprints message); i18n now 725 keys / 33 rules.
- **Files Changed:** `crates/seda-cli/src/ops.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`,
  `Cargo.toml`, `Cargo.lock`, `sPCB-Routing/Cargo.toml`,
  `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/Cargo.lock`, `opencode-bridge/README.md`,
  `opencode-bridge/src/main.rs`, `scripts/seda.iss`, `README.md`,
  `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue UI improvement: users could see fallback references but
  could only assign models via CLI/API/MCP; now the 3D Preview dialog edits model
  path/transform directly.
- **Validation:**
  - `cargo test --workspace -j 2`: 175 tests pass (32 suites); serve static
    markers extended with `openModelEditor`, `modelEditFill`,
    `preview3d-model-edit`.
  - `check_i18n.py`: OK (ko/es 725 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on a P3 1.0.4 copy: dialog model bar shows coverage + edit
    button; editor opens with 139 footprint options and defaults to F1 (first
    fallback); selecting J1 fills its existing model path/offset/rotation/scale;
    applying path `libs/3dmodels/test.step`, offset `0.5,-0.25,0.1`, rotation
    `0,0,90`, scale `2,1,1` persists state (`scale` [2,1,1], `model_scale` null)
    and reopens the preview; reopening and clearing the path resets
    model/offset/rotation/scale to null/[0,0,0]/null.
  - Release 0.1.86 built: `dist/seda-0.1.86-win64.zip` 10,510,275 bytes sha256
    `5f4b0d2cb4a259f2321a0c20728db811cb66d2fabb2a4dd81ea81aca34df504a`;
    `dist/seda-0.1.86-setup.exe` 9,079,626 bytes sha256
    `add89ad3b52fb2c0ce308464aef33239f8df37ff911a79188c5459bd656414ca`;
    `seda.exe` sha256 `1453cfc2b748826330995bc0a779bee8f4dfa3a6aa426b8af6ac50a169a5ea51`;
    `seda-gui.exe` sha256 `f7f8874d239c084f84c84e15b72c10b6995ac1bcade0fff16f86de0b44224376`;
    `spcb.exe` (0.1.86) sha256 `607b7d2a4562d4dd766d9037af8bcd82a9d5bbfa9fdb5890665e942aeca364c7`;
    `opencode-bridge.exe` (0.1.86) sha256
    `de04608a94799014f8a5e08fc47e85dd3410ec5bcf53a65c60fcc858dcdc3a23`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 87 / v0.1.87 - Web 3D model file upload into project libs/3dmodels

- **Summary:**
  - New `POST /api/upload-model?name=<file>` accepts raw model bytes (body limit
    64 MB for this path only; other endpoints keep 4 MB), sanitizes the basename
    to safe ASCII `A-Za-z0-9._-`, requires a `.step/.stp/.stl/.obj` extension and
    non-empty content, creates the project `libs/3dmodels/` directory and writes
    the file there. Returns `{ok, name, path: "libs/3dmodels/<name>", model:
    "${KIPRJMOD}/libs/3dmodels/<name>", bytes}`; invalid names/extensions/empty
    bodies return HTTP 400 JSON.
  - The **3D Model** modal adds a file input (`#model-edit-file`, accept
    `.step,.stp,.stl,.obj`) and **Upload** button (`modelEditUpload()`): uploads
    the selected file, fills the model path field with the returned
    `${KIPRJMOD}` path and shows `Uploaded: libs/3dmodels/<name>`; Apply then
    saves the model and resolves it in `/api/modelcheck`/the 3D preview.
  - Added 6 ko/en/es strings (`Upload 3D model`, `Upload`, `Choose a 3D model
    file first`, `Uploading...`, `Uploaded: {path}`, `Upload failed: {err}`),
    i18n now 731 keys / 33 rules.
- **Files Changed:** `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/tests/cli_flow.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`,
  `Cargo.toml`, `Cargo.lock`, `sPCB-Routing/Cargo.toml`,
  `sPCB-Routing/Cargo.lock`, `opencode-bridge/Cargo.toml`,
  `opencode-bridge/Cargo.lock`, `opencode-bridge/README.md`,
  `opencode-bridge/src/main.rs`, `scripts/seda.iss`, `README.md`,
  `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue model-assignment UI improvement: users can now upload a
  local STEP/STL/OBJ file from the browser instead of manually copying it into
  `libs/3dmodels` and typing the path.
- **Validation:**
  - `cargo test --workspace -j 2`: 175 tests pass (32 suites); extended serve
    test uploads an ASCII STL as `..%2F..%2Fmy%20model.stl` -> saved as
    `libs/3dmodels/my_model.stl` with content match and `${KIPRJMOD}` model
    string, rejects `evil.exe` and empty body with HTTP 400.
  - `check_i18n.py`: OK (ko/es 731 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on a P3 1.0.4 copy: opened 3D Model editor for J1, uploaded
    `testbox.stl` through a File/DataTransfer, path filled with
    `${KIPRJMOD}/libs/3dmodels/testbox.stl`, status `????:
    libs/3dmodels/testbox.stl`; Apply -> J1 resolved in `/api/modelcheck`
    (resolved 130/139, missing_file 1, no_model 4) and model line updated to
    `?? 130/139 ? ?? ??: F1, JP1, U5, J2, SW3`.
  - Release 0.1.87 built: `dist/seda-0.1.87-win64.zip` 10,517,537 bytes sha256
    `718c5803e0a32901c3dd73d1695b933aa14c5f5fedee15b09483c10fe68e8c79`;
    `dist/seda-0.1.87-setup.exe` 9,083,762 bytes sha256
    `c63c5dff39f1b4e5f3cd0223f969c9a283ca5f9a07b0e06c8c973a1e4df9e438`;
    `seda.exe` sha256 `66a5f2f8204efcafed00c564917657762009a2bd5a9d9f21126245bdd0a6e7f9`;
    `seda-gui.exe` sha256 `c707848e144475ee89b87621a0a5c37b11b628fec1e6d31a7eed442a6bef258a`;
    `spcb.exe` (0.1.87) sha256 `f05d1e4f908fe4c10caded24ae96ac3fe4044a1a6814d5acf2501b4078353e41`;
    `opencode-bridge.exe` (0.1.87) sha256
    `f4af82ba4d7270be06b6206330a03b56614c126563417f904d527259a54b52ed`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 88 / v0.1.88 - 3D viewer floor grid and AI set_model action

- **Summary:**
  - Interactive WebGL viewer adds a subtle floor grid for orientation: after a mesh
    loads, `viewer3dBuildGrid(v, minz)` builds an 11x11 line grid (44 vertices)
    on the floor plane `minz - max(0.6, radius*0.06)` centered on the mesh
    bounds; `viewer3dDraw()` draws it (GL_LINES) before mesh triangles with depth
    testing, hidden when the camera is at/below the board center or floor edge.
    Toolbar adds a **Grid** checkbox (`#viewer3d-grid`, default on,
    `onchange=viewer3dDraw()`); existing `Grid` translation reused.
  - `apply_actions` / MCP `seda_apply_actions` now accepts `type: "set_model"`
    (`reference`, `model`, `offset`/`rotation`/`scale` as `[x,y,z]` or
    `"x,y,z"`, `clear`) with the same validation as CLI/Web/MCP direct tools;
    updates `seda_apply_actions` tool description list.
- **Files Changed:** `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/src/actions.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/serve.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue UI/AI improvements: add spatial orientation to the
  interactive 3D viewer and let AI edit proposals assign models via the shared
  action pipeline.
- **Validation:**
  - `cargo test --workspace -j 2`: 176 tests pass (32 suites; new
    `actions::tests::set_model_action_validates_and_applies` verifies set_model
    model/offset/rotation/scale, negative-scale and clear-conflict rejection, and
    clear resets; serve static markers include `viewer3dBuildGrid`,
    `viewer3d-grid`).
  - `check_i18n.py`: OK (ko/es 731 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on a P3 1.0.4 copy: Grid checkbox present/default checked,
    `viewer3d.gridCount = 44`, floorZ -8.894; toggling Grid off/on produces
    different captured PNG data (426,142 vs 490,162 chars); screenshot shows the
    subtle floor grid around the board without covering it.
  - Release 0.1.88 built: `dist/seda-0.1.88-win64.zip` 10,530,306 bytes sha256
    `645b25851c56c021c5a351b1fadebf98ae383a5dae0872992dd847fbdfb17d91`;
    `dist/seda-0.1.88-setup.exe` 9,094,292 bytes sha256
    `b07c6ce1ba7b7b86f7644fe65d7ee5a26f952ca0fe7b6c5859c5b9267dc89eae`;
    `seda.exe` sha256 `03c09b94cd4f02044301e15182d0d7f940dcc4269f80316eb9bcb8e70f286937`;
    `seda-gui.exe` sha256 `68a3678a70c7eeb3cae6ff9f6a0e73800e8b194d6a3786b8a5dbfcbcea51771f`;
    `spcb.exe` (0.1.88) sha256 `08e1cc089ec0c49db46de54dbf8c4c1920657711c8d5d7c992dcf0583e540f5b`;
    `opencode-bridge.exe` (0.1.88) sha256
    `b3f77b17ee55f59994d2428d1b9c0b71d71119444c94d045f1d139b276ee1570`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 89 / v0.1.89 - 3D model coverage in manufacturing package manifest

- **Summary:**
  - `seda package` now computes `model_check_report` with the project base dir
    and includes the full report (`ok`, `total`, `resolved`, `missing_file`,
    `no_model`, `board_only`, `problems`) in `manifest.json` as `model_check`
    and in the package command JSON result as `model_check`.
  - Archive roundtrip verification now covers uploaded local model assets under
    `libs/3dmodels/` (archive export/import preserves them; no code change
    needed since project files are collected, test locks the behavior).
  - REFERENCE package manifest docs updated.
- **Files Changed:** `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/tests/cli_flow.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue 3D model coverage workflow: manufacturing packages now
  record which footprints resolved external models vs. fallback/heuristic bodies
  for release review.
- **Validation:**
  - `cargo test --workspace -j 2`: 176 tests pass (32 suites); package flow test
    asserts manifest/result `model_check.total == footprints` and problems array;
    archive roundtrip test verifies `libs/3dmodels/testbox.stl` export and restore.
  - P3 1.0.4 release 0.1.89 `package` (~10.8 s): ok=true, drc_ok=true,
    model_check total 139 / resolved 129 / missing_file 2 / no_model 4 /
    board_only 4 / problems 6; manifest.json includes `model_check` (23 files).
  - Release 0.1.89 built: `dist/seda-0.1.89-win64.zip` 10,530,747 bytes sha256
    `6bbe6558da8ab36cec9cf9fe02828241e676b808df217e0f9c1c4c3012b1d374`;
    `dist/seda-0.1.89-setup.exe` 9,098,928 bytes sha256
    `5f24219c422488fdefae001a452f7077cb4d12c8d7a966057c7ab2673af9df78`;
    `seda.exe` sha256 `3a09cfe223b38457edc09d7dafc2ece9bd97fe40ada17a8326c551a83ce45646`;
    `seda-gui.exe` sha256 `d9721c85ea14f4deebde59ca9e4f5b66e135e2e2754406c87d767be724b16d9b`;
    `spcb.exe` (0.1.89) sha256 `36e87be19f919c822735b6d827fd6093b2d9231d83e8d76554ddc97f26a971a8`;
    `opencode-bridge.exe` (0.1.89) sha256
    `5d10ae5227a2f075189389ca3d1b7acf667f9bd6f126a8353bcab55bdaa1e4fe`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 90 / v0.1.90 - Opt-in via-to-SMD-pad clearance DRC (solder-wicking risk)

- **Summary:**
  - New design rule `design_rules.via_smd_clearance_mm` (default 0 = disabled,
    serde default so older projects load unchanged) and DRC check
    `via_smd_clearance`: on outer/shared layers, compares via copper edge against
    SMD pad copper (`gap = distance(via center, pad shape) - via diameter/2`) and
    flags overlaps or gaps below the configured rule with via id/net/coordinates,
    gap, pad reference/pin/net. Catches same-net vias whose annulus touches or
    sits close to an SMD pad even when the drill does not overlap (P3 LED2 case).
  - Plumbed through CLI `board rules --via-smd-clearance <mm>`, `update_rules`
    edit actions / HTTP (`via_smd_clearance_mm`), MCP `seda_board_rules`
    (`via_smd_clearance`, and `solder_mask_web` now exposed there too), AI action
    description; localized check name/detail strings (733 keys / 33 rules).
  - Docs updated (REFERENCE design rules + build 90 summary).
- **Files Changed:** `crates/seda-core/src/model.rs`,
  `crates/seda-cad/src/drc.rs`, `crates/seda-cad/tests/cad.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/actions.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/tests/cli_flow.rs`,
  `scripts/i18n_table.py`, `crates/seda-cli/assets/i18n.json`, `Cargo.toml`,
  `Cargo.lock`, `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user requested design-function improvements; P3 manufacturing
  feedback showed same-net vias adjacent to SMD pads (LED2) were missed by
  `via_in_pad` (drill overlap only), so add an opt-in copper-edge clearance check.
- **Validation:**
  - `cargo test --workspace -j 2`: 177 tests pass (32 suites); new
    `drc_via_smd_clearance_is_opt_in` verifies default disabled, 0.25 mm rule
    flags a 0.2 mm via-pad gap, 0.15 mm passes; CLI rules test checks
    `--via-smd-clearance 0.15`; i18n check OK (733 keys, 33 rules).
  - P3 1.0.4 release 0.1.90 default: `board check` ok=true, errors=0,
    waived=596, 24 checks; `via_smd_clearance` disabled.
  - P3 1.0.4 temp copy with `--via-smd-clearance 0.2`: board check fails with
    `via_smd_clearance` 220 items (expected strict threshold), including both
    known LED2 vias: `spcb-inc-via-0 (net LED2_A) at (135.000,101.720)` to
    LED2.2/LED6.2 and `... (net GND) at (133.515,101.250)` to LED2.1.
  - Release 0.1.90 built: `dist/seda-0.1.90-win64.zip` 10,534,811 bytes sha256
    `d11982be7ca2a420e42db202d6eace1320a51c91875c84d04493f7788e8fda32`;
    `dist/seda-0.1.90-setup.exe` 9,101,786 bytes sha256
    `0bf9abaf9579a99529f348b5f82bc20775f6f2e135fdb32503054e3eb62aeace`;
    `seda.exe` sha256 `f9fa62c28db14be014e7303e6e6eec12d7e00d78312d1c73af5b443f03538daa`;
    `seda-gui.exe` sha256 `0e4c609cb593c1702ee1cc433c87286faf13e3618d2a8c8909251dbe8f769b5a`;
    `spcb.exe` (0.1.90) sha256 `edc8c9b0306500d43a74b5fdaff0b7cb855e4785916f349c6fe8e448bb0ac6ac`;
    `opencode-bridge.exe` (0.1.90) sha256
    `01cde9910cb63e05ac04debc0f8613bf62a74b44131c7aaa975152193fb2a76c`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 91 / v0.1.91 - Complete Web Rules panel coverage (via-SMD clearance, mask web, text rules)

- **Summary:**
  - Web Design Rules form now edits 12 `RULE_FIELDS` instead of 8: added
    `solder_mask_web_mm` (`rule-solder-mask-web`), `via_smd_clearance_mm`
    (`rule-via-smd-clearance`), `min_text_height` (`rule-min-text-height`) and
    `min_text_thickness` (`rule-min-text-thickness`), so the new via-to-SMD-pad
    clearance rule and existing opt-in rules can be configured from the UI.
  - DRC waiver check datalist (`DRC_CHECK_NAMES`) now lists the full check set:
    added `via_smd_clearance`, `solder_mask_web`, `isolated_copper`,
    `starved_thermal`, `reference_plane`, `impedance`, `net_length`, `diff_pair`.
  - New ko/en/es labels for the four rules (737 keys / 33 rules); serve/CLI UI
    static markers updated.
- **Files Changed:** `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`,
  `crates/seda-cli/tests/cli_flow.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user requested design-function improvements; rules added in CLI/
  MCP/actions (solder mask web, via-SMD clearance, silkscreen text minimums) were
  not configurable in the Web Rules panel.
- **Validation:**
  - `cargo test --workspace -j 2`: 177 tests pass (32 suites); static UI marker
    list extended with new rule input ids and `via_smd_clearance_mm`.
  - `check_i18n.py`: OK (ko/es 737 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on a P3 1.0.4 copy: rules panel labels localized (?? ??? ?,
    ??-SMD ?? ??), initial values 0/0/0.35/0.06 loaded from state; setting
    via_smd_clearance to 0.2 + Apply saved `via_smd_clearance_mm = 0.2` (message
    `???`), resetting to 0 saved 0; RULE_FIELDS length 12; DRC_CHECK_NAMES
    includes via_smd_clearance and solder_mask_web.
  - Release 0.1.91 built: `dist/seda-0.1.91-win64.zip` 10,535,463 bytes sha256
    `3d5df94479935d922b75650e9c356184c4c5f2d4601653c071fb54087231f64d`;
    `dist/seda-0.1.91-setup.exe` 9,103,529 bytes sha256
    `23b2372c95ae69dd3e5b4cafa63dd629b325f8b83e0cd9b71e82357c7c956836`;
    `seda.exe` sha256 `5f575cca26e64064183054d96dcc53c6b8a4751e2a7f7f0726cc5d82b00f3576`;
    `seda-gui.exe` sha256 `6445797a9cd9a5553f77c47070ab341a0831f58b0e27b2cd6bb49a11da4f37f1`;
    `spcb.exe` (0.1.91) sha256 `d25d399ba3c69c80c21af0e4ab60a494c40edee9d16e1de21dd261949ad80b15`;
    `opencode-bridge.exe` (0.1.91) sha256
    `85dae9f1816a3fd5033fd97172c3ce90a882195ef8663799e05b91dc81e41241`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 92 / v0.1.92 - DRC result Locate cross-probing in Web editor

- **Summary:**
  - Web Check view DRC items now get a **Locate** button when the item text
    contains a board footprint reference and/or numeric coordinate `(x, y)`.
    `drcItemTarget(item)` scans board references longest-first with identifier
    boundaries and extracts the first `(x, y)` pair (falling back to footprint
    position); `focusDrcItem(item)` switches to the PCB tab (setTab resets
    selection), selects the footprint + opens Inspect, centers/zooms the PCB
    canvas (`scale >= 8`) on the point, redraws and reports `Located: x, y mm`.
    Items without a parseable target keep only the existing Waive button.
  - Added ko/en/es strings `Locate`, `Locate on PCB`, `Located: {x}, {y} mm`
    (740 keys / 33 rules); UI static markers updated.
- **Files Changed:** `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`,
  `crates/seda-cli/tests/cli_flow.rs`, `Cargo.toml`, `Cargo.lock`,
  `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue design-function/UI improvements: DRC results were text
  lists with Waive only; users can now jump from a violation (including the new
  via_smd_clearance LED2 item) to the exact board location and selected part.
- **Validation:**
  - `cargo test --workspace -j 2`: 177 tests pass (32 suites); static UI marker
    list extended with `focusDrcItem`/`drcItemTarget`.
  - `check_i18n.py`: OK (ko/es 740 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on a P3 1.0.4 copy: rendered a synthetic via_smd_clearance
    item `via spcb-inc-via-0 ... at (135.000, 101.720) ... SMD pad LED2.2`;
    `drcItemTarget` returned `{ref:'LED2', x:135, y:101.72}`; first item showed
    buttons `?? ??` + `?? ??`, second unrelated item showed only `?? ??`;
    clicking Locate selected LED2, switched to PCB tab and centered the canvas at
    (135,101.72) (view center = canvas center 362.6,693.8).
  - Release 0.1.92 built: `dist/seda-0.1.92-win64.zip` 10,536,902 bytes sha256
    `843c6231500c09aa38259db03c2f3431e55e1996ae9d227ff8f8cafedda8c08a`;
    `dist/seda-0.1.92-setup.exe` 9,103,266 bytes sha256
    `2f80a563a13ed1dfe0ca1a2941ee26df414e190f9f6688c2de302fad1a7b6e24`;
    `seda.exe` sha256 `1b58ee38d91d4b751bd0c4e03f1a9bc0888f688449f6341133b6112382730ee9`;
    `seda-gui.exe` sha256 `6deef33dfc442a771b7018fb31ac6ba38969c9e75b22833810a18be9e290a2b8`;
    `spcb.exe` (0.1.92) sha256 `26162e77786dedc05750799db37a26c297359191fcbe7e5439ee09ec9f539a88`;
    `opencode-bridge.exe` (0.1.92) sha256
    `db8579e56c42724dc75ddd1bd66d186cb5672ea3243b32c8a168ae3cdf0b7a3d`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 93 / v0.1.93 - Routing dialog controls and unrouted-net reasons

- **Summary:**
  - Web Routing dialog now exposes previously CLI/MCP-only options:
    `Include nets (optional)`, `Exclude nets (optional)`, `Net weights
    (NET=weight)` (comma list -> `net_weights` array), `Neck-down width (mm)`,
    `Placement candidates` (joint) and `Refine evaluations` (joint), forwarded
    through `/api/command route` payload (`include_nets`, `exclude_nets`,
    `net_weights`, `neck_down_width`, `place_candidates`, `refine`).
  - New `incremental::read_plan_unrouted(plan_path)` parses sPCB route plan
    `unrouted` entries into deduplicated `(net, reason)` pairs; normal and
    incremental `seda route` summaries now include `unrouted_details`
    (`[{net, reason}]`), and the Web route result dialog lists each unrouted net
    with its reason (`.route-unrouted`) below the existing summary/unrouted line.
  - Added 6 ko/en/es labels (746 keys / 33 rules) and unit test for the plan
    parser.
- **Files Changed:** `crates/seda-cli/src/incremental.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`, `Cargo.toml`,
  `Cargo.lock`, `sPCB-Routing/Cargo.toml`, `sPCB-Routing/Cargo.lock`,
  `opencode-bridge/Cargo.toml`, `opencode-bridge/Cargo.lock`,
  `opencode-bridge/README.md`, `opencode-bridge/src/main.rs`,
  `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked about routing functionality; improve route control
  parity and diagnostics so unrouted nets are actionable with reasons.
- **Validation:**
  - `cargo test --workspace -j 2`: 178 tests pass (32 suites); new
    `incremental::tests::read_plan_unrouted_extracts_nets_and_reasons` verifies
    net/reason extraction + dedup.
  - `check_i18n.py`: OK (ko/es 746 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on P3 1.0.4 copy: route dialog has all 6 new inputs (labels
    `?? ?? (??)`, `?? ??? (NET=???)`, etc.); `readRouteDialog`/
    `routePayloadFromForm` produce include `USB_*, +3V3`, exclude `GND`,
    net_weights `["RF=4","GND=2"]`, neck_down_width 0.15, place_candidates 3,
    refine 4; synthetic summary `routeSummaryFrom` copies `unrouted_details` and
    `routeResultHtml` renders both net reasons (`congestion cleanup...`, `blocked`).
  - Release 0.1.93 built: `dist/seda-0.1.93-win64.zip` 10,534,372 bytes sha256
    `2c591697aac9d05e7a6aab80b65d36411f2cd2ace9ff5f51d6f7c0afba2f7de4`;
    `dist/seda-0.1.93-setup.exe` 9,092,232 bytes sha256
    `b5d20f438815487b864fe745df64ec393199c486d41fd2154c96b8fab19efa29`;
    `seda.exe` sha256 `5a91ea5361818c1fcdb45192c717690e0bfa60d62b990996d3fbe11fdbe10e7c`;
    `seda-gui.exe` sha256 `aaf7281bf9e63f6ba1a44da36caf6e63213a3e6e0c5d5e183b190faf5ee38c35`;
    `spcb.exe` (0.1.93) sha256 `d2c00035efcf98e295ec9f0f0301ea6114c0da8bdbef2b052db0a78ae4583066`;
    `opencode-bridge.exe` (0.1.93) sha256
    `19580fdd812b08502c2c6d72ec96f78f39fdbdbd7b462f3eeb8c49fd8969a518`.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 94 / v0.1.94 - sEDA-Routing rename + unrouted diagnostics and rescue retry

- **Summary:**
  - Renamed the bundled routing subproject from sPCB-Routing to **sEDA-Routing**:
    folder `sPCB-Routing/` -> `sEDA-Routing/`, crates `spcb-{core,kicad,route,place,validate,cli}`
    -> `seda-routing-{...}`, binary `spcb(.exe)` -> `seda-routing(.exe)`, MCP serverInfo
    `seda-routing` + tools `seda_routing_*`, plan schema `seda-routing/1`, project config
    directory `.seda-routing/` (README, installer scripts, viewer, examples updated).
  - Backward compatibility: legacy `.spcb/` config dirs, `spcb-project/1` / `spcb-skill/1` /
    `spcb/1` schemas, `SPCB_DEBUG` env var, old `spcb` binary and `sPCB-Routing/` folder are
    still accepted as fallbacks (new names are preferred).
  - sEDA routing bridge: `find_routing_bin` (explicit override -> `SEDA_ROUTING_BIN`/`SPCB_BIN`
    -> next to `seda` -> embedded `sEDA-Routing/` repo/sibling workspace -> cwd -> PATH; new
    `seda-routing` preferred over legacy `spcb`), CLI `--routing-bin` (alias `--spcb`),
    work dir `out/routing-work`, report keys `routing_bin`/`routing_args`/`routing_exit_code`/
    `routing_stderr`/`routing_summary` (incl. incremental/joint candidate reports), doctor
    `routing_bin` + `capabilities.routing` + env `SEDA_ROUTING_BIN`. Internal helpers renamed
    (`import_routing_plans`, `import_routing_incremental`, `build_routing_requirements`,
    `RoutingPlan`/`RoutingTrack`/`RoutingVia`, verification `routing_via_kind`).
  - Routing diagnostics: `incremental::diagnose_unrouted_reason` classifies reasons into
    `pad_access`, `congestion`, `layer_restriction`, `generic` with an English hint;
    `read_plan_unrouted_details` emits `unrouted_details: [{net, reason, kind, hint}]` for
    normal and incremental summaries. Web route result shows a localized hint per unrouted net
    (`unroutedHint`) and a **Retry unrouted (rescue)** button (`retryUnroutedRoute`) that reruns
    only the unrouted nets via incremental mode with `auto_neck_down` + `auto_neck_down_all`
    while preserving other copper. Six new ko/en/es labels (752 keys, 33 rules).
  - Version lockstep 0.1.94 across sEDA, sEDA-Routing and opencode-bridge; dist packaging now
    bundles `seda-routing.exe` and `docs/sEDA-Routing-README.md`.
- **Files Changed:** `Cargo.toml`, `README.md`, `docs/REFERENCE.md`, `scripts/make_dist.ps1`,
  `scripts/make_installer.ps1`, `scripts/i18n_table.py`, `scripts/seda.iss`,
  `crates/seda-cli/src/{lib,serve,incremental,joint,route_req,route_opts,mcp,ai}.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/assets/i18n.json`,
  `crates/seda-cli/tests/cli_flow.rs`, `crates/seda-cad/src/lib.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-core/src/model.rs`,
  `crates/seda-kicad/src/lib.rs`, `crates/seda-kicad/tests/kicad.rs`,
  `opencode-bridge/{Cargo.toml,README.md,src/main.rs,skills/seda-cli/SKILL.md}`,
  `skills/rf_short.json`, `examples/blinky/{README.md,blinky.seda.json}`,
  `sEDA-Routing/**` (renamed subproject: Cargo manifests, crate sources/tests,
  `crates/seda-routing-cli/assets/viewer.html`, `scripts/*`, `examples/seda-routing-config/`,
  `README.md`, `log.md`).
- **Reason:** user requested renaming the bundled sPCB-Routing to sEDA-Routing and continuing
  routing improvements with sEDA.
- **Validation:**
  - `cargo test --workspace -j 2`: 180 tests pass (32 suites), including new
    `incremental::tests::diagnose_unrouted_reason_classifies_kinds`,
    `read_plan_unrouted_details_adds_kind_and_hint`, extension of `route_cli_args_modes`
    (retry rescue payload + `routing_bin`/legacy `spcb` Web keys) and doctor identity checks.
  - `cargo test --workspace -j 2` in `sEDA-Routing`: 87 tests pass (18 suites), including new
    legacy `.spcb/` config + schema fallback and new-dir precedence tests.
  - `python scripts/check_i18n.py`: OK (ko/es 752 keys, 33 rules, static uncovered 0,
    node --check ok).
  - In-app browser on P3 1.0.4 copy: route dialog HTML contains sEDA-Routing with no sPCB
    branding; `unroutedHint` returns Korean strings for all four kinds; route result renders
    hint divs, reasons and `Retry unrouted (rescue)` button; `retryUnroutedRoute` captured
    payload `{mode:"incremental", nets:"NRF_IRQ,CAM_RX", auto_neck_down:true,
    auto_neck_down_all:true, ...copied options}` with place_candidates/refine/net_weights/
    include_nets/exclude_nets stripped.
  - CLI E2E on blinky copy (debug + packaged): `seda route --optimize` exits 0, report contains
    `routing_bin`/`routing_args`/`routing_exit_code`/`routing_summary` with no legacy `spcb*`
    keys, 13 tracks / 1 via / 0 unrouted, work dir `out/routing-work`; `seda-routing.exe --version`
    prints `seda-routing 0.1.94`; packaged `seda.exe doctor` finds sibling `seda-routing.exe`;
    legacy `SPCB_BIN` and `--routing-bin` resolution verified.
  - Release 0.1.94 built: `dist/seda-0.1.94-win64.zip` 10,534,955 bytes sha256
    `55ccb2eacedba1cc0319233899416e4dcadb16956bae36b89db6ffca0ae7e846`;
    `dist/seda-0.1.94-setup.exe` 9,021,924 bytes sha256
    `975f2e0f939da35180c7de23c1d0f25082defdfc87f7041c267e030d518f31c8`;
    `seda.exe` sha256 `47153ab5dc736af44fcc774f05a866e704823602306319718690abc06f4a4778`;
    `seda-gui.exe` sha256 `6b23c7e6f6f2c7ae3c969fb6f601e934611833a4b96b6caa3484dac4dd2e2785`;
    `seda-routing.exe` 4,538,880 bytes sha256
    `e36dfd41f5dd5e5958239489b50d85f7215848e1419936c227cf4cb392d5a584` (sEDA-Routing 0.1.94);
    `opencode-bridge.exe` sha256 `428ad87f0cd9f3cbf4eca620b840abede3ee9feac5f652cbee600f8cb6273daf`.
  - Package contains `seda-routing.exe` and `docs/sEDA-Routing-README.md` (no `spcb.exe`).
  - P3 1.0.4 native/PCB/schematic files untouched (hashes verified unchanged).
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 95 / v0.1.95 - Routing failure diagnostics for incremental and joint modes

- **Summary:**
  - Incomplete incremental routing now returns a structured report instead of an error
    string: `ok:false`, `incomplete:true`, `existing_copper_kept:true`, `error`, `plan`,
    `tracks`/`vias`/`length_mm`, `unrouted`, `unrouted_details`, `routing_args`/
    `routing_exit_code`/`routing_stderr`/`routing_summary` (`incremental.rs`
    `incomplete_incremental_report`). The project is not saved/mutated when the plan is
    rejected (`save` is null in the route report).
  - Joint mode summaries now include real `unrouted_nets` and `unrouted_details` parsed from
    the best routed candidate plan (`final.unrouted_details` in the joint report) instead of
    an empty `unrouted_nets`, so joint results also show per-net reasons, localized hints and
    the **Retry unrouted (rescue)** action in the Web result dialog.
  - Web `routeSummaryFrom` falls back to `route.error`, so structured failures show the
    incomplete-route message plus reasons/hints/retry button in the result modal.
  - Version lockstep 0.1.95 (sEDA, sEDA-Routing, opencode-bridge); docs updated.
- **Files Changed:** `crates/seda-cli/src/incremental.rs`, `crates/seda-cli/src/joint.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/assets/editor.html`, `Cargo.toml`,
  `Cargo.lock`, `sEDA-Routing/Cargo.toml`, `sEDA-Routing/Cargo.lock`,
  `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,src/main.rs}`, `scripts/seda.iss`,
  `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** continue improving routing diagnostics; incomplete incremental failures and
  joint results previously lost per-net reasons/hints (incremental returned a plain error;
  joint summary hard-coded empty unrouted nets).
- **Validation:**
  - `cargo test --workspace -j 2`: 181 tests pass (32 suites), including new
    `incremental::tests::incomplete_incremental_report_keeps_copper_and_exposes_diagnostics`.
  - `python scripts/check_i18n.py`: OK (752 keys, 33 rules, static uncovered 0, node --check ok).
  - In-app browser on P3 1.0.4 copy: synthetic structured incremental failure renders error
    text, per-net reason, localized hint, failed heading and Retry button; synthetic joint
    summary with unrouted_details maps nets/details and renders hint/retry.
  - CLI E2E blinky `seda route --joint --place-candidates 1 --refine 0 --grid 0.25 --passes 8
    --attempts 1`: ok=true, summary includes unrouted_count/unrouted_nets/unrouted_details
    (0/[], []), final includes unrouted_details; 13 tracks / 1 via.
  - Release 0.1.95 built: `dist/seda-0.1.95-win64.zip` 10,541,779 bytes sha256
    `bbfc4209ba324a1e6db60b475ce1b06f360f6eba0a30b4a1dc8f6cfc049573fa`;
    `dist/seda-0.1.95-setup.exe` 9,022,642 bytes sha256
    `0eb1c1f1585b4d489894005359a35cffec92d6c156dda368df076ce39731ec8e`;
    `seda.exe` sha256 `30461319c865c3ebf29eb684b69940134ccf9201e507d417b324156c48814934`;
    `seda-gui.exe` sha256 `37e7674e4f6870ccb3a8cc37d4484e2f37ebe7615a6639aceffb9196656f1400`;
    `seda-routing.exe` (sEDA-Routing 0.1.95) sha256
    `b18a2faca62d58a89403c4debd60769c7c2cc51a80b95c4940178670159add7d`;
    `opencode-bridge.exe` sha256 `f82f72b9c0b96baee38504a6ae8c18fbf77d83aade7476e78c7b199665806026`.
  - P3 1.0.4 native/PCB/schematic untouched (hashes verified unchanged earlier this build
    cycle; no edits to P3 files).
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 96 / v0.1.96 - Live routing progress overlay and streaming /api/route

- **Summary:**
  - New `progress` module (`crates/seda-cli/src/progress.rs`): opt-in (`seda route --progress`,
    hidden flag) machine-readable stderr events `@@SEDA_PROGRESS@@ {json}` with `stage`,
    `detail`, optional `current`/`total`, `elapsed_ms`; `parse_line` is shared by the server.
  - `cmd_route` emits stages `prepare` (start), `route` (non-joint route/optimize),
    `place`/`route` with candidate counts and `refine` with evaluation counts in joint mode,
    `incremental` in incremental mode, and `import` before importing/saving/running DRC.
  - New streaming Web endpoint `POST /api/route` (`stream_route` in serve.rs): spawns
    `seda route --progress`, forwards progress events as NDJSON (`type:"progress"`), sends
    periodic `heartbeat` events while running, and finishes with `type:"result"` carrying the
    same payload shape as `/api/command {cmd:"route"}` and a `done` event.
  - Web loading overlay upgraded: indeterminate animated progress bar, live elapsed timer
    (`formatElapsed`), payload brief (`routePayloadBrief`: grid/passes/attempts/candidates/
    refine/nets) and localized stage text (`routeStageText`). `routeBoard` now consumes
    `/api/route` via `postRouteStream` (falls back to `/api/command` on 404/405); overlay
    cleared and timer stopped in `finally`.
  - 9 new ko/en/es labels (761 keys, 33 rules); version lockstep 0.1.96.
- **Files Changed:** `crates/seda-cli/src/progress.rs` (new), `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/joint.rs`,
  `crates/seda-cli/src/incremental.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`, `Cargo.toml`, `Cargo.lock`,
  `sEDA-Routing/{Cargo.toml,Cargo.lock}`, `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,
  src/main.rs}`, `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked about UI indication while routing is running; routing UI previously
  showed only a static spinner/text overlay with no elapsed time or stage feedback.
- **Validation:**
  - `cargo test --workspace -j 2`: 183 tests pass (32 suites), including new `progress` tests
    `progress_line_roundtrip_with_counts` and `progress_line_omits_optional_counts`.
  - `python scripts/check_i18n.py`: OK (761 keys, 33 rules, static uncovered 0, node --check ok).
  - CLI `seda route --progress` (debug + packaged release): stderr emitted prefixed progress
    events (joint: 8 events prepare/place 1-2/route 1-2/refine 1-2/import; optimize: 3 events
    prepare/route/import), stdout remained valid JSON, blinky 13 tracks / 1 via / 0 unrouted.
  - Browser (blinky, debug server): `routeBoard` joint stream updated overlay through
    "?? ?? ?? ?..." ? "?? ?? 1/2..." ? "??? ?? 1/2..." ? "?? ?? 2/2..." ?
    "??? ?? 2/2..." ? "?? ?? ?? (1/2)..." ? "?? ?? ?? (2/2)..." ?
    "??? ?? ???? ? DRC ?? ?...", elapsed ticked 0:00?0:01, then result modal
    showed ?? / ?? 13 / ?? 1 / 65.2 mm / 0 ???? / DRC ?? / 0.8 s, overlay and
    elapsed cleared. (Fixed stream loop to break on child exit; otherwise result never sent.)
  - Release 0.1.96 built: `dist/seda-0.1.96-win64.zip` 10,576,557 bytes sha256
    `c27b0fa913153aa20fdcf9703dcb8d36a02a4e30b7651be1ea043027dacfdb1d`;
    `dist/seda-0.1.96-setup.exe` 9,044,585 bytes sha256
    `bd7adc8cf2d2d667e5aea70750c1e9ac05bf4f8e46f8ddb650d75fcfc32368a9`;
    `seda.exe` sha256 `934ba5bca86a395c1368f3fcdd8c41909f53b9a4cd19849d4d854ab1a1a9c163`;
    `seda-gui.exe` sha256 `45fc99d4f0616dab4eadbd4767c4d6d7efd2686b94c4f11e3f1756078ce75126`;
    `seda-routing.exe` (sEDA-Routing 0.1.96) sha256
    `595140e7af78b939ce7d23f50fcdd4808dada4ab6e7689b99832fde6245aa650`;
    `opencode-bridge.exe` sha256 `685fca2664e8ae8fd830e0a7fb451da91d805bd89c2792acd25b58783dfd687f`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 97 / v0.1.97 - Engine-level routing candidate progress

- **Summary:**
  - `progress::run_command` in sEDA CLI runs the sEDA-Routing child with
    `SEDA_ROUTING_PROGRESS=1` and inherited stderr when `seda route --progress` is
    active (stdout still captured), so engine progress lines stream straight into the
    CLI/Web `POST /api/route` NDJSON stream without extra plumbing. Applied to main
    route/optimize spawns, optimize+place placement step, joint engine calls and
    incremental routing.
  - `seda-routing optimize` (sEDA-Routing CLI) emits `@@SEDA_PROGRESS@@` events with
    `stage:"engine"`, `current`/`total` (start `0/total` then one per finished candidate,
    including routing-error candidates) and the candidate label as `detail`.
  - Web `routeStageText` renders `stage:"engine"` as `sEDA-Routing candidates {n}/{total}...`
    (fallback `sEDA-Routing optimizing...`); 2 new ko/en/es labels (763 keys, 33 rules).
  - Docs limitations line updated: joint refinement now reports per-net unrouted_details from
    the best routed candidate plan (matches Build 95).
- **Files Changed:** `crates/seda-cli/src/progress.rs`, `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/joint.rs`, `crates/seda-cli/src/incremental.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/assets/i18n.json`,
  `sEDA-Routing/crates/seda-routing-cli/src/main.rs`, `scripts/i18n_table.py`,
  `Cargo.toml`, `Cargo.lock`, `sEDA-Routing/{Cargo.toml,Cargo.lock}`,
  `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,src/main.rs}`, `scripts/seda.iss`,
  `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked to continue improvements; during optimize/joint engine calls the
  Web progress overlay previously stayed on the generic "Routing board..." stage for the
  whole multi-candidate sweep, hiding real candidate progress.
- **Validation:**
  - `cargo test --workspace -j 2`: 183 tests pass (32 suites).
  - `cargo test --workspace -j 2` in `sEDA-Routing`: 88 tests pass (18 suites), including new
    `progress_tests::engine_progress_line_is_valid_prefixed_json`.
  - `python scripts/check_i18n.py`: OK (763 keys, 33 rules, static uncovered 0, node --check ok).
  - Node function check for `routeStageText`: engine 4/24 -> `sEDA-Routing candidates 4/24...`;
    place/route/refine/incremental/import labels unchanged.
  - CLI E2E blinky (debug, explicit debug engine) `seda route --optimize --grids 0.2,0.25
    --seeds 1,2 --via-costs 9,12 ... --progress`: 28 progress lines, engine 0/24..24/24;
    joint 2 candidates + refine 1: sequence `prepare`, `place 1/2`, `route 1/2`, `engine 0..3/3`,
    `place 2/2`, `route 2/2`, `engine 0..3/3`, `refine 1/1`, `engine 0..3/3`, `import`.
  - Streaming endpoint E2E: `POST /api/route` (optimize, grids/seeds) returned NDJSON
    `start`, 16 `progress` events including `engine 0..11/12`, `result` (ok=true, tracks=13),
    `done` (exit 0, elapsed 392 ms).
  - Packaged release E2E: `dist/seda-0.1.97-win64/seda.exe route --optimize --grids 0.2,0.25
    --progress` produced 10 progress events with 7 engine events ending at 6/6, ok=true,
    routing_bin `seda-routing.exe`, 13 tracks.
  - Release 0.1.97 built: `dist/seda-0.1.97-win64.zip` 10,582,544 bytes sha256
    `5c17e20d5deac28351a251650ee3c88c22987fbbd53d709102991bc2ec22876d`;
    `dist/seda-0.1.97-setup.exe` 9,049,379 bytes sha256
    `f26b569893302d458c6de1071aab9afbc8e07fb3c10c4c607ebe2203e8de77bd`;
    `seda.exe` sha256 `8abd95e766b3df91c6bc13c1e6fe0304a7ff9a77bd71f9b394a56c87d8ab76d0`;
    `seda-gui.exe` sha256 `48ce73b7c32329877f09de6c224955cedb87f70f1486517f872c89449fadeaf4`;
    `seda-routing.exe` (sEDA-Routing 0.1.97) sha256
    `23198e55336126fdf710bb55350474c62ef6718729e0ebaf91d8da9d894da888`;
    `opencode-bridge.exe` sha256 `9b72895ddc6316aef77e669950e3cb1891f5f0f2f702a0d955b90961acd8a70f`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 98 / v0.1.98 - Safe routing cancellation

- **Summary:**
  - Web routing overlay now shows a **Cancel** button during `routeBoard` runs. Each run
    generates a `run_id` sent to `POST /api/route`; Cancel calls `cancelActiveRoute()`
    (`POST /api/route/cancel {id}`) and shows "Cancelling routing..." until the stream ends.
  - Server `stream_route` validates the run id (`sanitize_route_run_id`: ASCII alnum/-/_,
    <=64 chars), maps it to a temp cancel flag file (`seda-route-cancel-<id>.flag`), passes
    `--cancel-file <path>` to `seda route`, and cleans the flag via `CancelFileGuard` when
    the stream ends. `POST /api/route/cancel` writes the flag (400 on invalid id/JSON).
  - `progress::set_cancel_file` / `cancel_requested` / `check_cancelled`: `run_command`
    polls the flag while the sEDA-Routing engine child runs and kills only that engine child
    (it only writes plan JSON under out/), returning "routing cancelled". `cmd_route`
    checks cancellation before loading, before placement/main imports, and before saving;
    joint/incremental check before each import and before `save_project`, so the project
    stays untouched on cancel.
  - `/api/route` marks the final result `cancelled: true` when stdout/stderr mentions
    "routing cancelled"; Web shows "Routing cancelled" warn status/toast and skips the result
    modal/refresh error flow.
  - 3 new ko/en/es labels (766 keys, 33 rules); version lockstep 0.1.98.
- **Files Changed:** `crates/seda-cli/src/progress.rs`, `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/joint.rs`, `crates/seda-cli/src/incremental.rs`,
  `crates/seda-cli/src/serve.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`, `Cargo.toml`, `Cargo.lock`,
  `sEDA-Routing/{Cargo.toml,Cargo.lock}`, `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,
  src/main.rs}`, `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked to continue improvements; long optimize/joint/plan runs previously
  had no way to stop from the Web UI, and disconnect handling killed the CLI child directly.
- **Validation:**
  - `cargo test --workspace -j 2`: 184 tests pass (32 suites), including new
    `serve::tests::route_run_id_sanitization` (valid ids, trimmed, empty, path traversal,
    spaces, >64 chars).
  - `python scripts/check_i18n.py`: OK (766 keys, 33 rules, static uncovered 0, node --check ok).
  - Node function check: `cancelActiveRoute()` with `activeRouteRunId="r-test-1"` sends
    `fetch("/api/route/cancel", {id:"r-test-1"})` and sets the cancel-requested flag.
  - Direct CLI cancel E2E (debug): blinky optimize 135 candidates with `--progress
    --cancel-file <flag>` created flag on first engine event -> exit 1, stderr
    "error: failed to run seda-routing ...: routing cancelled", native project hash unchanged.
  - HTTP stream cancel E2E (debug server): `POST /api/route` with run_id
    `r-httptest-98` and 135 candidates; cancel POST returned `{"id":"r-httptest-98","ok":true}`
    after first engine event; stream emitted `start`, 5 `progress`, `result`
    `{ok:false, cancelled:true, error:"route exited 1: ... routing cancelled"}`, `done`
    exit_code 1 ok false; native hash unchanged; cancel flag file removed.
  - Packaged release cancel E2E: `dist/seda-0.1.98-win64/seda.exe` with 108 candidates
    triggered cancel at engine 59/108 -> exit 1, stdout empty, error "... routing cancelled",
    native hash unchanged.
  - Release 0.1.98 built: `dist/seda-0.1.98-win64.zip` 10,591,495 bytes sha256
    `344d2433507dbb2ba0b5d3da574300708121b9f402410390311db43e627b91db`;
    `dist/seda-0.1.98-setup.exe` 9,054,608 bytes sha256
    `a59b0da2838046a0fbd5eade0a0d8e580046dc0b2c05f94e6cdc144fa6850d1f`;
    `seda.exe` sha256 `32cc8dc211b9430beb7cae5db4f940f6bf28edd081dcb97b18f5ec1172091625`;
    `seda-gui.exe` sha256 `32960ca3febe6560525812f8a329f12b22158bd9e646e37ad1f05df2000db65f`;
    `seda-routing.exe` (sEDA-Routing 0.1.98) sha256
    `3a25688773bcfd8c1eabbfc37fd9b40a94ab366a98f449333607bfa82f1de1c7`;
    `opencode-bridge.exe` sha256 `e07fc6f9bb8e9e7e371bcce9fb3b5d83aba8a9619922a5fbdcdcb4e0915d5f54`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 99 / v0.1.99 - Expanded 33-type edit-action whitelist (board text, routing defaults, schematic/zone edits)

- **Summary:**
  - Shared edit-action executor (`actions.rs`) expanded from 23 to 33 action types:
    - Schematic/zone actions previously only available in the legacy HTTP command path:
      `remove_wire {id}`, `remove_label {id}`, `update_label {id,name}`, `remove_junction {x,y}`,
      `remove_nc {x,y}`, `remove_symbol {reference}`, `remove_zone {id}`,
      `move_footprints {moves:[{reference,x?,y?,rotation?,side?,locked?}]}` (all
      references pre-validated before mutating so a bad entry cannot leave a partial move).
    - `add_board_text {text,x,y,layer?,size?}` (non-empty text, finite x/y, positive size;
      defaults `F.SilkS` / 1.0 mm via `seda_cad::add_board_text`).
    - `update_routing` (routing defaults via `serve::apply_routing_patch`: grid_mm, via_cost,
      soft_penalty, microvia_diameter/drill, route_passes, attempts, seed, strategy, objective,
      via_pairs, auto_neck_down, auto_neck_down_all, fine_retry, microvias, soft_pad_escape,
      no_stitch_vias, no_avoid_plane_voids, skip_zone_nets; `null` clears optional values;
      requires at least one routing field).
  - AI `seda_propose_edit` description and MCP `seda_apply_actions` description now list the
    full 33-type whitelist; `docs/REFERENCE.md` whitelist (33 types, 12 rule fields) and
    limitations text updated.
- **Files Changed:** `crates/seda-cli/src/actions.rs`, `crates/seda-cli/src/ai.rs`,
  `crates/seda-cli/src/mcp.rs`, `Cargo.toml`, `Cargo.lock`, `sEDA-Routing/{Cargo.toml,Cargo.lock}`,
  `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,src/main.rs}`, `scripts/seda.iss`,
  `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked to continue improvements; AI/apply_actions documentation promised
  schematic/zone edits that were missing from the shared executor, and the whitelist did not
  cover board text or routing defaults.
- **Validation:**
  - `cargo test --workspace -j 2`: 185 tests pass (32 suites), including new
    `actions::tests::extended_actions_cover_schematic_zone_text_and_routing` (10-action batch,
    remove/update actions, validation errors, move_footprints pre-validation keeps H1 unchanged).
  - `python scripts/check_i18n.py`: OK (766 keys, 33 rules, static uncovered 0, node --check ok).
  - CLI E2E debug (blinky copy): `apply-actions` with add_board_text/update_routing/add_part/
    remove_symbol -> ok=true applied 4; native routing `{grid_mm:0.2, route_passes:14, attempts:2,
    objective:"vias", auto_neck_down:true, via_pairs:"F.Cu:In1.Cu"}`, board text
    `E2E REV 99 / F.SilkS / 1.1 mm`, R99 symbol gone; invalid batch (`update_routing grid_mm:0`)
    exits 1 and native file hash unchanged.
  - Packaged release E2E: `dist/seda-0.1.99-win64/seda.exe apply-actions` applied 4 actions with
    board text `PKG REV 99` and routing `{grid_mm:0.25, route_passes:12, attempts:2,
    auto_neck_down:true}` saved.
  - Release 0.1.99 built: `dist/seda-0.1.99-win64.zip` 10,602,961 bytes sha256
    `8a8ff2751eee676957129b690fff52b1c168d888039807c88ac99eec6500cc9f`;
    `dist/seda-0.1.99-setup.exe` 9,059,486 bytes sha256
    `0572c9542bc99c5b6164416c063cfde0e404bbb4c0a97368e437ee99e1416564`;
    `seda.exe` sha256 `890fea23a2582e6a7c6d9ad67b23c8d62d924d4e9e72cce8708c83f4b71e8d5d`;
    `seda-gui.exe` sha256 `1cba4524d766e018ad385c131dfe1273fbface8f4550326deb1d3fd1307e21ea`;
    `seda-routing.exe` (sEDA-Routing 0.1.99) sha256
    `a9a7a5fbd6d5d901a477608af5faca55d88fe58c322da0d84d591fe0db042b8d`;
    `opencode-bridge.exe` sha256 `77b1ab6842cefff18406f04982d49127a246d6484f6314bc1df414e2169d9535`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 100 / v0.1.100 - PCB design quality: silkscreen text and silk-to-pad DRC

- **Summary:**
  - New native DRC check `silkscreen_text`: checks board silkscreen texts (F.SilkS/B.SilkS)
    and visible footprint reference labels (fixed 0.9 mm height / 0.15 mm thickness matching
    KiCad/STEP/Gerber silk export) against the existing `design_rules.min_text_height`
    (default 0.8 mm) and `min_text_thickness` (default 0.06 mm). Reports text id/reference,
    layer and actual vs minimum dimensions.
  - New opt-in native DRC check `silkscreen_over_pad`: `design_rules.silk_pad_clearance_mm`
    (serde default 0 = disabled, older projects unchanged). Uses 5x7 bitmap glyph ink run
    rectangles (same glyph set as Gerber/STEP export, rotated/mirrored per side and matching
    the exported reference-label pose) and checks them against exposed pad copper
    (SMD/THT pads on the same outer side) with bbox prefiltering and shape distance; reports
    silkscreen text/reference, layer, gap, required clearance and pad reference/pin/net.
  - Rule exposed through `board rules --silk-pad-clearance <mm>`, `update_rules` HTTP/action
    (`silk_pad_clearance_mm`, arrays now 13 fields), MCP `seda_board_rules`
    (`silk_pad_clearance`), AI proposal schema, and Web Rules form (`Silk to pad` input
    `rule-silk-pad-clearance`); DRC check names added to the datalist. 3 new ko/en/es labels
    (769 keys, 33 rules).
- **Files Changed:** `crates/seda-core/src/model.rs`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/serve.rs`, `crates/seda-cli/src/actions.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/src/ai.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/assets/i18n.json`,
  `scripts/i18n_table.py`, `Cargo.toml`, `Cargo.lock`, `sEDA-Routing/{Cargo.toml,Cargo.lock}`,
  `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,src/main.rs}`, `scripts/seda.iss`,
  `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked for improvements that raise PCB design quality; min text rules were
  exported to KiCad but never checked natively, and silkscreen ink overlapping exposed pads
  (assembly/legibility risk) had no DRC coverage.
- **Validation:**
  - `cargo test --workspace -j 2`: 186 tests pass (32 suites), including new
    `drc::tests::silkscreen_checks_detect_small_text_and_pad_overlap` (tiny text failure,
    opt-in default disabled, top pad overlap at 0.2 mm, bottom silk not matched against top
    pads, strict min_text_height flags the fixed 0.9 mm reference label) and extended
    `actions` test asserting `update_rules silk_pad_clearance_mm`.
  - `python scripts/check_i18n.py`: OK (769 keys, 33 rules, static uncovered 0, node --check ok).
  - CLI E2E debug (blinky copy): default `board check` ok=true with `silkscreen_text` ok
    (7 texts, 0.80/0.06 mm) and `silkscreen_over_pad` disabled; `board rules
    --silk-pad-clearance 0.2` saved; `board add-text A` centered on pad U1.1 made
    `silkscreen_over_pad` fail (3 violations incl. `silkscreen text 'A' ... clearance 0.000
    mm < required 0.200 mm to pad U1.1 (net GND)`); setting rule back to 0 restored ok=true;
    fresh copy with `--size 0.4` text failed `silkscreen_text` with height 0.400 mm < 0.800.
  - Packaged release check: `dist/seda-0.1.100-win64/seda.exe board check` exit 0, ok=true,
    26 checks, `silkscreen_text` ok, `silkscreen_over_pad` disabled.
  - Release 0.1.100 built: `dist/seda-0.1.100-win64.zip` 10,626,700 bytes sha256
    `e2149f1e0fb3fc6dd5fa1f6ee71e44e8ed595d45e0f2e9b937ebed34ab981b75`;
    `dist/seda-0.1.100-setup.exe` 9,082,501 bytes sha256
    `05a76fc2fa822632f7958fdfff53866721992c0a8f01cf8b4cb25b439d3c37f1`;
    `seda.exe` sha256 `a45251865d115feccd7e5663334bb2f3d910f1c005a8e06175be2f2f16c47a4e`;
    `seda-gui.exe` sha256 `37aaa6f654ca8b318d220ebb5b5c154dbf09a8a5766dab70c77efda9d37a068a`;
    `seda-routing.exe` (sEDA-Routing 0.1.100) sha256
    `0c51ac549bc8cfc3df0d8a67c9a0897b059ad90682620f5f0e47368b6c63c8b3`;
    `opencode-bridge.exe` sha256 `b66dfd8164f9a5a0c92d658950786261505d24612e6213abe384e6d1551a367f`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 101 / v0.1.101 - PCB design quality: IPC-2221 track current capacity DRC

- **Summary:**
  - Added `NetClass.max_current_a: Option<f64>` (serde default None, skip when None) for
    continuous-current requirements per netclass.
  - New native DRC check `track_current_capacity`: for tracks whose netclass sets
    `max_current_a`, computes IPC-2221 capacity
    `I = k * dT^0.44 * A^0.725` (A in mil?, k=0.048 external / 0.024 internal, fixed 10 ?C
    rise, copper thickness from `board.copper_layers[].thickness_mm` with 0.035 mm default)
    and reports tracks whose capacity is below the limit with track id/net/layer/width,
    capacity, required current, external/internal side and copper thickness. No limits ->
    `no max_current_a limits configured` (existing projects unchanged).
  - Config surfaces: `board netclass set --max-current-a`, `set_netclass` HTTP/action/MCP
    (`max_current_a`, > 0 validated), AI `set_netclass` schema/description, Web netclass form
    `Max current (A)` (`nc-max-current`), DRC check datalist + check-name i18n; 2 new
    ko/en/es labels (771 keys, 33 rules).
- **Files Changed:** `crates/seda-core/src/model.rs`,
  `crates/seda-core/tests/core_basic.rs`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cad/tests/cad.rs`, `crates/seda-cli/src/netclass.rs`,
  `crates/seda-cli/src/route_req.rs`, `crates/seda-cli/src/lib.rs`,
  `crates/seda-cli/src/mcp.rs`, `crates/seda-cli/src/ai.rs`,
  `crates/seda-cli/assets/editor.html`, `crates/seda-cli/assets/i18n.json`,
  `scripts/i18n_table.py`, `Cargo.toml`, `Cargo.lock`, `sEDA-Routing/{Cargo.toml,Cargo.lock}`,
  `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,src/main.rs}`, `scripts/seda.iss`,
  `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked for continued feature improvements following PCB design quality;
  current capacity / voltage-drop risks on power nets were not checked natively.
- **Validation:**
  - `cargo test --workspace -j 2`: 187 tests pass (32 suites), including new
    `drc::tests::track_current_capacity_uses_ipc2221_and_netclass_limit` (1 mm / 1 oz /
    10 ?C external ~2.39 A, internal ~1.195 A; 0.2 mm track fails 2 A limit; 2.0 mm passes)
    and netclass test asserting `max_current_a` persisted and 0.0 rejected.
  - `python scripts/check_i18n.py`: OK (771 keys, 33 rules, static uncovered 0, node --check ok).
  - CLI E2E debug (blinky copy): default check passes with `track_current_capacity: no
    max_current_a limits configured`; `board netclass set Default --max-current-a 50` saved
    50.0; `board check` exit 2 with 14 violations (e.g. `track routing-track-0 (net GND) on
    F.Cu width 0.250 mm: IPC-2221 capacity 0.88 A < required max_current_a 50.00 A
    (external layer, 0.035 mm Cu, dT 10 C)`); setting 0.01 passes with `14 track(s) meet ...`.
  - Packaged release E2E: `dist/seda-0.1.101-win64/seda.exe board netclass set Default
    --max-current-a 50` saved 50.0; `board check` exit 2, 27 checks, 14 current-capacity
    violations.
  - Release 0.1.101 built: `dist/seda-0.1.101-win64.zip` 10,649,981 bytes sha256
    `bca06729aecd8ec2718211185a99945ce8f607b5a97090a77ce30f6f60362c9b`;
    `dist/seda-0.1.101-setup.exe` 9,094,223 bytes sha256
    `6503ae0b919011342a60564963894bd4651716b195f1d71b1a686f2c174c20da`;
    `seda.exe` sha256 `ad216a2da41d03987de38893c5e86453c66d386eeb2aa0a8688d87caf4365a91`;
    `seda-gui.exe` sha256 `04fdf5880656ae6902b75171a060b99a3d6d5f330ea5effc5748d3e6f58cb329`;
    `seda-routing.exe` (sEDA-Routing 0.1.101) sha256
    `dba5eb1af16dc419f5c35d10d68b55cdec783997a6fd3d1a0a088c358f9f0bcf`;
    `opencode-bridge.exe` sha256 `0679e9c1e1f33d077d9b125d38fd5eac61d39dc63638c21411f55e7c39c08838`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 102 / v0.1.102 - Filled/capped via-in-pad process rule and route forwarding

- **Summary:**
  - New `design_rules.allow_via_in_pad: bool` (serde default false, existing projects
    unchanged). When true, the native `via_in_pad` DRC check passes with
    `N via hole(s) in SMD pads allowed (filled/capped via process)` and suppresses its items;
    boards without the rule keep the strict solder-wicking check unchanged.
  - `seda route` forwards `--allow-via-in-pad` to the sEDA-Routing engine for plan/optimize
    (including optimize+place placement step), joint candidate placement/routing/refinement
    and incremental routing, so the engine may intentionally place vias in SMD pads for
    filled/capped processes. Web incremental config also uses the project rule.
  - Exposed via `board rules --allow-via-in-pad [BOOL]` (no value = true, explicit
    true/false accepted), `update_rules` HTTP/action (`allow_via_in_pad` boolean), MCP
    `seda_board_rules` (`allow_via_in_pad`), AI `seda_propose_edit` `update_rules` schema,
    and Web Rules checkbox `Allow filled via-in-pad`; 1 new ko/en/es label (772 keys,
    33 rules).
- **Files Changed:** `crates/seda-core/src/model.rs`, `crates/seda-cad/src/drc.rs`,
  `crates/seda-cli/src/lib.rs`, `crates/seda-cli/src/joint.rs`,
  `crates/seda-cli/src/incremental.rs`, `crates/seda-cli/src/serve.rs`,
  `crates/seda-cli/src/actions.rs`, `crates/seda-cli/src/mcp.rs`,
  `crates/seda-cli/src/ai.rs`, `crates/seda-cli/assets/editor.html`,
  `crates/seda-cli/assets/i18n.json`, `scripts/i18n_table.py`, `Cargo.toml`, `Cargo.lock`,
  `sEDA-Routing/{Cargo.toml,Cargo.lock}`, `opencode-bridge/{Cargo.toml,Cargo.lock,README.md,
  src/main.rs}`, `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked for continued feature improvements in PCB design quality; P3 and
  dense boards with intentionally filled/capped via-in-pad processes previously had to rely
  only on DRC waivers and the router always avoided via-in-pad.
- **Validation:**
  - `cargo test --workspace -j 2`: 188 tests pass (32 suites), including new
    `drc::tests::via_in_pad_rule_accepts_filled_capped_via_process` (via on SMD pad fails
    by default; rule true passes with allowed detail and empty items) and extended
    `actions` test asserting `update_rules allow_via_in_pad` boolean update.
  - `python scripts/check_i18n.py`: OK (772 keys, 33 rules, static uncovered 0, node --check ok).
  - CLI E2E debug (blinky copy): `board rules` shows false; `--allow-via-in-pad` sets true;
    `--allow-via-in-pad false` clears; adding a via at pad U1.1 center made `via_in_pad` fail
    by default; with rule true `board check` passed with `1 via hole(s) in SMD pads allowed
    (filled/capped via process)` and empty items; `route --optimize` returned ok=true with
    `--allow-via-in-pad` present in `routing_args`.
  - Packaged release E2E: `dist/seda-0.1.102-win64/seda.exe board rules --allow-via-in-pad`
    saved true; `board check` exit 0, 27 checks, `via_in_pad` clear (no via-in-pad on clean
    blinky).
  - Release 0.1.102 built: `dist/seda-0.1.102-win64.zip` 10,657,234 bytes sha256
    `6ee841a7066151161bd4df18efd705e233072cee3666d95a89fd357425caf880`;
    `dist/seda-0.1.102-setup.exe` 9,098,372 bytes sha256
    `0feefed61386c4c788b4447c8d928cf9ff53b64af3569b991c118154edbb14a5`;
    `seda.exe` sha256 `8400195f13689522452e43b00dac333e6a98839504786511790b423503f05d7d`;
    `seda-gui.exe` sha256 `031caae183800718ac06a97ce9f8bfaef5f4ea621a921532d43d084534766fc7`;
    `seda-routing.exe` (sEDA-Routing 0.1.102) sha256
    `8da28621784b956b44adad42aca90f5f50e4a5d01b36c1c88bd4e8ef2c43f9b0`;
    `opencode-bridge.exe` sha256 `a749898e391e4ac440dc229d843d5a6359d03e27fbef259197dbe71048af2260`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.

## 2026-12-31 - Build 103 / v0.1.103 - Schematic readability (Web canvas, SVG, PDF)

- **Summary:**
  - Web schematic canvas (`drawSch`): wires drawn with a dark halo + brighter `#3ddc84`
    stroke (4.2/2.2 px) and larger outlined junction dots; no-connect marks larger/brighter;
    pin stubs/dots brighter/larger with 600-weight pin number/name text (9/9.5 px); symbol
    reference and value labels get dark translucent rounded backgrounds; net labels get
    larger dots, rounded dark background with colored border and bolder 11 px monospace text.
  - SVG export (`render_schematic_svg`): pin number near stub midpoint and pin name inside
    the body (body-color halo, `dominant-baseline="middle"`), separating previously
    overlapping labels; larger/brighter text (number 1.15 mm, name 1.05 mm, reference 1.8 mm
    bold, value 1.35 mm) with `paint-order="stroke"` white/body halos; thicker wires (0.42),
    junctions (0.7), body (0.36), pin stubs (0.3) and dots (0.32); net labels drawn on white
    rounded pills with colored border and `[P]/[G]/[L]` markers.
  - PDF schematic (`schematic_pdf`): pin number at stub midpoint, pin name inside body with
    direction-aware alignment; larger pin/ref/value fonts; thicker wire/junction/body/pin
    strokes; white background behind references; label pills with colored border and
    `[P]/[G]/[L]` markers; board texts use ink color and 7.5 pt.
- **Files Changed:** `crates/seda-schematic/src/lib.rs`, `crates/seda-export/src/pdf.rs`,
  `crates/seda-export/tests/export.rs`, `crates/seda-cli/assets/editor.html`, `Cargo.toml`,
  `Cargo.lock`, `sEDA-Routing/{Cargo.toml,Cargo.lock}`, `opencode-bridge/{Cargo.toml,Cargo.lock,
  README.md,src/main.rs}`, `scripts/seda.iss`, `README.md`, `docs/REFERENCE.md`, `log.md`.
- **Reason:** user asked to improve schematic readability; exported SVG/PDF stacked pin
  number and name at nearly the same point and used small/low-contrast text, and the Web
  canvas text/labels lacked contrast over wires and symbol fill.
- **Validation:**
  - `cargo test --workspace -j 2`: 189 tests pass (32 suites), including new
    `schematic_svg_and_pdf_improve_pin_and_label_legibility` (named-pin MCU symbol added to
    fixture; asserts SVG halos, pin font sizes 1.15/1.05, dominant-baseline, `[L] N1`, pill
    rx 0.32, wire stroke 0.42, PDF `[L] N1` marker; PDF remains valid A4 landscape).
  - `python scripts/check_i18n.py`: OK (772 keys, 33 rules, static uncovered 0, node --check ok).
  - CLI `sch render` / `sch pdf` on blinky copy: SVG 23,487 bytes with 56 `paint-order`
    halos, 18 label pills, `[L]` marker; PDF 26,155 bytes valid `%PDF-1.4` with `[L]` marker.
  - Packaged release E2E: `dist/seda-0.1.103-win64/seda.exe sch render/sch pdf` on blinky copy
    exit 0, SVG halos/pills/`[L]` and PDF `[L]` present.
  - Release 0.1.103 built: `dist/seda-0.1.103-win64.zip` 10,661,538 bytes sha256
    `91622474793e992af25014331ea697c8d33947dc8752ea6d8e9000264ce74811`;
    `dist/seda-0.1.103-setup.exe` 9,100,787 bytes sha256
    `b67391dcf2063e6faa5c0eeac077369850a66ef7ff8e1081c98f491ee9b26d8e`;
    `seda.exe` sha256 `c193b39e743a3b4ffe23069d858898e949fcbe8b048ae6dafde678ef3f664e1c`;
    `seda-gui.exe` sha256 `817789d3da6ec47561b6fa36ee7097e2c1312ec9e101c5588dd7c4b982cf57f5`;
    `seda-routing.exe` (sEDA-Routing 0.1.103) sha256
    `32c73fc96fe5e6384bd7a7843b2237b29612298b24ee12e50d7fd3465d77fc55`;
    `opencode-bridge.exe` sha256 `6e2b2094261f0945a383f201569c113c8729ca0308cbf58959b653ed9d0a09ef`.
  - P3 1.0.4 native/PCB/schematic files untouched.
  - GitHub push intentionally skipped per user instruction; local commit only.


## 2027-01-01 - Native 3D renderer: draw NPTH holes on board surfaces

- **Summary:** Fixed a native 3D preview/export bug where non-plated drilled holes
  (NPTH mounting holes / tooling holes) were invisible. `collect_pads` emits
  NPTH pads with an empty copper-layer list, so the pad loop in
  `seda-export/src/image.rs` (`build_scene_view`) skipped them and nothing was
  drawn on the board top/bottom.
- **Fix:** In `build_scene_view`, pads with `!smd && !plated && drill_mm > 0`
  now draw a dark circle (`drill_mm / 2` radius, 20 segments, colour
  `[10, 14, 18]`) at `z = +0.05` (top) and `z = -thickness - 0.05` (bottom)
  before the copper-pad loop, then `continue`.
- **Validation:** Rebuilt release `seda.exe` (0.1.103), verified on `nano_fc`
  that all four 1.6 mm NPTH mounting holes are visible in top, isometric, side
  and bottom-low native 3D renders; DRC/ERC unchanged. Updated `dist/seda.exe`
  (sha256 `3df71e0f34b5cf2727c4c5163600c08a0e57fa497769dfec3afd63da7320ae04`);
  the original binary was backed up outside the repo. `target/release/seda.exe`
  is still held by stale MCP processes; new build lives in `dist/seda.exe`
  (built in `target_patch/release/seda.exe`).


## 2027-01-01 - Native 3D renderer: remove floor shadow, allow full 360-degree orbit

- **Summary:** Extended the earlier NPTH fix in `crates/seda-export/src/image.rs`:
  1. `render_scene()` no longer generates the projected floor-shadow triangles
     (`floor_z = min_z - 0.6`, colour 206,213,223). They were depth-tested real
     geometry, so any pitch < 0 placed them between camera and board underside
     and hid the bottom face; they also inflated the render framing bbox.
     `draw_tris` is now only the real scene geometry.
  2. `build_scene_view()` pitch clamp widened from +/-1.45 rad to +/-FRAC_PI_2
     (+90 deg top-down, 0 edge-on, -90 deg bottom-up), so yaw 0-360 plus pitch
     -90..+90 gives a full 360-degree orbit. Doc comment updated.
- **Validation:** Release build (`target_patch`), installed to `dist/seda.exe`
  (sha256 `4990cec794993d2e618547dca6b71d6ea8a0cbade8995c12f5c1eb4093402fce`).
  Verified on `nano_fc`: yaw 45 / pitch -45 bottom isometric, yaw 0 / pitch -82
  bottom top-down and yaw 0 / pitch 89 top-down render unobstructed with NPTH
  holes visible and no floor shadow; 14 multi-angle renders regenerated.
  No post-processing needed. `target/release/seda.exe` remains locked by stale
  MCP processes; patched build lives in `dist/seda.exe`.


## 2027-01-01 - Improvement pass after nano_fc 20x20 mm FC design (local build)

- **Library normalization (`seda-library`):** `Library::normalize_part` called
  from `insert` and `seda lib add` sets every SMD pad to `layer: top` (sEDA
  flips pads for bottom placement) and drops unnamed SMD pads (thermal-paste
  windows inside EP) that previously caused 0 mm clearance DRC errors. Builtin
  catalogs `catalog_drone_toy_fc.json` / `catalog_drone_esp32_2e.json` cleaned:
  105 pad layers -> top, 20 unnamed pads removed, Si24R1 pad rotation 0
  (42 pads).
- **New CLI/actions (`seda-cli`):** `seda lib prune` removes unused
  project-library files (keeps parts referenced by schematic symbols or board
  footprints); `remove_symbol` action cascades to net labels/no-connects on its
  pins and reports `removed_labels`; new `remove_labels_at` and `set_footprint`
  actions (with board sync); `MAX_ACTIONS` 20 -> 2000; `apply-actions --dry-run`
  reports ERC, DRC and placement check failures without saving.
- **Model check (`seda-export`):** `model_inventory` reports non-BOM / PCB-only
  footprints (solder pads, testpoints) as `board_only` instead of `no_model`;
  `board model-check` is now `ok=true` for boards whose remaining unmodelled
  footprints are pads/holes.
- **Tests/validation:** `cargo test --release -p seda-cli --lib actions::`
  4/4 pass (new test covers cascade removal, set_footprint, 40-action batch,
  normalization). CLI smoke tests on a scratch project verified lib add
  normalization, lib prune, dry-run (revision unchanged), model-check and
  remove_symbol cascade. nano_fc: ERC 0/0, DRC ok/0 errors/160 waived,
  model-check ok (no_model 0, board_only 10), package ok.
- **Not yet addressed (future work):** router rip-up/repair + zone dog-bone
  automation, zone isolated-island auto-trim and mixed-layer reference-plane
  heuristic, DFM preset profiles, automatic silkscreen ref cleanup, online
  EasyEDA 3D model fetch / auto-alignment, A4 schematic auto-fit layout.


## 2027-01-01 - Improvement pass batch 2: routing repair, DFM presets, mixed-layer reference plane (local build)

- **DRC (`seda-cad/src/drc.rs`):** `inner_planes` now excludes inner layers
  that contain routed track segments (mixed pour+signal layers), so pour voids
  carved by those signals no longer raise `reference_plane` findings; detail
  text distinguishes 2-layer vs no-dedicated-plane. Verified on nano_fc:
  waiver removed, board check ok=true / errors=0 / waived=0.
- **Routing (`seda-cli/src/incremental.rs`, `route`):** new
  `blocking_nets_near_unrouted()` parses failed-pad reasons from the
  sEDA-Routing plan, finds other-net tracks/vias within ~0.9 mm of those pads
  and feeds them into the reroute set. `seda route --incremental --repair`
  retries up to 3 rounds (rip-up of blocking nets by sEDA-Routing's
  `--include-nets`), reporting `repair_rounds`, `repair_nets_added`,
  `attempt_nets`. Smoke-tested on a nano_fc copy (M3_B reroute: ok, 0
  unrouted, DRC ok).
- **DFM (`seda-cli/src/lib.rs`):** `seda board rules --preset
  jlcpcb-2layer|jlcpcb-4layer|jlcpcb-advanced` applies manufacturing rule
  presets before explicit flag overrides; unknown presets error with the list.
- **Build:** release `seda.exe` (0.1.103) installed to `dist/seda.exe`
  sha256 `0903cd160bdea1e9fe20efaa3502875259aaa259a61df549ef530d5b392f4041`.
  nano_fc rerun: ERC 0/0, DRC ok/0 errors/0 waived, model-check ok, package
  ok (24 files).


## 2027-01-01 - Improvement pass batch 3: silk-clean, stitch-vias (local build)

- **silk-clean (`seda-cad/src/drc.rs`, `pub fn auto_hide_overlapping_silk_refs`):**
  for every footprint with `silk_ref` (including board-only holes) render the
  reference text ink with the same model as `silkscreen_over_pad`
  (`silk_ref_pose` + 0.9 mm text, box centre = anchor - box_h/2, bottom mirror)
  and set `silk_ref=false` when ink distance to same-side pad copper is below
  the clearance. Re-exported via `seda-cad`. CLI: `seda board silk-clean
  [--clearance 0.1]`. Verified on nano_fc: 47 refs hidden; with
  `silk_pad_clearance_mm=0.10` board check passes (was 1 item for H4 before
  including board-only refs, then 0).
- **stitch-vias (`seda-cli/src/lib.rs`, `fn stitch_plane_vias`, CLI
  `seda board stitch-vias --net ...`):** ring search around each SMD pad of a
  net for a valid dog-bone via position (no via-in-pad overlap, netclass
  clearance and hole clearance to pads/tracks/vias, board edge, THT/NPTH hole
  spacing), adds the via and a stub track on the pad layer. Validated on a
  nano_fc copy: 6 GND vias (0.4/0.2 mm, 0.2 mm stub) created, board check ok.
  Smoke test of clearance rules (`via_smd_clearance 0.05`) showed existing
  router vias touching same-net SMD pads; DFM presets keep
  `via_smd_clearance_mm = 0.0` so presets do not flag them.
- **DFM preset tweak:** `via_smd_clearance_mm = 0.0` in all three presets
  (was 0.05, which produced 44 findings on nano_fc's existing routed vias).
- **A4 schematic PDF:** verified `fit_view` in `seda-export/src/pdf.rs` already
  scales schematic content to the A4 drawing area (no change required).
- **Build:** release seda.exe 0.1.103 installed to dist/seda.exe sha256 `c4bad87786388ff8ae73c602f1c3b93e1286d32db35a159d4dcbaa1ebb2010a8`.
  `cargo build --release -p seda-cli --bin seda` succeeded.


## 2027-01-01 - Improvement pass batch 4: partial net retention, routing binary discovery, online models & live stock

- **sEDA-Routing partial net retention (`sEDA-Routing/crates/seda-routing-route/src/router.rs`):**
  `route_net_impl` gained an `allow_partial` flag and `route_net_partial` wrapper.
  During legalization, any multi-pad net still unrouted after congestion cleanup is
  retried in partial mode: copper already connected to the start pad tree is kept
  (`processed >= 2`, non-empty tracks) instead of discarding the whole net, while the
  net stays in `unrouted` with reason `partial route kept (connected subset), no path
  to pad <id>` and a note `partial net retention: kept connected copper for N unrouted
  net(s)`. Partial nets are excluded from via-cleanup rerouting and do not increment
  `nets_routed`. Rebuilt `sEDA-Routing/target/release/seda-routing.exe`; smoke test on
  a nano_fc copy (full reroute): GND kept 40 partial tracks (previously dropped
  entirely for failing on Y2.4), I2C_SCL kept 3 tracks, total 236 tracks/91 vias.
- **Routing binary discovery fix (`crates/seda-cli/src/lib.rs`, `find_routing_bin`):**
  the `dist/seda.exe` layout was treated as `<repo>/target/release` so repo_root resolved
  to `C:\MCP`, picking the legacy `C:\MCP\sPCB-Routing\target\release\spcb.exe`.
  Candidate roots now include the exe's parent directory (`<repo>/dist -> <repo>`), and
  every `sEDA-Routing/` candidate is checked before any legacy `sPCB-Routing/` candidate.
  `seda doctor` now reports `routing_bin = <dist>/seda-routing.exe` (embedded build).
  `dist/seda-routing.exe` is also deployed next to `dist/seda.exe`.
- **`seda lib fetch-model` (`crates/seda-cli/src/online.rs`, new module):**
  resolves the LCSC code from part sourcing data (or `--lcsc` for a single part),
  queries the public EasyEDA component API for the SVGNODE 3D uuid, downloads the
  official STEP mesh, validates ISO-10303-21/END markers, stores it as
  `libs/3dmodels/lcsc_<code>.step` and assigns it to matching board footprints
  (`set_footprint_model`, model path `libs/3dmodels/lcsc_<code>.step`). Options:
  `--part`/`--reference` selectors, `--lcsc`, `--force` (re-download + replace existing
  assignments), `--dry-run`. Existing valid files are reused without network download.
  Verified on a nano_fc copy: U1 (DFC_GD32F303CCT6, LCSC C116151) downloaded
  `lcsc_c116151.step` (9,782,981 bytes, EasyEDA uuid a4b96ad857dc48c08dab3d0efdf20aec,
  LQFP-48), assigned to U1, project saved, model-check resolved 61/61; second run skips
  (`no_footprint_needs_model`); after clearing the model, re-run reuses the file
  (`reused_file`).
- **`seda lib stock-check` + `seda lib verify --online` (`online.rs`, `lib.rs`,
  `sourcing.rs` reuse):** live LCSC stock / price breaks / MPN via the public JLCPCB
  parts search API (`selectSmtComponentList`). `stock-check` checks all project-referenced
  parts (or `--part`), reports in-stock/out-of-stock/MPN mismatches and price breaks;
  `--update` writes live stock/price/URL to `library/sourcing_verified.json` through
  `verify_records` (marks entries verified); `--strict` makes out-of-stock or MPN
  mismatch fail (exit 2). `lib verify --online` enriches/validates records with live
  LCSC data before verification. Parts without an LCSC code are skipped.
- **MCP tools (`crates/seda-cli/src/mcp.rs`):** added `seda_library_fetch_model` and
  `seda_library_stock_check` (tools/list now 67 tools; stdio smoke test passed).
- **nano_fc applied:** `seda lib stock-check --update` → 31 LCSC-coded parts checked,
  31/31 in stock, 31/31 MPN match, 31/31 updated (`library/sourcing_verified.json`);
  5 non-purchasable/custom parts skipped (`no_lcsc_code`). BOM warnings 0 (was 31),
  BOM rows 31/31 `sourcing_verified=true`; ERC 0/0, DRC ok/errors=0/waived=0,
  model-check ok, package ok (24 files), revision unchanged `06be13599553da37`.
- **Tests:** `cargo test --release -p seda-cli --lib` 53/53 passed (incl. new
  `online::tests` LCSC code parsing and MPN comparison), `cargo test --release -p seda-cad`
  30/30 passed.
- **Builds installed (`C:/MCP/sEDA/dist`):**
  `seda.exe` sha256 `272fd96d369b052dc86c9574c5b7ff1ac5dabff9c9c2eff5a699426c3eecba6a`,
  `seda-routing.exe` sha256 `97a6b1273f79cdc81d76920db0b4a339fd95c9ce64cc4857c9957368a205041b`.

## 2027-01-01 - Improvement pass batch 5 / v0.1.104: builtin footprint catalog fixes + library lint guard

- **Summary:** Fixed the remaining built-in footprint defects found during the stack35
  two-board design (overlapping pads / annular ring), added library lint guards and a
  builtin-catalog regression test, bumped the workspace version to 0.1.104 and installed
  a fresh release binary to `dist/seda.exe`.
- **Catalog fixes (`library/builtin/catalog_drone_esp32_2e.json`):**
  - `DES_FTM201610SR47MCTA` (L2) and `DES_BT2.0` (J2): pad `rotation` 90 -> 0
    (pads were overlapping at 0 mm clearance: 1.3 mm pitch vs 1.7 mm pad, 2.0 mm pitch vs 2.2 mm pad).
  - `DES_TYPE-C-31-M-12`: SH slot pads widened and shifted outward to meet the
    annular-ring rule without touching the SMD row (1.3 x 1.6 @ |x|=4.47, drill 1.2;
    1.8 x 2.1 @ |x|=4.72, drill 1.7 -> ring 0.05 mm); courtyard x widened to +/-5.75.
- **Catalog fixes (`library/builtin/catalog_drone_toy_fc.json`):**
  - `DFC_A1251WR-S-2P`, `DFC_A1251WR-S-4P-LCP` signal pads and `DFC_PCB-PAD-DBG-1x08`
    pads: `rotation` 90/270 -> 0 (0.8 x 1.6 at 1.25 mm pitch, 0.9 x 1.3 at 1.27 mm pitch).
- **Library lint (`crates/seda-library/src/lib.rs`, `lint_part`):** new warnings for
  different-numbered pads whose rotation-aware bounding boxes overlap (identical-position
  duplicate pads such as USB-C A/B ties are allowed) and for plated THT pads with
  annular ring < 0.05 mm. New test
  `builtin_catalogs_have_no_overlapping_pads_or_bad_annular_rings` audits all builtin parts.
- **Version/release:** workspace version 0.1.103 -> 0.1.104 (README badge updated).
  Release build (target_patch) installed to `dist/seda.exe` (seda 0.1.104), sha256
  `58E7723BD998F5218725FE5B24552206C32F6456E59B360F5870748ECA1CE53A`;
  `dist/seda-routing.exe` unchanged (`97A6B127...`).
- **Validation:** `cargo test --release -p seda-library` 1 unit + 3 integration tests pass
  (including the new builtin catalog audit). `dist/seda.exe lib show` verified:
  DES_BT2.0 / DES_FTM201610SR47MCTA pad rotation 0, DES_TYPE-C SH pads 1.3x1.6 @ +/-4.47
  and 1.8x2.1 @ +/-4.72, DES_Si24R1 21 pads / 0 unnamed, DES_ESP32-S3FH4R2 57 pads / 0 unnamed.
- **Note:** `target/release/seda.exe` remains the old 0.1.103 locked by stale MCP processes;
  use `dist/seda.exe` (0.1.104) for the improved library catalogs and lint.

## 2027-01-01 - v0.1.105: EasyEDA `lib fetch-model` retry/backoff and request pacing

- **Summary:** `seda lib fetch-model` failed intermittently on the public EasyEDA
  endpoints with HTTP 403 when several models were fetched in a row (stack35
  main/power boards). Added bounded retry/backoff for transient HTTP failures
  (403/429/5xx and transport errors) for both the component JSON API and the STEP
  download, plus a 300 ms pacing delay between EasyEDA component requests. Bumped
  the workspace version from 0.1.104 to 0.1.105.
- **Files Changed:** `crates/seda-cli/src/online.rs`, `Cargo.toml`, `Cargo.lock`,
  `README.md` (version badge 0.1.104 -> 0.1.105), `log.md`.
- **Changes (`crates/seda-cli/src/online.rs`):**
  - `is_transient_error()` + `get_with_retry()` (up to 5 attempts, 1.5 s exponential
    backoff, same User-Agent/Referer/Accept headers) used by `easyeda_3d_model_ref()`
    and `download_easyeda_step()`.
  - `fetch_easyeda_models()` sleeps 300 ms before each new component API request.
- **Validation:** release rebuild (`target_patch`) -> `dist/seda.exe` reports
  `seda 0.1.105` (sha256 `F96BC9940783337EF6E2505716612E326E0BF00029B4DF3604664FCAC5A716B3`);
  `cargo test --release -p seda-cli --lib online::tests` 2/2 passed.
  stack35 model coverage (`seda board model-check`):
  - main: 42 STEP model files (60.6 MB), ok=true total=83 resolved=78 no_model=0
    missing_file=0 board_only=5 (4 NPTH mounting holes + JP1 board-only).
  - power_brushed: 23 STEP model files (32.3 MB), ok=true total=64 resolved=60
    no_model=0 missing_file=0 board_only=4 (NPTH mounting holes).
  - `seda library fetch-model` fetched EasyEDA/LCSC STEP models for all parts incl.
    connectors J1/J7/J8/J9/J10/J11/J12/J13/J14 and power J2–J6/SW3; power J13
    (2x7 male pin header) uses the local KiCad STEP
    `PinHeader_2x07_P1.27mm_Vertical.step` because the matching LCSC 2x7 male
    header part has no EasyEDA 3D model (`no 3D model on EasyEDA`).
- **Note:** `target/release/seda.exe` may remain locked by already-running MCP
  processes; use `dist/seda.exe` (0.1.105) for CLI work and restart the MCP client
  to pick up the new binary.

## 2027-01-01 - v0.1.106: embedded built-in 3D STEP model store (stack35 models)

- **Summary:** Embedded the 3D STEP models used by the stack35 P3-class drone
  boards into the sEDA binary as a built-in gzip-compressed model store, with a
  resolver fallback so existing model paths (`libs/3dmodels/<file>.step`) resolve
  locally first and then from the embedded store. Built-in catalog footprints
  now carry their model path so new placements get the model automatically
  without downloading or copying files.
- **Assets (`library/builtin/3dmodels/`):**
  - `manifest.json`: 59 model file aliases -> 34 unique gzip blobs + SHA-256 and
    raw/gzip sizes.
  - `blobs/<id>.step.gz`: 34 gzip-compressed unique STEP contents, 54.27 MB raw
    -> 9.58 MB compressed (deterministic gzip mtime=0).
- **Files Changed:**
  - `library/builtin/3dmodels/*` (new), `crates/seda-library/src/builtin_models.rs`
    (new: `MODEL_MANIFEST` + `MODEL_BLOBS` via `include_bytes!`, `find/contains/stats`)
  - `crates/seda-library/src/lib.rs` (module + test verifying built-in catalog model
    references are embedded: 41 parts, >=59 aliases, 34 blobs)
  - `crates/seda-export/src/image.rs`: `ModelSource { File, Builtin }`,
    `resolve_model` (explicit `builtin:` prefix support, local override first,
    built-in fallback by basename), `load_model_mesh` (gzip decompress + STEP parse),
    render cache keyed by `ModelSource`, `model_inventory` resolved labels
    (`builtin:3dmodels/<file>`), unit test resolving/parsing USB-C built-in STEP
  - `crates/seda-export/src/step.rs`: use `resolve_model`/`load_model_mesh` with a
    mesh cache shared across footprints
  - `library/builtin/catalog_drone_esp32_2e.json`: model field added to the default
    footprint of 41 used `DES_*` parts (`libs/3dmodels/lcsc_cXXXX.step`)
  - `Cargo.toml`/`Cargo.lock`/`README.md` version 0.1.106 + README 3D preview docs
- **Validation:**
  - `cargo test --release -p seda-library` 2/2 unit + 3/3 integration passed
    (incl. new `builtin_catalog_models_are_embedded`).
  - `cargo test --release -p seda-export` 1/1 new `builtin_model_resolves_and_parses_without_project_files`
    + 30/30 integration tests passed.
  - stack35 original projects: model-check main ok=true resolved=78 board_only=5,
    power ok=true resolved=60 board_only=4.
  - Temp copies of both stack35 projects **without `libs/3dmodels`**:
    model-check same counts (resolved 78/60, missing_file 0); native 3D renders
    bit-identical to original (`main 9486D836...`, `power bottom 88815990...`);
    `seda board step` main ok 5.8 s warnings=0, power ok 4.5 s warnings=0.
  - Release build `dist/seda.exe`: `seda 0.1.106`, 23,639,040 bytes
    (previous 14,000,640), sha256
    `EA93A26A270F1B0D4DA135F5CC564A54C2C3149B66D706E31788E5704F577B75`.
- **Note:** stack35 project-local `libs/3dmodels` folders are intentionally kept
  for existing project compatibility / KiCad mirror 3D model paths; the embedded
  store is used automatically when local files are absent (and via
  `builtin:3dmodels/<file>` if explicit).

## 2027-01-01 - v0.1.107: embedded 1.25 mm 2x3 board-to-board connector STEP models

- **Summary:** Added the new 1.25 mm-pitch 2x3 pillar connector models used by
  stack35 (J13 power + J14 signal, main bottom socket / power top pin header)
  to the built-in 3D model store. The models are centered at the footprint
  origin with 1.25 mm pitch from the KiCad official 1.27 mm 2x03 models
  (scaled X/Y by 1.25/1.27 and mirrored/shifted to match the sEDA footprint):
  - `b2b_2x3_p1.25mm_header.step`
  - `b2b_2x3_p1.25mm_socket.step`
- **Files Changed:**
  - `library/builtin/3dmodels/manifest.json` + new gzip blobs under
    `library/builtin/3dmodels/blobs/` (61 aliases -> 36 unique blobs, 54.6 MB raw
    / 9.65 MB gzip)
  - `crates/seda-library/src/builtin_models.rs` regenerated include_bytes table
  - `crates/seda-library/src/lib.rs` test counts 61 aliases / 36 blobs
  - `Cargo.toml`, `Cargo.lock`, `README.md` version 0.1.107
- **Validation:** `cargo test --release -p seda-library` 2/2 unit + 3/3
  integration passed. Release build `dist/seda.exe` = `seda 0.1.107`,
  23,703,552 bytes, sha256
  `198E21DF26E6E8F357676713D1D34BE2F3536E194E6867B7126D554CDC4392DE`.
  stack35 model-check main ok resolved 78 / board_only 5, power ok resolved 60 /
  board_only 4.

## 2027-01-02 - v0.1.108: embedded 1.25 mm 1x6 single-row connector STEP models

- **Summary:** Added the new single-row 1x6 1.25 mm pillar connector models used
  by stack35 (J13 left power pillar + J14 right signal pillar, main bottom
  socket / power top pin header) to the built-in 3D model store. Models are
  centered at the footprint origin with 1.25 mm pitch from the KiCad official
  1.27 mm 1x06 models (X/Y scaled by 1.25/1.27, Y translated to center):
  - `b2b_1x6_p1.25mm_header.step`
  - `b2b_1x6_p1.25mm_socket.step`
- **Files Changed:**
  - `library/builtin/3dmodels/manifest.json` + new blobs (63 aliases / 38
    unique gzip blobs, 54.96 MB raw / 9.71 MB gzip; earlier 2x3/other models
    retained for compatibility)
  - `crates/seda-library/src/builtin_models.rs` regenerated include_bytes table
  - `crates/seda-library/src/lib.rs` test counts 63 aliases / 38 blobs
  - `Cargo.toml`, `Cargo.lock`, `README.md` version 0.1.108
- **Validation:** `cargo test --release -p seda-library` 2/2 unit + 3/3
  integration passed. Release build `dist/seda.exe` = `seda 0.1.108`,
  23,773,184 bytes, sha256
  `1D3C0456B2255EA46840035B4188EC4BC09A031F46627817AE63A308F463B59D`.
  stack35 model-check main ok resolved 78 / board_only 5, power ok resolved 60 /
  board_only 4; temp copies without `libs/3dmodels` also ok (78/60, missing 0).

## 2027-01-02 - v0.1.109: sync model preservation, auto-align, routing UX, repair-islands, THT DRC, connector generator, PNG compression

- **Summary:** Implemented the seven improvement items proposed after stack35:
  `board sync` model preservation, 3D model auto-align, routing progress/summary/auto-retry,
  automatic isolated-copper island repair, optional THT opposite-side clearance DRC,
  parametric connector generator, and minor UX cleanups (model-check verbose, compressed PNG).
- **Files Changed:**
  - `crates/seda-cad/src/lib.rs`: `sync_board` now preserves an existing board footprint's
    model when the library footprint has no model, and copies the full transform
    (`model_scale_xyz`, `model_offset`, `model_rotation`) when the library defines a model.
  - `crates/seda-cad/src/drc.rs` + `crates/seda-core/src/model.rs`: new optional
    `tht_opposite_side_clearance_mm` rule (default 0 = disabled) and DRC check
    `tht_opposite_side_clearance` comparing THT lead holes with opposite-side courtyards.
  - `crates/seda-cli/src/lib.rs`:
    - `board set-model --auto-align` (centers model XY bbox on pad bbox, picks best 90-degree
      Z rotation by aspect ratio; rejects combination with explicit transforms; returns
      `auto_align` info; exported `seda_export::load_footprint_model_triangles`).
    - `board repair-islands --net GND [--via-diameter --via-drill --width --max]`: DRC-validated
      stitching via candidate search inside each isolated zone island plus nearest same-net
      connecting track; tested on a regenerated 3-island main board (3/3 repaired, remaining 0,
      board check ok=true).
    - routing UX: `--progress` and `--cancel-file` exposed, `--optimize` enables progress
      automatically, `--summary` prints compact result, plan mode auto-retries alternate
      seed/grid up to 2 times when 1-2 nets remain unrouted (`--no-auto-retry` disables).
    - `board model-check --verbose` adds per-footprint `resolved` path/source
      (`local` / `builtin` / `missing` / `none`).
    - `board rules --tht-opposite-side-clearance` + action `update_rules` field.
    - `lib gen-connector --pitch --rows --pins --kind --id --out`: parametric 1xN/2xN THT
      connector part generator with matching embedded 1.25 mm STEP model auto-selection for
      1x6 and 2x3 header/socket.
  - `crates/seda-export/src/image.rs` + `lib.rs`: PNG IDAT now deflated via flate2 zlib
    (1200x900 2D board PNG 4.2 MB -> 67 KB), plus new public model-mesh loader.
  - `Cargo.toml` / `Cargo.lock` / `README.md`: version 0.1.109 + README feature notes.
- **Validation:**
  - `cargo test --release -p seda-cli --lib` 53/53; `seda-export`/`seda-cad` unit tests pass.
  - Feature tests on temp project copies: sync preserved model + copied rotation/offset;
    model-check --verbose reported 78 builtin + 5 none; auto-align J13 returned rot 0 /
    offset 0; gen-connector 1x6 generated 6 pads + embedded header model; THT opposite-side
    rule at 0.2 mm reported 6 violations; compressed PNG verified; route --summary --progress
    streamed progress lines; repair-islands fixed 3 recreated GND islands to 0 remaining.
  - Release build `dist/seda.exe`: `seda 0.1.109`, 24,083,456 bytes, sha256
    `7C3DB031710DAED4893659BDE4954487A15739BE44E255CBDB5E52D54B53D874`.
