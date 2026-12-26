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
