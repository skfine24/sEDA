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
