# sPCB-Routing log

## 2026-12-25 — Initial standalone Rust 3D placement & routing engine

- **Summary:** Created the independent `sPCB-Routing` workspace (not linked to `kicad_mcp`) with
  a Rust 3D board model, KiCad 9/10/11-tolerant `.kicad_pcb` reader, rule compiler, simulated
  annealing placer, multi-layer negotiated-congestion grid router, in-engine validator, `spcb`
  CLI and an embedded `pcbnew` apply script. Release builds as a single static-CRT executable.
- **Files Changed:** `Cargo.toml`, `.cargo/config.toml`, `.gitignore`, `README.md`,
  `examples/requirements.example.json`, `scripts/apply_plan.py`, `crates/spcb-core/**`,
  `crates/spcb-kicad/**`, `crates/spcb-place/**`, `crates/spcb-route/**`,
  `crates/spcb-validate/**`, `crates/spcb-cli/**`.
- **Reason:** Replace Freerouting in the KiCad workflow with an own 3D multi-layer
  (2/4/6/8) placement and routing engine that supports fixed footprints, rule-driven track
  widths, schematic-based placement proposals, safe commit and validation, with a single-file
  distribution and KiCad 10.0.9 / 11 compatibility.
- **Root Cause / key defects found and fixed during bring-up:**
  - Soft-routing obstacles: board pads were accidentally marked as router-owned cells, so soft
    A* crossed pads; fixed with an explicit owner encoding (`-2` hard board copper, `-1` free,
    `>=0` router net) that router copper can never override.
  - Grid clearance slivers: centre-only rasterization could shave convex obstacles by a few
    micrometres between cells; added a provable `cell_guard` inflation
    (`sqrt((r+guard)^2 - g^2/2) = r`) for board copper and edges.
  - Via hole spacing: same-net vias and through-hole drills were not excluded; added a per-net
    via exclusion map and hole-spacing checks for all pads/vias.
  - Zone-net pads: added zone clearance margin so routing does not starve thermal relief spokes.
  - Placement: AABB courtyards falsely rejected the original board; now stores courtyard convex
    hull polygons, uses them for collision, and always keeps the original placement as an HPWL
    baseline.
  - Apply script: fixed side comparison (`"top"` string), old copper policy (replace only nets
    of moved footprints and nets in the route plan), round-trip and fixed-footprint checks.
  - Zone nets: routing them as normal tracks is now the default (`--skip-zone-nets` restores
    the pour-only behaviour). Leaving GND to a single bottom pour fragmented by new bottom
    tracks produced 12 unconnected GND pads in KiCad DRC; routing all 110 nets removed every
    unconnected item.
- **Validation:**
  - `cargo test`: 27 tests pass (incl. synthetic KiCad-11 fixture, real ecc83 demo, 2/4/6/8-layer
    routing, determinism, placement, validator).
  - KiCad 10.0.9 end-to-end on temporary copies of installed demo boards:
    2-layer `ecc83-pp`: DRC 0 errors / 0 unconnected / netlist parity OK.
    4-layer `interf_u` variant (grid 0.15 mm, 12 passes): 110/110 nets routed, 51 through vias,
    tracks on all four layers in 3 passes; after apply DRC clearance/short/hole/unconnected 0
    (3 baseline `starved_thermal` zone errors remain).
    6-layer and 8-layer `interf_u` variants: all six/eight layers used; 8-layer applied and
    DRC checked with 0 error-severity violations (only footprint-library warnings).
    Placement with locked footprints (`BUS1`, `P1`, `G1`): fixed parts unchanged after apply;
    moving parts moves silkscreen, producing `silk_overlap`/`silk_over_copper` DRC findings.
  - Single-file check: `target/release/spcb.exe` (2,274,816 bytes, static CRT, embedded apply
    script) copied alone into an empty directory runs `doctor`, `plan`, `apply` and `verify`.

## 2026-12-25 — Router congestion upgrade (KiCad 10.0.9 priority)

- **Summary:** Replaced the sequential hard/soft rip-up loop with a PathFinder-style
  negotiated-congestion pass (every net rerouted each pass, present congestion penalty,
  history cost only on actually conflicting cells, conflicted nets first in the next pass),
  followed by a legalization phase that keeps conflict-free routes by priority and tries a hard
  reroute of dropped nets. Default route passes raised to 12. `RoutedPath.conflicts` replaced by
  exact `conflict_nodes`; `NetRoute.used_nodes` retained for legalization.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-cli/src/main.rs`,
  `README.md`, `log.md`.
- **Reason:** 2-layer `interf_u` oscillated under the old rip-up loop (102/110 at 0.2 mm grid,
  190 rip-ups over 14 passes) and never converged on the last 8 nets.
- **Validation (KiCad 10.0.9):**
  - 2-layer `interf_u`, 0.2 mm grid, 12 passes: 106/110 nets routed (was 102/110), 4 nets
    reported in `unrouted[]` after legalization; same result with 20 passes.
  - 4-layer `interf_u`, 0.15 mm grid, 12 passes: 110/110 nets, 56 vias, 0 unrouted; applied to
    a copy, KiCad DRC 0 clearance/short/hole/unconnected findings, 2 baseline
    `starved_thermal` zone errors remaining (baseline stripped copy had 3).
  - Higher via costs (24/30/60) reduced completion (103/98/97), lower via costs (6/9) also
    reduced it (100/98); default 12 kept.
  - `cargo test`: 27 tests pass after the change.

## 2026-12-26 — Bounded legal repair + seeded attempts (KiCad 10.0.9)

- **Summary:** Added a bounded legal-repair phase after legalization (rip the lowest-priority
  kept nets crossed by a missing net's soft path, accept only if every ripped net can be
  hard-rerouted, otherwise revert) and a seeded net-order tie-break with multiple attempts
  (`RouteOptions.attempts`, CLI `--attempts`, default 3). Attempt loop selects the best plan by
  (unrouted nets, vias, routed length) and stops early on full routing. Added congestion tuning
  options (`history_increment`, `history_weight`, `present_growth`; defaults 1.0/0.5/0.35) after
  a sweep showed the defaults remain best. Debug tracing is env-gated behind `SPCB_DEBUG`.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-cli/src/main.rs`,
  `README.md`, `log.md`.
- **Validation (KiCad 10.0.9):**
  - 2-layer `interf_u`, 0.2 mm grid, 12 passes, 3 attempts: **107/110** nets routed (was
    106/110; baseline before congestion work was 102/110), 78 s, 111 vias; plan clearance/width
    audit OK; applied + DRC: only 6 `starved_thermal` zone errors and unconnected items from
    the 3 unrouted nets, zero copper clearance/short findings.
  - Seed spread on the same 2-layer board (12 passes): seed 1 → 103, seed 2 → 107, seed 3 →
    105, seed 4 → 104, confirming order sensitivity and the value of best-of-N attempts.
  - 4-layer `interf_u`, 0.15 mm grid, 12 passes: **110/110** nets, 55 vias, 0 unrouted, 87 s,
    validation OK; applied + DRC: 2 baseline `starved_thermal` errors, 0 unconnected, 0 copper
    clearance/short/hole findings.
  - History/present-penalty sweep (5×history, 2×history weight, slower present growth) all
    reduced 2-layer completion to 103-105/110, so defaults were kept.
  - `cargo test`: 27 tests pass.

## 2026-12-26 — Post-route via/length cleanup (KiCad 10.0.9)

- **Summary:** Added a post-route cleanup phase after legal repair. Every kept net that still
  uses vias is re-routed with a higher via cost (3x) and zero history against the kept set; the
  new route replaces the old one only when it is legal and has fewer vias, or equal vias and a
  shorter length. Experiments showed both an inline hard reroute during legalization and
  running via cleanup before repair reduced completion (103-106/110 vs 107/110 on the 2-layer
  board), so cleanup runs after repair and the inline reroute was removed.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Validation (KiCad 10.0.9):**
  - 2-layer `interf_u`, 0.2 mm grid, 12 passes, seed 2 single attempt: 107/110 nets, 107 vias
    (4 saved), 27 s; 3 attempts: 107/110, 107 vias, 88 s.
  - 4-layer `interf_u`, 0.15 mm grid, 12 passes, attempts default 3: **110/110** nets on the
    2nd attempt, **48 vias** (was 55, 7 saved), 0 unrouted, 93 s, plan validation OK; applied
    + KiCad DRC: 1 baseline `starved_thermal` error, 0 unconnected, 0 clearance/short/hole
    errors.
  - Ablation (2-layer, seed 2): cleanup before repair → 106/110; inline hard reroute → 105/110;
    both → 103/110; neither (current) → 107/110 with cleanup after repair.

## 2026-12-26 — Recursive rip-up chain legal repair (KiCad 10.0.9)

- **Summary:** Replaced the single-level legal-repair trial (rip a prefix of victims and
  require immediate hard reroutes) with a transactional recursive chain `place_with_ripups`:
  place a missing net by hard route, else soft-route and displace every kept net its path
  crosses, then recursively re-place each displaced net (depth 4, budget 48 per missing net,
  up to 3 rounds, kept-set snapshot restored on any failure). Displaced nets are re-placed in
  priority order; `SPCB_DEBUG` prints the chain.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Validation (KiCad 10.0.9):**
  - 2-layer `interf_u`, 0.2 mm grid, 12 passes: seed 2 single attempt **108/110** nets
    (was 107/110; chain placed 3 nets), 111 vias, 26 s; 3 attempts: 108/110, 91 s. Plan
    clearance/width audit OK; applied + DRC: 0 copper clearance/short/hole findings, 6
    `starved_thermal` zone errors, unconnected items only from the 2 unrouted nets.
  - 4-layer `interf_u`, 0.15 mm grid, 12 passes: **110/110** nets, 48 vias, 0 unrouted, 76 s
    (faster than 93 s), validation OK; applied + DRC: 1 baseline `starved_thermal` error, 0
    unconnected, 0 clearance/short/hole findings.
  - Deeper/bigger repair limits (depth 5, budget 64) did not recover the last 2 nets on the
    2-layer board, so depth 4 / budget 48 was kept.
  - `cargo test`: 27 tests pass.

## 2026-12-26 — Placement regularization + silkscreen reference relocation (KiCad 10.0.9)

- **Summary:**
  - Placer: added `PlaceOptions.displacement_weight` (CLI `--place-displacement-weight`,
    default 0.05 per mm). Annealing energy = pure HPWL + weight * sum of footprint
    displacement from original positions; metrics still report pure HPWL. Seed 3 / 4000
    iterations on `interf_u`: HPWL 6883 → 5986.5 mm with 261.7 mm total displacement (before:
    6157.4 mm HPWL with 390.3 mm displacement, max single move 65.7 mm → 32.1 mm).
  - Router: tried a Prim-like dynamic pad order for multi-terminal nets; it kept 108/110
    but increased length (5060 → 5411 mm) and vias (111 → 118), so it was reverted.
  - Apply script: added `relocate_moved_references` which checks every visible reference
    designator against pads, other footprint graphics (no text), visible silk texts and board
    silk drawings; colliding designators move to the nearest free candidate above/below/left/
    right/corner of the footprint body, otherwise stay unchanged.
- **Files Changed:** `crates/spcb-place/src/placer.rs`, `crates/spcb-cli/src/main.rs`,
  `scripts/apply_plan.py`, `README.md`, `log.md`.
- **Validation (KiCad 10.0.9):**
  - Placement only on `interf_u` (seed 3, 4000 iters): 22 moved, 3 fixed; silk errors after
    apply dropped from silk_over_copper 3 + silk_overlap 10 to 2 + 3 (remaining are board
    silkscreen text vs moved footprint and one footprint-graphics pair).
  - Placement + routing on `interf_u` (0.2 mm grid, 10 passes, 2 attempts): routing after
    placement improved from 98/110 to **105/110** nets, 127 vias, 51 s total; applied, DRC
    error types: only `starved_thermal` 4 (zone baseline); silkscreen errors **0**
    (23 reference designators relocated), copper clearance/short/hole 0; unconnected items
    only from the 5 unrouted nets.
  - `cargo test`: 27 tests pass.

## 2026-12-26 — Per-net routed lengths + length group verification (KiCad 10.0.9)

- **Summary:** Added `RouteStats.net_lengths_mm` (per-net planned track length, summed over
  all layers), `LengthGroup` requirements (`name`, `nets`, `min_length_mm`, `max_length_mm`,
  `max_skew_mm`) stored in `RouteRules.length_groups`, and a `length_groups` validation check
  that reports min/max/skew violations and missing/unrouted nets. `spcb rules` summary lists
  the groups; `examples/requirements.example.json` shows the format. This is verification only
  (no meander/length enforcement in A*).
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `crates/spcb-cli/src/main.rs`,
  `examples/requirements.example.json`, `README.md`, `log.md`.
- **Negative results recorded:**
  - Prim-like dynamic pad ordering for multi-terminal nets: completion stayed 108/110 but
    routed length grew 5060 → 5411 mm and vias 111 → 118; reverted.
  - Octilinear path shortcutting inside A*: a first version allowed shortcuts through cells
    that were soft conflicts on the original path (validator found planned-net crossings,
    110/110 with clearance failures). Fixed to free-intermediate-cells only, which validated
    cleanly but reduced completion to 106/110 (length 5515 mm vs 5060 mm); reverted.
  - Zone-net (GND) priority experiments (5 and 90): 103/110 and 106/110 vs 108/110 default.
- **Validation:** new validator test covers skew/max/min/missing-net cases; `cargo test`
  passes 28 tests.

## 2026-12-26 — Length-group meander tuning + BOM-tolerant JSON (KiCad 10.0.9)

- **Summary:** Length groups are now tuned, not only checked. After via/length cleanup, for
  each group the router computes the required minimum length (`min_length_mm` and
  `max_len - max_skew_mm`) and inserts a rectangular meander bump (`add_meander`) into a
  grid-aligned straight segment of each shorter net: all new cells must be free for that net
  (`blocked == 0`, clearance-safe by the grid guard), bump height is rounded up to the grid,
  and a bump is accepted only if the resulting group length/skew limits stay satisfied.
  Extra length is a multiple of `2 * grid`. Also fixed a zero-length track created when the
  bump ends exactly on a segment endpoint, and CLI JSON loading now tolerates a UTF-8 BOM
  (PowerShell/Notepad-written requirement files).
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `crates/spcb-cli/src/main.rs`, `README.md`,
  `log.md`.
- **Validation (KiCad 10.0.9):**
  - New synthetic test `length_group_meander_tunes_skew_cleanly`: skew 0.5 mm group requires
    a 1.6 mm bump on the shorter net; reported per-net lengths differ by 0.4 mm, planned
    clearance audit empty, validation `length_groups` OK.
  - `ecc83-pp` length group `Net-(U1A-K)` (12.50 mm) / `Net-(P4-P1)` (13.04 mm) with
    `max_skew_mm: 0.2` (grid 0.25 mm): router added a 0.50 mm meander → 13.00 mm / 13.04 mm;
    validation OK (`length_groups` true); applied + KiCad DRC: 0 errors, 0 unconnected, no
    dangling/zero-length tracks (warnings: library + silk edge baseline).
  - `cargo test`: 29 tests pass.

## 2026-12-26 — Cycle-safe recursive rip-up chain with alternate soft paths (KiCad 10.0.9)

- **Summary:** Debugging the last two missing nets on the 2-layer board showed the repair chain
  oscillating in mutual displacement cycles (`GND ↔ /MA0`, `/PC-A3 ↔ /PC-A4`). The chain now
  keeps a recursion stack and rejects any soft path that would displace a net already waiting
  in the chain, and tries three soft-penalty scales (1x, 3x, 10x) per call to look for an
  alternative path. Trials remain transactional.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `log.md`.
- **Validation (KiCad 10.0.9):**
  - 2-layer `interf_u`, 0.2 mm grid, 12 passes, seed 2 single attempt: unchanged **108/110**
    nets, 110 vias, 5031.1 mm length, 27 s; plan clearance/width audit passes. The remaining
    two nets (`/PC-A3`, GND) still have no alternative legal placement at this grid, so cycle
    prevention removes wasted recursion but does not raise completion on this board.
  - 4-layer `interf_u` baseline remains 110/110 nets, 48 vias, validation OK.
  - `cargo test`: 29 tests pass.

## 2026-12-26 — Two-pass post-route via/length cleanup (KiCad 10.0.9)

- **Summary:** Ran the post-route via/length cleanup up to two passes (stop early when a pass
  accepts nothing), so a rerouted net can free space that lets another net shed vias or shorten.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Validation (KiCad 10.0.9):**
  - 2-layer `interf_u`, 0.2 mm grid, 12 passes, seed 2 single attempt: **108/110** nets,
    **110 vias** (was 111), 5031.1 mm length (was 5060.1), 26 s; 5 vias saved across 18 net
    updates; plan clearance/width audit passes.
  - 4-layer `interf_u`, 0.15 mm grid, 12 passes, attempts default 3: **110/110** nets,
    48 vias (7 saved in 9 net updates), 0 unrouted, 77.7 s, plan validation OK.
  - `cargo test`: 29 tests pass.

## 2026-12-26 — Differential pair follower routing (KiCad 10.0.9)

- **Summary:** Added `diff_pairs` requirements (`name`, `p_net`, `n_net`, optional `gap_mm`,
  `max_skew_mm`; `_P`/`_N` net names are also auto-detected). Rule compilation resolves the
  gap (raised to the larger netclass clearance when smaller, with a note), raises P priority
  above N (61 vs 60), and adds an automatic length group when `max_skew_mm` is set. In the
  router, a pair follower (N) treats its partner's copper as hard-blocked at the resolved gap
  plus grid guard instead of netclass clearance, and receives a 0.8 step-cost discount on free
  cells parallel to P at the grid-snapped target spacing. `spcb rules` summary lists resolved
  pairs. This is follow-the-leader pair-aware routing, not a simultaneous coupled 2-net A*.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-cli/src/main.rs`, `examples/requirements.example.json`, `README.md`, `log.md`.
- **Validation:**
  - New synthetic test `diff_pair_follower_hugs_partner_and_tunes_skew`: P pads at y=6.0,
    N pads at y=7.0, gap 0.2 mm, max skew 0.4 mm, grid 0.2 mm. Follower runs on the preferred
    row y=6.7 (snapped 0.6 mm centre spacing from P at y=6.1) instead of its original row; the
    planned clearance audit is empty; the auto length group passes.
  - `cargo test`: 30 tests pass.

## 2026-12-26 — External `.spcb/` project config and skill pack loader (KiCad 10.0.9)

- **Summary:** Added `spcb-kicad/src/config.rs` and CLI wiring so rules and declarative skills
  can be updated by editing external files, without rebuilding the binary:
  - `.spcb/project.json` (`spcb-project/1`): `requirements_file`, `skills_index`, `plane_layers`,
    `fixed`, `placement` defaults (`displacement_weight`, `margin_mm`, `max_height_mm`,
    `iterations`) and `routing` defaults (`grid_mm`, `route_passes`, `attempts`, `via_cost`,
    `soft_penalty`). Found from the board directory or up to four ancestors. Precedence:
    explicit CLI flag > project.json > built-in default; `--rules` still bypasses
    requirements/skills.
  - `.spcb/skills/index.json` + skill JSON (`spcb-skill/1`): `id`, `version`, `applies_to`
    (`layers`, `layers_in`; non-matching packs are skipped), `rules` (`power`, `impedance`,
    `overrides`, `length_groups`, `diff_pairs`, `plane_layers`) merged after the requirements
    file in index order, and `checks` (`min_track_width`, `min_clearance` floors; unsupported
    check types reported in notes). Missing files/bad schemas produce warnings/notes.
  - Applied skills are recorded in `RouteRules.applied_skills` (id, version, relative file,
    SHA-256) and in `spcb rules` / plan rules JSON. `spcb rules` and `spcb verify` use the
    same loader. CLI tuning options changed to optional so project defaults can fill them.
  - Added `examples/spcb-config/.spcb/` template and README section.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/src/config.rs`, `crates/spcb-kicad/src/lib.rs`,
  `crates/spcb-kicad/tests/config.rs`, `crates/spcb-cli/src/main.rs`,
  `examples/spcb-config/.spcb/**`, `README.md`, `log.md`.
- **Validation:**
  - New `spcb-kicad` config tests (project discovery from a board subdirectory, layer-filtered
    skill loading, missing-file warning, SHA-256 record, merge, check floors, plane layer
    collection, applied-skill serialization round-trip).
  - End-to-end on a temporary `ecc83-pp` copy with `.spcb/` config: skill override raised
    `Net-(U1A-K)` width 0.30 → 0.35 mm, skill length group tuned a 0.50 mm meander, project
    routing defaults applied (grid 0.25, 6 passes, 1 attempt), 9/9 nets routed, validation OK
    including `length_groups`, `applied_skills` recorded with SHA-256.
  - `cargo test`: 32 tests pass.

## 2026-12-26 — Embedded 3D WebGL viewer with smooth motion (`spcb serve`, KiCad 10.0.9)

- **Summary:** Added `spcb serve <board> [--plans DIR] [--port 8765] [--no-open]`, a
  dependency-free HTTP server (std TcpListener) serving an embedded WebGL 3D viewer
  (`crates/spcb-cli/assets/viewer.html`, `include_str!`). Endpoints: `GET /` and
  `GET /api/state` (board parsed by spcb-kicad + placement/route/validation JSON re-read from
  disk per request). Binds 127.0.0.1 only; opens the default browser unless `--no-open`.
  - 3D: copper layers are translucent plates in a Z stack with animated "layer separation"
    slider; tracks are ribbons on their layer plane; pads are layer-coloured polygons; vias
    are vertical pillars spanning the stack; components are wireframe boxes extruded from
    STEP height (top/bottom aware, locked = green); outline prism; unrouted nets as red 3D
    ratsnest plus optional all-net ratsnest.
  - Smooth motion: orbit drag with per-frame damped camera, wheel zoom with exponential
    smoothing, auto-rotate, Top/ISO/reset presets; route-plan reveal animation with easing
    (play/pause + timeline slider, auto-play on load); animated explosion slider.
  - Panels: layer toggles, board summary, plan stats (routed/unrouted, tracks/vias, length,
    grid/passes, placement HPWL) and validation check list.
- **Files Changed:** `crates/spcb-cli/src/serve.rs`, `crates/spcb-cli/assets/viewer.html`,
  `crates/spcb-cli/src/main.rs`, `README.md`, `log.md`.
- **Validation:**
  - `node --check` on the extracted viewer script passes (21 KB script, no syntax errors).
  - Server smoke test against a temporary `ecc83-pp` project + plan directory:
    `GET /` → 200 (25,966 bytes, title `sPCB-Routing 3D Viewer`), `GET /api/state` → 200
    (25,576 bytes: 2 layers, 33 pads, 20 route tracks, 6 validation checks).
  - WebGL rendering itself could not be visually inspected in this headless test; the
    geometry/route animation logic was reviewed and syntax-checked only.
  - `cargo test`: 32 tests pass.

## 2026-12-26 — Viewer: zones/keepouts, net highlight, per-layer pad colours, server test

- **Summary:**
  - Viewer now draws copper zones as translucent tints (keepouts red) with outlines on their
    layers; pads are coloured by their own layer slot (and highlighted when filtered); plan
    tracks use a lighter tint than committed copper; vias are highlightable.
  - Added "Net Highlight" input with datalist of board nets: the matching net's pads, tracks,
    vias and zones turn yellow while everything else dims to 12 % opacity.
  - `spcb serve --port 0` binds an OS-assigned free port and prints the actual URL.
  - Added `crates/spcb-cli/tests/serve_smoke.rs`: spawns the real `spcb` binary with
    `serve ... --port 0 --no-open`, reads the printed URL, checks `GET /` (title + WebGL
    setup), parses `GET /api/state` JSON (2 copper layers, 1 pad, net N1, no route) and checks
    a 404 path; kills the server afterwards.
- **Files Changed:** `crates/spcb-cli/assets/viewer.html`, `crates/spcb-cli/src/serve.rs`,
  `crates/spcb-cli/tests/serve_smoke.rs`, `README.md`, `log.md`.
- **Validation:** `node --check` on the extracted viewer script passes (23.5 KB script);
  `cargo test`: **33 tests pass** including the new end-to-end serve test.

## 2026-12-26 — Routing experiments: grid lattice offset and layer direction penalty (KiCad 10.0.9)

- **Summary:** Added two opt-in routing tunables (defaults unchanged):
  `RouteOptions.grid_offset_cells` / CLI `--grid-offset-cells X,Y` (shifts the grid lattice
  in grid-cell fractions, extra grid column/row keeps the board covered) and
  `RouteOptions.direction_penalty` / CLI `--direction-penalty P` (extra step cost for moving
  perpendicular to a layer's preferred direction: even signal slots horizontal, odd vertical).
  The lattice offset is computed as `x0 = bbox0 - grid + offset` so an offset of 0 keeps the
  original lattice.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-cli/src/main.rs`,
  `README.md`, `log.md`.
- **Validation (2-layer `interf_u`, 0.2 mm grid, 12 passes, seed 2, single attempt):**
  - Baseline (offset 0,0; direction penalty 1.0): **108/110** nets, 110 vias, 267 tracks.
  - Grid offsets: (0.5, 0) → 104/110, (0, 0.5) → 106/110, (0.5, 0.5) → 106/110;
    cycling offsets across the 3 default attempts dropped the best result from 108 to 106
    and raised runtime to 133 s, so the attempt loop was reverted to vary only the seed.
  - Direction penalty: 1.12 → 107/110 (118 vias), 1.3 → 106/110 (125 vias); default 1.0 kept.
  - `cargo test`: 33 tests pass.

## 2026-12-26 — Multi-resolution investigation + `--fine-retry` (KiCad 10.0.9)

- **Experiment (CLI two-step):** applied the best 2-layer plan (108/110, 110 vias) to a fresh
  copy, then ran the router again on the applied board with grid 0.1 mm and 12 passes: all
  108 routed nets were skipped as existing copper and the 2 remaining nets (`/PC-A3`, GND)
  stayed unrouted (0 rescued, 5.1 s). Reason: coarse parallel tracks are spaced ≥ 0.654 mm
  centre-to-centre (width 0.4 + clearance 0.254), so a 0.1 mm lattice cannot fit a new net
  between them; the bottleneck is channel capacity, not lattice quantisation.
- **Summary:** Added `--fine-retry` (off by default) to `spcb plan`: when nets remain
  unrouted, the kept plan copper is appended to an in-memory board copy (treated as committed
  copper) and only the remaining nets are retried on a half-size grid (1 attempt, shifted
  seed). Rescued nets are merged into the plan (tracks, vias, unrouted list, stats and
  per-net lengths are recomputed) and a warning notes the rescue. Useful for fine-pitch
  escape/narrow edge cases where sub-grid alignment matters.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `README.md`, `log.md`.
- **Validation:** `--fine-retry` on 2-layer `interf_u` (0.2 mm grid, seed 2, 1 attempt):
  108/110 unchanged, rescued 0, total 41 s (adds ~5 s when nets remain unrouted); no change
  to default behaviour. `cargo test`: 33 tests pass.

## 2026-12-26 — Optional neck-down rescue and validator floor (KiCad 10.0.9)

- **Summary:** Added `RouteRules.neck_down_width_mm` (serde default None). CLI
  `--neck-down-width W` on `plan` (and `verify` to override a recompiled rule table): after
  the normal router/fine-retry, still-unrouted net rules are copied with `width_mm = W` and
  retried against the kept plan copper (treated as committed obstacles); rescued tracks/vias
  are merged and stats/net lengths recomputed (`merge_extra_plan`, shared with fine retry).
  Validation width check now accepts `min(netclass width, max(W, board min track width))`;
  a new informational `neck_down` check lists nets whose tracks are thinner than their
  netclass width. `spcb plan` stores the floor in the rules file and adds a note.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-validate/src/lib.rs`, `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-cli/src/main.rs`, `README.md`, `log.md`.
- **Validation:**
  - New validator test: a 0.25 mm track on a 0.4 mm netclass fails without neck-down, passes
    with a 0.2 mm floor plus a `neck_down` report item, fails again when the floor is 0.3 mm.
  - 2-layer `interf_u` (0.2 mm grid, seed 2, 1 attempt) with `--fine-retry
    --neck-down-width 0.25`: 108/110 unchanged, rescued 0; plan clearance/width audit OK;
    `neck_down` check present ("0 net(s) use tracks thinner than netclass width"); 43.6 s.
    The last 2 nets still do not fit because 0.8 mm coarse-lattice channels cannot hold
    another 0.25 mm track with 0.254 mm clearance even in the best case; the option is
    intended for fine-pitch / edge-channel cases on other boards.
  - `cargo test`: 34 tests pass.

## 2026-12-26 — Global neck-down cap (`--neck-down-all`): 2-layer 110/110 (KiCad 10.0.9)

- **Summary:** Added `RouteOptions.max_width_mm` (router caps every net's routing width from
  the start, including obstacles/clearances) and CLI `--neck-down-all` paired with
  `--neck-down-width W`. Original netclass widths stay in the rule table; validation accepts
  tracks down to the neck-down floor and the `neck_down` check reports every affected net.
  Rationale: the 2-layer benchmark is channel-capacity bound at 0.4 mm width + 0.254 mm
  clearance (0.8 mm lattice spacing); capping all widths at 0.25 mm reduces required centre
  spacing to 0.504 mm (0.6 mm lattice), freeing a third of the channel capacity.
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `crates/spcb-cli/src/main.rs`, `README.md`,
  `log.md`.
- **Validation (2-layer `interf_u`, 0.2 mm grid, 12 passes, seed 2, 1 attempt):**
  - `--neck-down-width 0.25 --neck-down-all`: **110/110 nets routed**, 328 tracks, 128 vias,
    0 unrouted, **plan validation OK** (clearance/width, connectivity, length, neck_down check
    listing 110 nets at 0.250 mm vs 0.400 mm netclass), 28 s.
  - Applied to a fresh copy; `kicad-cli` DRC: **0 unconnected**, 0 clearance/short/hole
    errors, only 4 baseline `starved_thermal` zone errors (netclass width is not a KiCad DRC
    rule; board minimum track width is 0.1 mm).
  - New test `max_width_cap_applies_from_the_start`; `cargo test`: 35 tests pass.
  - Electrical caution recorded: 0.25 mm tracks are thinner than the 0.4 mm netclass, so
    current/impedance must be reviewed; per-net widths in requirements/rules are the
    selective alternative.

## 2026-12-26 — Multi-strategy virtual routing `spcb optimize` (KiCad 10.0.9)

- **Summary:** Added the `optimize` subcommand: runs several routing candidates virtually in
  memory on the unmodified board (`{full width} ∪ --neck-caps` × `--grids`/`--grid`), using
  the normal router with `RouteOptions.max_width_mm` caps; validates each candidate with
  `validate_plan`, computes routed/unrouted, tracks, vias, length, necked-down net count and
  width-loss (mm²), ranks them by `--objective completion|width|vias` and writes the best
  plan as `<out>/<stem>.rules.json/.route.json/.validation.json` plus per-candidate artifacts
  under `<out>/candidates/<NN>_<name>/` and a JSON summary. The board file is never modified.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `README.md`, `log.md`.
- **Validation (2-layer `interf_u`, `--grid 0.2 --seed 2 --attempts 1 --passes 12`,
  objective completion):** candidates: `full_g0.200` → 108/110 (110 vias), `w0.300_g0.200`
  → 108/110 (133 vias), `w0.250_g0.200` → **110/110 (328 tracks, 128 vias, validation OK)**;
  best selected `w0.250_g0.200`, summary `ok: true`, total wall time 101 s. `cargo test`:
  35 tests pass.

## 2026-12-26 — Parallel virtual routing (`rayon`) + viewer GPU buffer caching

- **Summary:**
  - `spcb optimize` now evaluates its candidate routings in parallel with Rayon
    (`jobs.par_iter()`), collecting results in deterministic job order for writing, ranking and
    the summary; `rayon` added to the workspace and `spcb-cli`.
  - Viewer: geometry is built and uploaded to GPU vertex buffers only when it actually
    changes (layer explosion/route reveal still animating, layer toggles, net filter, ratsnest
    or component-box toggles). When settled, the render loop only updates the MVP uniform and
    draws the cached buffers (`drawCached` binds the buffer and attributes per draw); camera
    orbit/zoom no longer rebuilds JS arrays or re-uploads buffers.
  - GPU compute offload of obstacle rasterization (`wgpu`) was **not** implemented in this
    pass: candidate-level CPU parallelism already gives ~2x on the benchmark and A* remains
    inherently sequential; a wgpu backend needs its own shader/fallback/test milestone.
- **Files Changed:** `Cargo.toml`, `crates/spcb-cli/Cargo.toml`, `crates/spcb-cli/src/main.rs`,
  `crates/spcb-cli/assets/viewer.html`, `README.md`, `log.md`.
- **Validation:**
  - `spcb optimize` on 2-layer `interf_u` (`--grid 0.2 --seed 2 --attempts 1 --passes 12`,
    objective completion): **48.2 s** wall time (was 101.2 s), same candidates (108/108/110)
    and best `w0.250_g0.200` (110/110, 128 vias, validation OK).
  - Viewer script `node --check` passes (24.3 KB); vertex-buffer caching logic reviewed.
  - `cargo test`: 35 tests pass.

## 2026-12-26 — Parallel seeded attempts inside `route_board` (rayon, KiCad 10.0.9)

- **Summary:** When `attempts > 1`, `route_board` now evaluates all seeded attempts in
  parallel using a Rayon thread pool capped at `min(attempts, 4)` threads (bounds memory),
  collects results in attempt order and picks the best plan by (unrouted, vias, length);
  ties keep the earliest attempt. `rayon` added to `spcb-route`. Attempts still vary only the
  seed.
- **Files Changed:** `crates/spcb-route/Cargo.toml`, `crates/spcb-route/src/router.rs`,
  `README.md`, `log.md`.
- **Validation (2-layer `interf_u`, 0.2 mm grid, 12 passes):**
  - `spcb plan --seed 1` with default attempts=3: **64.6 s** wall time (previous sequential
    3-attempt run ~125-133 s), best plan 108/110 nets, 110 vias, 5031.1 mm, warning
    "best of 3 seeded attempt(s) selected (base seed 1)".
  - `cargo test`: 35 tests pass; `spcb optimize` candidates remain parallel with attempts=1
    each by default.

## 2026-12-26 — Optimize candidate axes: seeds + rescued variants; 4-layer benchmark

- **Summary:** Extended `spcb optimize` candidate space: `--seeds 2,3` adds seeds beside
  `--seed`, and `--rescue` adds a rescued variant per (width cap, grid, seed) that runs
  fine-grid retry around the kept copper and then `neck_down_rescue` for remaining nets.
  Candidate labels now include `_s<seed>` and `_r`; all candidates still run in parallel.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `README.md`, `log.md`.
- **Validation (4-layer `interf_u`, `--grids 0.15 --neck-caps 0.25 --seeds 2 --rescue
  --attempts 1 --passes 12 --seed 1`, objective completion):** 8 parallel candidates, 97.4 s:
  `full_g0.150_s1` 109/110 (44 vias); `full_g0.150_s2` **110/110, 48 vias, neck_nets 0,
  validation OK**; `w0.250_g0.150_s1` 108/110 (22 vias); `w0.250_g0.150_s2` 110/110, 27 vias
  but 110 necked-down nets. Best selected: `full_g0.150_s2` (full width) because the
  completion objective breaks ties by fewer necked-down nets. Rescue variants matched their
  base candidates on this board. `cargo test`: 35 tests pass.

## 2026-12-26 — Dedicated sPCB-Routing MCP server (`spcb mcp`)

- **Summary:** Added a built-in MCP stdio server (`crates/spcb-cli/src/mcp.rs`, `spcb mcp`)
  speaking newline-delimited JSON-RPC 2.0 with the `tools` capability: `initialize`
  (echoes client protocol version, serverInfo `spcb-routing`), `notifications/initialized`
  (no response), `ping`, `tools/list`, `tools/call`; unknown methods return -32601.
  Six tools wrapping the same executable (CLI parity, single-file, no Python/Node): 
  `spcb_inspect`, `spcb_rules`, `spcb_plan`, `spcb_optimize`, `spcb_verify`, `spcb_apply`
  (refuses unless confirm=true). Tool results return text content plus structuredContent
  (`exit_code`, parsed JSON output) and isError on non-zero exit.
  Registered `spcb` under `mcp.servers` in the local OpenCode config (backup
  `opencode.jsonc.bak-spcb-20261226-182216` created before the edit).
- **Files Changed:** `crates/spcb-cli/src/mcp.rs`, `crates/spcb-cli/src/main.rs`,
  `crates/spcb-cli/tests/mcp_smoke.rs`, `README.md`, `log.md`,
  `~/.config/opencode/opencode.jsonc` (new `spcb` server entry).
- **Validation:**
  - New integration test `mcp_smoke`: spawns `spcb mcp`, sends initialize + initialized
    notification + tools/list + tools/call(spcb_inspect) + tools/call(spcb_apply,
    confirm=false); verifies 4 responses (notification unanswered), all 6 tool names and
    object schemas, successful inspect output, confirm=false refusal, clean server exit.
  - `cargo test`: all 34 tests pass (CLI integration: serve + mcp = 2; core 8; kicad 7;
    place 4; route 9; validate 4). The MCP client picked up the new `spcb` server entry
    automatically (namespace `spcb` is live).

## 2026-12-26 — P0 fixes from the drone_toy_tx field report

- **A1 (paste-only pads):** `spcb-kicad/board.rs` no longer turns SMD pads without any copper
  layer (e.g. QFN EPAD `F.Paste` windows) into phantom F.Cu/B.Cu copper; they are skipped.
  `np_thru_hole` pads keep `drill_mm` with an empty copper layer list (hole-only obstacles).
- **A2 (zone-net pad inflation):** `spcb-route` removed the extra `zone.clearance_mm`
  inflation around foreign zone-net pads (it blocked 0.5 mm-pitch neighbours). Only the
  normal netclass clearance + grid guard applies; thermal spokes are a post-refill DRC check.
- **A3 (pad terminal cells):** pad centre cell is still preferred (stable dynamics), but when
  that cell is blocked on every pad layer the router falls back to every grid cell whose
  centre lies inside the pad copper (large pads/EPADs/fine-pitch blocked centres), then the
  nearest cell.
- **A4 (hole clearance):** foreign drilled pads (including NPTH with no copper) now mark
  track obstacles at `hole_clearance + drill/2 + halfw + guard` on all signal layers; the
  validator reports `hole:` findings for planned tracks too close to any foreign drilled hole.
- **A5 (UNC apply):** `apply_plan.py` saves locally with pcbnew, copies the staged board to a
  temp file **in the destination directory**, then does same-directory `os.replace`
  (no cross-drive/UNC WinError 17); destination temp is removed on failure.
- **A6 (`kicad_pro` BOM/parse):** project loader strips UTF-8 BOM; missing/unreadable/invalid
  `.kicad_pro` produces explicit `kicad_pro ...` warnings on the Board and in rule notes
  instead of silently using defaults.
- **A7 (placer 0 moves):** the placer checks whether the initial placement satisfies the
  courtyard/margin constraints and emits warnings when it is infeasible and/or no legal move
  was accepted (no more silent 0-move success for over-tight margins).
- **Files Changed:** `crates/spcb-kicad/src/board.rs`, `crates/spcb-kicad/src/project.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `crates/spcb-kicad/tests/compat.rs`,
  `crates/spcb-place/src/placer.rs`, `scripts/apply_plan.py`, `README.md`, `log.md`.
- **Validation:** new tests for paste-only skip + NPTH no-copper pads, BOM project parsing +
  invalid-JSON warning, planned-track NPTH hole clearance (and clean detour), neck-down floor
  adjusted to the default netclass; `cargo test` passes 39 tests (CLI 2, core 8, kicad 9,
  place 4, route 10, validate 6). On 2-layer `interf_u`
  (0.2 mm grid, 12 passes) the changed obstacle field shifts the best seed: single-seed full
  width seed 2 is now 106/110, while `--neck-down-width 0.25 --neck-down-all` seed 3 reaches
  **110/110 (339 tracks, 139 vias, 26 s, validation OK)**; `spcb optimize --seeds 1,3`
  recovers it.

## 2026-12-26 — P1 follow-ups: apply auto-verify/rollback, MCP parity, config diagnostics

- **B3 apply verify/rollback:** `spcb apply --verify` (MCP `spcb_apply` arg `verify`) runs
  `kicad-cli pcb drc` on the freshly applied board. The JSON report gains `drc`,
  `verify_ok`; on DRC errors / unconnected items / schematic parity issues the backup is
  copied back over the board (`rolled_back: true`, `ok: false`, exit 2);
  missing kicad-cli or DRC failure is reported as `verify_error` (exit 2). Without `--verify`
  behaviour is unchanged.
- **B4 MCP parity + structured errors:** MCP `spcb_plan` schema now exposes `margin`,
  `place_iterations`, `place_displacement_weight`, `no_skip_existing`, `grid_offset_cells`
  and `direction_penalty`; `spcb_apply` exposes `verify`. Structured tool results now carry
  `structuredContent: {ok, exit_code, output}` on both success and failure (tool-level errors
  still set `isError: true`), so validation exit code 2 is a structured result instead of a
  bare exception string.
- **B7 diagnostics:** rule notes now state the effective `skip_zone_nets` value and that the
  CLI flag/default overrides the requirements file (together with existing project config,
  applied skills and `kicad_pro` warning notes).
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `README.md`, `log.md`.
- **Validation:** `spcb apply --verify` on a fresh routed 2-layer `ecc83-pp` copy: exit 0,
  `ok: true`, `verify_ok: true`, `drc.errors = 0`, `unconnected = 0`; `cargo test`: all 39
  tests pass (including `mcp_smoke` after schema/structuredContent changes). Remaining P1/P2
  items (routability-aware placement, automatic fine-pitch neck-down, partial apply/rebase,
  zone automation, comparison reports) are still open.

## 2026-12-26 — Remaining-report batch: report command, auto neck-down rescue, height map

- **Summary:**
  - `spcb report <board> [--plans DIR] [--out report.md] [--drc]`: Markdown comparison report
    from plan JSON files (board summary, placement HPWL before→after and moved/fixed counts,
    routing table, notes, unrouted reasons, top-15 longest nets, validation checks with items,
    optional kicad-cli DRC summary).
  - `spcb plan --auto-neck-down` (also MCP `spcb_plan` arg): after normal routing, retries
    still-unrouted nets at 60 % of the netclass width (min 0.15 mm, snapped to 0.05 mm →
    0.25 mm for 0.40 netclass) via `neck_down_rescue`; rules store the floor and validation
    reports it in the `neck_down` check.
  - `spcb plan --height-map heights.json` (MCP arg too): fills missing footprint body heights
    from a JSON `{REF: height_mm}` map (source `height_map`) for 3D placement checks.
  - MCP `spcb_plan` schema/call updated for the new options.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `README.md`, `log.md`.
- **Validation:** `spcb report` on a generated plan writes the Markdown report successfully;
  `--auto-neck-down` on 2-layer `interf_u` (seed 3, single attempt, 0.2 mm grid) rescues one
  net (106 → 107/110, validation fails only on the 3 remaining unrouted nets); note that
  this is a rescue pass and differs from `--neck-down-all` (routes every net at the floor
  from the start, 110/110 with seed 3). `cargo test`: 39 tests pass.
- **Still open from the report:** routability/RF/silk-aware placement (beyond height map and
  ref relocation), true per-pin fine-pitch neck-down in A*, partial apply/rebase, zone
  stitching automation, 3D plan preview PNG via MCP, netlist benign-pattern ignore rules,
  `.kicad_dru` parsing, benchmark fixtures for QFN/USB-C boards, plan checksum embedding.

## 2026-12-26 — Free through-hole pad layer transitions (opt-in `--pth-transitions`, KiCad 10.0.9)

- **Summary:** `RouteOptions.pth_transitions` / CLI `--pth-transitions` (default off):
  `build_obstacles` marks grid cells inside the routed net's own through-hole pads
  (`free_via`); A* may change layers there for a 0.25 cost instead of `via_cost`, and the
  path-to-geometry step skips creating a via at those transitions (the existing plated hole
  connects the layers). Track runs on both layers end inside the pad copper.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-cli/src/main.rs`,
  `README.md`, `log.md`.
- **Validation (2-layer `interf_u`, 0.2 mm grid, 12 passes, seed 2, single attempt):**
  - Default (off): 108/110 nets, 110 vias, 267 tracks (baseline unchanged).
  - `--pth-transitions`: 106/110 nets, **104 vias** (6 fewer), 303 tracks, 42 s; planned
    clearance/width audit passes and every routed net is connected by the validator (only the
    4 unrouted nets are disconnected). With 3 attempts the best was 107/110, 112 vias.
    Completion dropped, so the option remains opt-in.
  - `cargo test`: 34 tests pass.

## 2026-12-26 - RF placement net weights and via-cost sweep

- **Summary:**
  - Placement `net_weights` (`PlaceOptions.net_weights`, `project.json` `placement.net_weights`):
    per-net HPWL weight multipliers multiply the compiled net weight used by the annealer, so
    critical nets (RF, clocks) stay short without changing the hard-constraint or baseline
    guarantees. CLI `spcb plan --net-weight NET=W` is repeatable; project config and CLI entries
    are merged with the CLI winning per net, invalid entries (`bad`, weight <= 0) are rejected,
    and effective weights are recorded in rules `notes`. MCP `spcb_plan` exposes `net_weights`
    (array of `"NET=W"`, object map or comma string accepted).
  - Optimize via-cost axis: `spcb optimize --via-costs 12,30` (CLI `--via-cost` still works as
    the single value) adds via cost to the candidate job tuple, passes it to
    `RouteOptions.via_cost`, labels multi-cost candidates with `_v<cost>` and reports `via_cost`
    per candidate. MCP `spcb_optimize` exposes `via_costs` and `via_cost`.
- **Files Changed:** `crates/spcb-place/src/placer.rs`, `crates/spcb-place/tests/place_basic.rs`,
  `crates/spcb-kicad/src/config.rs`, `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `crates/spcb-cli/tests/mcp_smoke.rs`, `README.md`, `log.md`.
- **Validation:**
  - New placement test `net_weights_shorten_critical_nets_in_placement`: with equal-weight nets
    the movable part stays near its start; weighting the RF net x10 pulls it toward the RF
    anchor (`cargo test`: 40 tests pass; MCP smoke test also asserts the new schema fields).
  - `spcb plan --stage place --net-weight "Net-(P1-PM)=5" --net-weight GND=2.5` on fresh
    2-layer `ecc83-pp`: notes contain `placement net weights: GND x2.50, Net-(P1-PM) x5.00`,
    14/15 footprints moved, weighted HPWL 649.67 -> 600.23 mm; malformed `--net-weight badentry`
    exits 1 with a clear error.
  - `spcb optimize --via-costs 12,30` on fresh `ecc83-pp` (grid 0.25, cap 0.25, 8 passes):
    exit 0, 4 candidates `full|w0.250_g0.250_s1_v12|v30`, best `full_g0.250_s1_v12`.
  - 2-layer `interf_u` (`p0check`, grid 0.2, seed 3, neck cap 0.25, 12 passes, 35.7 s):
    full width v12 = 107/110 nets, 107 vias, 4933.6 mm; v30 = 105/110, 97 vias, 5439.9 mm.
    cap 0.25 v12 = 110/110, 139 vias, 5547.4 mm; v30 = 109/110, 102 vias, 5038.2 mm. The
    default `completion` ranking keeps the 110/110 plan; `--objective vias` can select the
    lower-via variant. Higher via cost trades 1-2 unrouted nets for ~10-37 fewer vias on this
    2-layer board, which is why the sweep reports both.

## 2026-12-27 — Router performance: stage timings, obstacle caches, A* micro-optimizations

- **Summary:**
  - Added `RouteTimings` (`RouteStats.timings`, serde default) with `setup_ms`,
    `congestion_ms`, `legalization_ms`, `repair_ms`, `cleanup_ms`, `length_tuning_ms`,
    `finalize_ms`, selected-attempt `attempt_ms` and whole-call `total_ms` (parallel
    attempts set `total_ms` to wall time including all attempts). `spcb plan` prints a
    `timing:` line and `spcb report` appends the breakdown when timings are non-zero.
  - `build_obstacles` now caches per-net board-only masks as packed bitsets
    (`StaticObstacles`, lazily built once per net per attempt and expanded into working
    masks) and caches router-owned route obstacles as deduplicated inflated cell lists
    (`RouteMask`, keyed by route version id + inflation signature: `inflate_g`,
    `clear+via_r`, `via_drill/2+hole_clear`). Differential-pair partner-gap routing keeps
    its direct hard-block path.
  - A* workspace reuses its `BinaryHeap`, skips the redundant full `parent` fill, and
    computes the octile heuristic from grid indices already held (no cell -> ix/iy div/mod
    per heuristic call); `route_net` no longer passes cell indices through `center_of_cell`.
  - Added `scripts/bench_router.py` for repeatable `spcb plan --stage route` wall-time
    benchmarks that print route JSON stage timings.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-route/src/router.rs`,
  `crates/spcb-cli/src/main.rs`, `scripts/bench_router.py`, `README.md`, `log.md`.
- **Reason:** Router wall time was dominated by obstacle construction and A* expansions;
  each `build_obstacles` call re-rasterized all board copper and every already-routed net,
  repeated for every net in every pass and throughout legal repair/cleanup. No timing
  fields existed to localize the cost.
- **Root Cause:** Static board obstacle geometry depends only on the routed net's rule
  and own-net exclusions, not on the pass/kept set, yet was rebuilt on every call;
  router-owned route masks were re-rasterized per net per call instead of reused per route
  version; A* cleared a full `parent` array and allocated a fresh heap for ~3.8k searches
  per single-attempt run (112.8 M expansions).
- **Validation (KiCad 10.0.9, Ryzen 7 8845HS, release build, identical geometry verified):**
  - Baseline instrumented profile on 2-layer `interf_u` (`p0check`, grid 0.2 mm, 12 passes,
    seed 2, 1 attempt, full width): attempt 34.87 s = setup 0.014 s, congestion 20.94 s,
    legalization 0.77 s, repair 11.87 s, cleanup 1.27 s; obstacles 13.31 s (done-net
    rasterization 12.17 s) + A* 16.99 s (~3.8k calls, 112.8 M expansions).
  - After static bitset cache: attempt 30.66 s (congestion 17.84 s, legalize 0.53 s,
    repair 11.18 s). After route-mask cache: attempt 19.0 s, obstacles 2.14 s (done-net
    0.84 s), A* 16.59 s; final clean build attempt **18.84 s** (total 18.86 s) with same
    106/110, 339 tracks, 146 vias, 5292.4 mm and byte-identical track/via arrays.
  - 2-layer `interf_u` `--neck-down-width 0.25 --neck-down-all` seed 3: wall 27.5 s ->
    **14.8 s**, attempt 13.25 s (congestion 7.79 s, legalization 0.50 s, repair 4.21 s,
    cleanup 0.74 s), 110/110, 339 tracks, 139 vias, 5547.4 mm, validation OK, byte-identical
    tracks/vias.
  - 4-layer `interf_u` (`opt4l` board, grid 0.15 mm, 12 passes, seed 2, 1 attempt): old and
    new binaries both produce 109/110, 239 tracks, 41 vias, 4649.6 mm (byte-identical
    tracks/vias/unrouted); wall 42.07 s -> **20.40 s** (attempt 19.52 s).
  - 3 parallel attempts (2-layer, grid 0.2 mm, 12 passes, seed 1, full width): wall 20.55 s,
    selected 107/110, selected attempt 17.11 s, `total_ms` 19.61 s, warning "best of 3
    seeded attempt(s) selected".
  - `scripts/bench_router.py` smoke test on `ecc83-unrouted` printed wall + timing row.
  - `cargo test`: **40 tests pass** (CLI 2, core 8, kicad 9, place 5, route 10,
    validate 6). `RouteStats` serde defaults keep older route JSON readable.
- **Still open:** A* expansions (~112 M on the 2-layer full-width run, mostly failed
  recursive legal-repair soft searches) are now ~85% of router time; further gains need
  search/repair algorithm changes rather than obstacle construction. 2-layer full-width
  completion remains seed-sensitive (106/110 for seed 2, 107/110 best of seeds 1-3).

## 2026-12-27 — Router performance pass 2: A* hot-loop optimizations

- **Summary:**
  - A* passability now uses the `owner` grid alone (`-1` free, `-2` hard, `-3` hard
    differential-pair block, `>= 0` soft router copper); the `blocked` array is no longer
    read in the hot loop (`-1` iff `blocked == 0`, preserved by `set_owner` letting normal
    router copper claim `-3` cells just as it previously claimed free-owner partner-gap
    cells). `AStarParams.blocked` removed.
  - Preferred-cell lookup is skipped entirely when `has_preferred == false` (all non-follower
    nets); heap ordering uses direct finite-float comparisons instead of `total_cmp`; the
    octile heuristic uses precomputed goal offsets with the same f64 arithmetic.
  - Hot-loop slice accesses use raw pointers under `debug_assert` length checks, removing
    per-neighbour bounds checks; the soft/hard passability branch is a `const SOFT: bool`
    generic; zero-history searches (repair, cleanup) skip `history[]` loads and
    `history_weight` multiplies, and repair passes `history_weight = 0.0` since its history
    is all zero.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Reason:** After pass 1, A* was ~85% of router time (98.6 M soft + 4.4 M hard expansions
  on the 2-layer benchmark); per-neighbour bounds checks, two-array passability checks,
  `total_cmp` heap comparisons, and needless history loads/multiplies remained on the hot
  path.
- **Root Cause:** Passability was encoded in both `blocked: u8` and `owner: i16`, every
  neighbour accessed both arrays with bounds checks, the heuristic recomputed centre/grid
  division arithmetic per call, and repair/cleanup routed with a zero history array while
  still loading and multiplying it every neighbour.
- **Validation (release build, identical track/via arrays verified):**
  - 2-layer `interf_u` full-width seed 2 1 attempt: selected-attempt 18.84 s -> **16.93 s**
    (congestion 8.49 -> 7.95 s, repair 9.73 -> 8.41 s, cleanup 0.48 -> 0.42 s); 106/110,
    339 tracks, 146 vias, 5292.4 mm, byte-identical tracks/vias.
  - 2-layer `interf_u` `--neck-down-width 0.25 --neck-down-all` seed 3: attempt 13.25 ->
    **12.22 s** (wall 13.28 s), 110/110, validation OK, identical tracks/vias.
  - 4-layer `interf_u` (grid 0.15, 12 passes, seed 2, 1 attempt): attempt 19.52 -> 18.71 s
    (wall 19.54 s), identical 109/110 / 239 tracks / 41 vias.
  - 3 parallel attempts (2-layer seed 1): 107/110 selected, wall 20.8 s, selected attempt
    16.44 s, `total_ms` 19.88 s.
  - `cargo test`: **40 tests pass**.
- **Negative results (reverted):** f32 octile heuristic made seed 2 faster (107/110) but
  changed tie-breaking and regressed the neck-down benchmark to 109/110, so the f64
  heuristic was restored; custom 4-ary min-heap was ~10% slower than `BinaryHeap`;
  unrolling interior neighbours with a macro was slower; a hard-search DFS reachability
  precheck saved little because soft searches dominate and it added cleanup overhead;
  duplicate-soft-path skipping saved only ~0.2 s and changed budget semantics, so it was
  removed.

## 2026-12-27 — Router performance pass 3: A* loop arithmetic + obstacle data flow

- **Summary:**
  - Added `const HAS_HISTORY: bool` to `astar` (dispatched from `opts.history_weight != 0.0`)
    to remove the per-neighbour history branch from repair/cleanup searches.
  - Hoisted `layer * n`, `cell` row offsets and corner-cell indices out of the A* neighbour
    loop (replacing per-neighbour `ny * cols + nx` and repeated layer-base products).
  - Obstacle data flow: `Obstacles.via_blocked` is stored directly (the old `via_ok`
    allocation and full N-cell inversion loop were removed; A* checks `via_blocked == 0`),
    `preferred` is allocated only for a differential-pair follower with a routed partner,
    `free_via` is allocated only when `--pth-transitions` is enabled (empty otherwise with
    `has_free_via = false`, and A* skips the free-via load when disabled).
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Reason:** After pass 2 the remaining time was A* soft searches plus obstacle construction;
  the neighbour loop still had a history branch and repeated index arithmetic on every
  neighbour, and `build_obstacles` cleared/allocated three full-size helper arrays on every
  net/pass even when they were unused.
- **Root Cause:** `history_weight` was a runtime branch inside the innermost loop; cell
  offsets were recomputed from `nx`/`ny` per neighbour instead of derived from the popped
  cell's row offset; `via_ok`/`preferred`/`free_via` were eager allocations.
- **Validation (release build, identical track/via arrays verified):**
  - A/B on the same host, alternating binaries, 2-layer `interf_u` full-width seed 2:
    pass-2 binary selected attempt 17.99 s / 17.92 s, pass-3 binary **17.18 s / 16.42 s**
    (5.7–8.4 % faster); both produce 106/110, 339 tracks, 146 vias, 5292.4 mm,
    byte-identical tracks/vias.
  - 2-layer `interf_u` `--neck-down-width 0.25 --neck-down-all` seed 3: wall 13.94 s,
    attempt 12.86 s (varies for the same binary under host load; earlier pass-3 run was
    attempt 12.22 s), 110/110, validation OK, identical tracks/vias.
  - 4-layer `interf_u` seed 2: wall 20.96 s, attempt 20.00 s (earlier pass-3 run 18.71 s);
    109/110, 239 tracks, 41 vias, identical tracks/vias.
  - `cargo test`: **40 tests pass**.
- **Still open:** A* soft-search expansions dominate (~90% of router time, especially legal
  repair soft penalty trials). Further large gains need search/repair algorithm changes or
  safe parallelization of independent penalty trials, not more micro-optimizations.

## 2026-12-27 — Electrical Phase 1: impedance layer/width enforcement, protected neck-down, via limits

- **Summary:**
  - **Impedance targets**: `ImpedanceRequirement` gained optional `tolerance_pct` (default
    10%). Compile now stores `RouteRule.impedance` (`ImpedanceTarget`: layer, layer_index,
    target_ohm, tolerance_pct, differential), sets the rule width to the **exact**
    impedance-derived width instead of taking the widest requirement, and restricts
    `RouteRule.layers` to the target signal layer. Multiple targets on one net keep the
    wider requirement and add a conflict note; plane-layer targets remain reference-only
    (no restriction, no impedance validation). Conflicts with power width/overrides are
    reported in `notes`.
  - **Router layer restriction**: the router now honours `RouteRule.layers` via a per-job
    `allowed_layers` mask; A* layer transitions, pad terminal nodes and goal nodes respect
    it. A net with no pad on an allowed signal layer is reported unrouted with
    "no pad on an allowed routing layer (impedance target layer restriction)".
  - **Electrical validation**: new `impedance` check verifies every track of an
    impedance-controlled net is on the target layer and computes Z0 from its actual width
    with `track_impedance_ohm` (stackup dielectric; warns when synthesized stackup values
    were assumed); tests target ± tolerance. New `power_width` check compares narrowest
    track width for power nets against the recorded IPC-2221 `power_width_mm`. New
    `via_limits` check enforces optional per-net `max_vias` / `max_layer_transitions`
    (Phase 1 counts through vias). Differential impedance targets emit a validation warning
    and remain unvalidated (coupled model not implemented).
  - **Neck-down protection**: `RouteRules::is_neck_down_protected` protects nets with an
    impedance target, a power `current_a`, or diff-pair membership. `spcb plan`/`optimize`
    neck-down rescue skips them with a warning, the global `max_width_mm` cap (including
    `--neck-down-all` and optimizer cap candidates) skips them in the router, and the
    `neck_down` validation check now fails when a protected net is thinned below its
    required width (generic nets keep informational behavior).
  - `RouteRule` fields added with serde defaults: `power_width_mm`, `impedance`,
    `max_vias`, `max_layer_transitions`; `RuleOverride` accepts `max_vias` /
    `max_layer_transitions` (JSON rule tables without them still load).
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-cli/src/main.rs`, `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `examples/requirements.example.json`,
  `README.md`, `log.md`.
- **Reason:** Impedance requirements previously only derived a width (with widest-wins and
  all-layer routing), overrides could silently contradict power/impedance, and neck-down
  could thin electrically constrained nets while `neck_down` still validated as OK.
- **Root Cause:** `RouteRule.layers` was ignored by the router; impedance width was merged
  as a lower bound (`max`); validation had no impedance/power/via-limit checks; neck-down
  cap/rescue had no electrical protection.
- **Validation:**
  - `cargo test`: **47 tests pass** (40 existing + 7 new: impedance layer/Z0 validation,
    power override width check, protected neck-down failure, via limits, router impedance
    layer routing, unrouted layer-restricted net reason, protected power net cap skip).
  - Golden regression: 2-layer `interf_u` full-width seed 2 single attempt still produces
    106/110, 339 tracks, 146 vias with byte-identical track/via arrays; wall 17.6 s.
  - 4-layer impedance test routes 50 ohm `In1.Cu` target only on `In1.Cu` with no vias and
    passes the new impedance check; a target layer without pads reports unrouted reason.
- **Remaining / next phases:** differential coupled routing and differential impedance
  model, delay-aware layer/via length matching, reference-plane/return-via checks,
  crosstalk parallel-run checks, IR drop / via current capacity, and real board
  `requirements.json` impedance/diff-pair constraints (stackup dielectric values needed).

## 2026-12-27 — Electrical Phase 2: diff-pair symmetry, delay-aware length, reference plane / return via

- **Summary:**
  - `LengthGroup` gained optional `max_skew_ps` (serde default). Core adds
    `track_delay_ps_per_mm` (microstrip effective Er using width/height for outer layers,
    stripline Er for inner layers; 3.33564*sqrt(Er_eff) ps/mm) and `via_delay_ps`
    (thickness-weighted stackup Er, fallback Er=4.5, times board thickness).
  - New validation check `diff_pairs`: each pair must have routed tracks for both nets,
    identical layer sets, equal through-via counts, and length skew <= `max_skew_mm`
    when configured. Missing `max_skew_mm` remains allowed; differential impedance is
    still warned as report-only.
  - New validation check `length_delays`: for groups with `max_skew_ps`, computes each
    net's delay from effective tracks (layer/width-dependent ps/mm) plus through-via delay
    and fails when the delay skew exceeds the limit; warns when stackup Er was synthesized.
  - New validation check `reference_planes`: for impedance-controlled nets, each used
    signal layer must have an adjacent copper layer designated as a plane
    (`rules.plane_layers`); vias on impedance nets require a different-net via of a
    plane-zone net within 2.0 mm (skipped with warning if no plane-zone net is known or
    no plane layers are designated). Checks stackup-level adjacency/proximity, not plane
    split geometry.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-validate/src/lib.rs`, `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `examples/requirements.example.json`,
  `README.md`, `log.md`.
- **Reason:** Phase 1 covered single-ended impedance/neck-down/via limits; Phase 2 adds
  the next signal-integrity gaps visible in the code: diff-pair symmetry/skew was not
  checked, length matching ignored layer/via propagation delay, and plane reference /
  return-via presence was not validated.
- **Root Cause:** Validation only checked geometric `length_groups`; `diff_pairs` were
  only a routing mode; plane layers were excluded from routing but never checked as
  references for impedance nets; return/stitching vias were not inspected.
- **Validation:**
  - `cargo test`: **50 tests pass** (47 + 3 new validation tests covering diff-pair
    layer/via/skew mismatches, delay-ps skew pass/fail, and plane adjacency + return-via
    pass/fail).
  - Existing 2-layer full-width golden benchmark remains 106/110 with identical tracks/vias;
    no routing behavior changed for nets without the new constraints.
- **Remaining:** crosstalk parallel-run checks, IR drop / via current capacity,
  plane-split geometry checks, 45-degree/impedance-aware meander tuning, differential
  coupled routing and differential impedance model, and real-board stackup-backed
  requirements.

## 2026-12-27 — Electrical Phase 3: crosstalk parallel-run + power IR drop / via current

- **Summary:**
  - Added `CrosstalkRequirement` (`net`, `max_parallel_mm`, optional `spacing_mm`,
    optional `aggressor_nets`) to `Requirements`, `RouteRules.crosstalk`, skills and the
    example requirements JSON. Validation check `crosstalk` sums parallel-run overlap
    lengths per victim/aggressor pair for nearly parallel segments (within ~5 degrees)
    whose edge gap is <= `spacing_mm` (default 3W edge gap = 2.0 x victim width) and fails
    when the accumulated run exceeds `max_parallel_mm`. Invalid specs are noted/skipped.
  - Power requirements gained optional `max_voltage_drop_mv`. `RouteRule` records
    `power_copper_oz`, `power_temp_rise_c`, `power_external`, `max_voltage_drop_mv`
    (serde defaults keep old rule tables readable). Core helpers added:
    `COPPER_RESISTIVITY_OHM_M`, `VIA_PLATING_THICKNESS_M`, `via_current_capacity_a`
    (IPC-2221-style barrel area at 25 um plating), `track_resistance_ohm`,
    `via_resistance_ohm`.
  - New validation check `power_integrity`: for each power net with routed copper,
    computes conservative total track + via DC resistance; if `max_voltage_drop_mv` is set
    checks `I * R` against the budget; for nets with vias checks aggregate via current
    capacity at the configured temperature rise. Values are engineering estimates (20 C
    copper resistivity, 25 um via plating, layer copper thickness).
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/src/config.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `crates/spcb-route/tests/route_basic.rs`,
  `examples/requirements.example.json`, `README.md`, `log.md`.
- **Reason:** Phase 2 left crosstalk parallel-run checking and power delivery loss
  (IR drop / via ampacity) unverified; both directly affect signal/power integrity.
- **Root Cause:** No crosstalk model/check existed and power requirements only sized trace
  width (no resistance/drop or via capacity validation).
- **Validation:**
  - `cargo test`: **52 tests pass** (50 + 2 new validation tests: crosstalk parallel-run
    fail/pass with default 3W and explicit spacing; power IR-drop fail/pass and via
    aggregate-capacity fail/pass).
  - Routing behavior unchanged; existing golden route outputs remain unaffected.
- **Remaining:** plane-split geometry checks, 45-degree/impedance-aware meander tuning,
  coupled differential routing/differential impedance model, and real-board stackup-backed
  requirements.

## 2026-12-27 — Reference-plane copper coverage (split/void) check

- **Summary:** Extended the `reference_planes` validation check beyond stackup adjacency:
  for high-speed nets (impedance targets and diff-pair members), every track segment is
  sampled every 0.5 mm along its centerline; at least one adjacent plane layer must have
  copper covering every sample. Coverage uses zone polygons on that plane layer (union of
  non-keepout zones; keepout zones are voids; a plane layer with no zone geometry is
  treated as a solid plane). Any uncovered sample reports `crosses void/split on reference
  plane layer(s) ... (N of M samples uncovered)` once per net/layer. The return-via
  proximity check now also covers diff-pair member nets.
- **Files Changed:** `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `README.md`, `log.md`.
- **Reason:** Plane layers were checked only for adjacency; a track crossing a plane
  split/void or zone keepout still lost its return path and passed validation.
- **Root Cause:** `reference_planes` looked only at stackup order and via proximity, not at
  the plane copper geometry (`Board.zones` polygons/keepouts).
- **Validation:** `cargo test`: 52 tests pass; the existing reference-plane test now also
  shrinks the plane zone to half the board and asserts the RF track crossing the gap fails
  with `crosses void/split`. Golden routing outputs unchanged.

## 2026-12-27 — 45-degree chamfered length-tuning meanders

- **Summary:** `add_meander` now inserts a 45-degree chamfered octilinear bump instead
  of a 90-degree rectangular bump: vertical legs, one-cell 45-degree shoulders, ridge,
  mirrored shoulders and legs (2-cell base). Required height is computed from the actual
  added length `(2*h - (4 - 2*sqrt(2))) * grid`, feasibility also checks the chamfer
  corner cells, and the returned added length is measured from the inserted point chain
  (exact, not the nominal formula) so `tune_length_groups` stays consistent. This reduces
  impedance discontinuities/reflections at meander corners for delay-matched nets.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Reason:** Rectangular 90-degree meander corners are an impedance discontinuity and
  reflection source on tuned high-speed/diff-pair nets.
- **Root Cause:** `add_meander` built only axis-aligned rectangular corners and returned
  nominal `2*h*grid` added length.
- **Validation:** `cargo test`: all 52 tests pass, including
  `length_group_meander_tunes_skew_cleanly` and `diff_pair_follower_hugs_partner_and_tunes_skew`
  (skew bounds, planned clearance audit and validation still pass). Golden benchmarks
  without length groups are unchanged.

## 2026-12-27 — Approximate differential impedance model in compile + validation

- **Summary:** Added public `microstrip_differential_z0`, `stripline_differential_z0`
  and `differential_impedance_ohm` (edge-coupled approximations:
  microstrip `2*Z0*(1 - 0.48*exp(-0.96*s/h))`,
  stripline `2*Z0*(1 - 0.347*exp(-2.9*s/b))`).
  Impedance compile for `differential: true` now solves trace width for the target
  differential impedance using `gap_mm` (or the matching `diff_pairs` spec gap, raised to
  netclass clearance) instead of solving a single-ended reference width; notes state the
  approximate model and that simultaneous coupled routing is not implemented. Validation
  `impedance` now checks differential targets (`Zdiff` vs target ± tolerance, stackup
  synthesized warning, P/N width mismatch), instead of only warning that differential
  validation is unavailable; nets with differential impedance but no `diff_pairs` spec get
  a warning and are not validated.
- **Files Changed:** `crates/spcb-core/src/rules.rs`,
  `crates/spcb-validate/src/lib.rs`, `crates/spcb-validate/tests/validate_basic.rs`,
  `README.md`, `log.md`.
- **Reason:** Differential impedance targets previously computed a single-ended width and
  emitted only a warning; paired nets had no differential Z0 check.
- **Root Cause:** Compile used `microstrip_z0`/`stripline_z0` unconditionally for all
  impedance requirements and validation skipped `differential: true` targets.
- **Validation:** `cargo test`: **53 tests pass** (new test compiles a 100 ohm differential
  pair on F.Cu, passes validation with the designed width/gap, then shrinks the pair gap to
  0.05 mm and asserts the impedance check fails with a Zdiff error). Golden benchmarks
  without differential impedance constraints are unchanged.
- **Remaining:** simultaneous coupled differential A* routing, true field-solver-grade
  differential impedance model, and real-board stackup-backed requirements.

## 2026-12-27 — Delay-aware length tuning with meanders

- **Summary:** `tune_length_groups` now tunes `LengthGroup.max_skew_ps` in addition to
  geometric `max_skew_mm`: added `net_route_delay_ps` (track segments via
  `track_delay_ps_per_mm` + through-via delay via `via_delay_ps`). For each group with
  `max_skew_ps`, up to two passes compute per-net delays, find faster nets below
  `max_delay - max_skew_ps`, estimate needed meander length from the net's average ps/mm,
  insert a 45-degree chamfered meander, then measure actual delay/geometric length after
  the bump and roll back unless delay increased without overshooting the slowest net by
  more than `max_skew_ps` and geometric `max_length_mm`/`max_skew_mm` limits still hold.
  Notes `length tuning: added ... meander ... (delay tuning)`.
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** Phase 2 added `max_skew_ps` validation only; the router tuned geometric
  lengths but did not correct electrical delay differences from layer Er and via delays.
- **Root Cause:** `tune_length_groups` only computed geometric lengths and ignored stackup
  propagation delay and via delay.
- **Validation:** `cargo test`: **54 tests pass** (new
  `length_delay_group_is_tuned_with_meander`: A forced on outer F.Cu microstrip, B on
  inner In1.Cu stripline with equal geometric length; router inserts a meander to equalize
  delay within 5 ps and validation `length_delays` passes, clearance audit clean). Golden
  benchmarks without length groups unchanged.

## 2026-12-27 — Coupled diff-pair via preference (follower symmetry)

- **Summary:** Extended diff-pair follower obstacle data with `preferred_via` cells:
  for each partner (P) via, free cells on a ring at the grid-snapped pair via centre
  spacing (`gap + via_radius + partner_via_radius + guard`) are marked. A* applies a
  via-cost discount (`prefer_via_factor = 0.25`) for follower via transitions on those
  cells (free PTH transitions unchanged), so N places layer changes beside P's vias.
  `Obstacles`/`AStarParams` gained `preferred_via`/`has_preferred_via` with serde-internal
  invariant checks; non-diff-pair nets keep `None` and unchanged behavior.
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** Follow-the-leader N routing followed P's tracks but had no guidance near
  P's vias, risking asymmetric layer transitions/mode conversion and via-count mismatch.
- **Root Cause:** `build_obstacles` computed preferred track cells only, and A* via cost
  had no partner-via preference.
- **Validation:** `cargo test`: **55 tests pass** (new
  `diff_pair_follower_places_symmetric_vias_near_partner_vias`: 4-layer board with an
  F.Cu cutout forces both pair members to change layers; P/N via counts match, each P via
  has an N via within 1.2 mm, planned clearance audit clean and validation `diff_pairs`
  passes). Existing diff-pair tests and golden non-diff-pair benchmarks unchanged.

## 2026-12-27 — Diff-pair delay-skew option + microstrip thickness correction

- **Summary:**
  - `DiffPairSpec` / `ResolvedDiffPair` gained optional `max_skew_ps`: compile adds an
    automatic `diffpair-delay:<name>` length group with `max_skew_ps` when no delay group
    for the pair exists, so router delay-aware meander tuning and validation
    `length_delays` enforce electrical-delay matching for diff pairs as well as geometric
    `max_skew_mm`. Notes report the auto delay group; example JSON updated.
  - `microstrip_z0` now applies the Hammerstad-Jensen finite copper thickness correction
    to the effective width (`microstrip_u_eff`, replacing the placeholder `*0.0`), and
    `track_delay_ps_per_mm` uses the same thickness-corrected effective width for outer
    layers' effective Er. This makes impedance-solved widths and delay estimates account
    for copper thickness (e.g., 35 um vs 70 um).
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `examples/requirements.example.json`,
  `README.md`, `log.md`.
- **Reason:** Diff pairs could only request geometric `max_skew_mm` (ignoring layer/via
  delay), and the microstrip impedance model silently ignored copper thickness.
- **Root Cause:** `DiffPairSpec` lacked a delay-skew field and `microstrip_z0` multiplied
  the thickness correction by `0.0`.
- **Validation:** `cargo test`: **56 tests pass** (new core test
  `microstrip_thickness_correction_is_active` confirms thicker copper lowers Z0 and
  narrows the 50 ohm solved width; existing diff-pair test now asserts the auto delay
  group `diffpair-delay:A` is created and validation passes; impedance/delay tests still
  pass with the thickness-aware model).

## 2026-12-27 — Diff-pair geometry validation: minimum gap + partner-via proximity

- **Summary:** Extended `diff_pairs` validation check with two routed-geometry checks:
  - **Minimum P/N edge gap**: computes the minimum copper edge-to-edge distance between
    P and N track segments on shared layers (`seg_seg_distance - (wP+wN)/2`) for every
    configured pair; fails when it is below `pair.gap_mm` (beyond 1e-6 tolerance).
  - **Partner-via proximity**: when P/N via counts match and are non-zero, every P via
    must have an N via within 2.0 mm; reports the worst partner-via distance otherwise.
  Both complement the existing `preferred_via` routing preference and via-count check.
- **Files Changed:** `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `README.md`, `log.md`.
- **Reason:** Diff-pair validation checked symmetry/skew but not whether routed copper
  maintained the required pair gap or whether layer-transition vias stayed coupled.
- **Root Cause:** `diff_pairs` never inspected P/N segment geometry or via locations
  beyond counting vias.
- **Validation:** `cargo test`: **56 tests pass**; the existing diff-pair validation test
  now also asserts a too-close P/N pair fails with `minimum P/N edge gap` and equal-count
  but far-apart vias fail with `partner via too far`. Golden routing unchanged.

## 2026-12-27 — Diff-pair coupling continuity limit (`max_uncoupled_mm`)

- **Summary:** `DiffPairSpec` / `ResolvedDiffPair` gained optional `max_uncoupled_mm`.
  `diff_pairs` validation computes, for both P and N, total routed length versus length
  covered by a nearly-parallel (within ~5 degrees) partner segment on the same layer with
  edge gap <= `pair.gap_mm + plan.grid_mm` (allows follower grid snapping); reports
  `uncoupled length P ... mm / N ... mm > max ... mm` when either exceeds the limit.
  Example requirements JSON updated; logs/README updated.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `examples/requirements.example.json`,
  `README.md`, `log.md`.
- **Reason:** Long uncoupled regions degrade differential coupling/impedance and increase
  mode conversion; existing checks only covered gap minimum, symmetry and skew.
- **Root Cause:** No validation metric described how much of the pair actually runs as a
  coupled pair.
- **Validation:** `cargo test`: **56 tests pass** (diff-pair validation test now also
  asserts far-apart tracks fail with `uncoupled length` and tightly parallel tracks pass;
  existing pair literals updated with `max_uncoupled_mm: None`). Golden non-diff-pair
  routing unchanged.

## 2026-12-27 — Diff-pair follower partner-distance coupling penalty

- **Summary:** For a diff-pair follower with a routed partner, `build_obstacles` now also
  computes a layer-major distance field from the partner's `used_nodes` centerline via a
  bounded multi-source BFS (radius `MAX_PARTNER_DIST_CELLS = 16`). A* adds
  `coupling_penalty * max(0, dist_cells - ideal_cells)` (0.35 per cell beyond the ideal
  grid-snapped pair spacing) for follower moves on layers where the partner runs, keeping
  N near P even when obstacles would otherwise let it wander far; non-partner layers and
  non-diff nets skip the penalty (`None`). Existing preferred-cell discount, via preference
  and symmetric `max_uncoupled_mm` validation remain.
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** Follower routing only rewarded exact preferred-band cells; once outside the
  band it could wander far from P, creating long uncoupled runs and mode conversion.
- **Root Cause:** A* had no cost term penalising distance from the partner centerline.
- **Validation:** `cargo test`: **56 tests pass**; existing diff-pair follower test now
  also sets `max_uncoupled_mm: Some(3.0)` and asserts validation `diff_pairs` passes
  (routed uncoupled length ~1.7-2.0 mm on a ~26 mm pair); golden 2-layer full-width
  benchmark remains 106/110 with byte-identical tracks/vias, attempt 16.52 s
  (within noise of prior 16.2-16.9 s).

## 2026-12-27 — Requirement-level stackup dielectric overrides

- **Summary:** `ImpedanceRequirement` and compiled `ImpedanceTarget` gained optional
  `dielectric_height_mm` (microstrip h / stripline b), `dielectric_er`, and
  `copper_thickness_mm` overrides so impedance/delay can be computed for boards whose
  `.kicad_pcb` stackup metadata is missing (e.g., current `drone_toy_tx`). Core adds
  `track_impedance_ohm_with`, `differential_impedance_ohm_with`,
  `track_delay_ps_per_mm_with` (base functions call with `None`); providing valid height
  and Er marks the requirement as not synthesized so validation suppresses the
  assumed-stackup warning. Compile uses the overrides for width/width-diff solving and
  records them in rules/notes; validation impedance and `length_delays` use per-net
  overrides for tracks on the target layer; router delay-aware meander tuning
  (`net_route_delay_ps`) also respects per-job impedance overrides. Example JSON updated.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `examples/requirements.example.json`,
  `README.md`, `log.md`.
- **Reason:** Real boards often lack KiCad stackup dielectric metadata; previously the
  engine silently assumed h=0.2 mm / Er=4.5, limiting real-world impedance validation.
- **Root Cause:** Dielectric parameters came only from `Board.stackup` with synthesized
  fallbacks; requirements had no way to supply verified stackup numbers.
- **Validation:** `cargo test`: **57 tests pass** (new
  `impedance_stackup_overrides_replace_synthesized_defaults`: 50 ohm F.Cu width changes
  with h=0.1/Er=4.0/t=0.035 overrides vs default, rules record overrides, validation
  `impedance` passes and the assumed-stackup warning is gone). Existing tests updated
  for the new optional fields; golden non-impedance routing unchanged.

## 2026-12-27 — Routing-time crosstalk penalty for victim nets

- **Summary:** Router now acts on `Rules.crosstalk`, not only post-route validation.
  `Ctx` carries the crosstalk specs; `build_obstacles` for a victim net builds a
  layer-major `crosstalk_mask` marking grid cells inside the spacing band
  (`spacing_mm` or default 2x victim width, plus victim half-width, aggressor track
  half-width and grid guard) around board aggressor tracks and other routed aggressor
  tracks (`aggressor_nets` filter supported). A* adds `crosstalk_penalty = 0.6` per cell
  inside the mask (soft penalty, not a hard blockage), so the victim separates from or
  crosses aggressors instead of running parallel inside the band. Non-victim nets carry
  `None` and unchanged behavior.
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** Crosstalk was only detected after routing; the router could still put a
  victim net parallel inside the aggressor band and then fail validation.
- **Root Cause:** `RouteRules.crosstalk` was read only by `validate_plan`, not by obstacle
  construction/A* cost.
- **Validation:** `cargo test`: **58 tests pass** (new
  `crosstalk_victim_routing_avoids_aggressor_parallel_band`: aggressor B routed first at
  higher priority, victim A with 2.5 mm spacing band / 10 mm max parallel detours and
  validation `crosstalk` passes; without routing penalty the straight 26 mm parallel path
  would fail). Golden 2-layer full-width benchmark remains 106/110 byte-identical,
  attempt 16.70 s (within noise).

## 2026-12-27 — Field feedback batch: netclass patterns, neighbour clearance, diff-pair opt-out, layer overrides, CLI/netlist fixes

- **Summary:**
  - **`.kicad_pro` netclass patterns/assignments**: `project.rs` parses
    `net_settings.netclass_patterns` and `netclass_assignments`; new `glob_match` (`*`,
    `?`, `[...]` ranges/negation, KiCad-style) and `apply_netclass_patterns` resolve
    explicit assignments first, then first matching pattern; `board.rs` applies them to
    parsed nets. Verified on the AR1400X sample: `VBAT_RAW` resolves to `Battery`
    (0.8 mm / 0.15 mm), `USB_DP_C`/`USB_DM` to `USB` (0.2 / 0.15), instead of all
    `Default`.
  - **Neighbour-netclass clearance**: router static obstacles (pads, tracks, vias) and
    dynamic route masks now inflate foreign copper using
    `max(active clearance, foreign net clearance)`; route-mask cache signature includes
    the resulting inflation. `check_planned_clearance` uses the same max of both nets'
    netclasses for track/via vs board/planned copper. New validation test proves a
    0.12/0.15 mm mixed-class pair at 0.13 mm gap is flagged.
  - **Diff-pair opt-out**: `Requirements.auto_diff_pairs: Option<bool>` (None/true =
    auto-detect) and `exclude_diff_pairs: Vec<String>` (pair base or net names); skill
    packs support/merge both. Auto-detection disabled prints a note; new route test
    verifies `XTAL_P`/`XTAL_N` can be excluded while default still auto-detects.
  - **Per-net layer overrides**: `RuleOverride.layers` accepts named signal layers;
    compile converts to stack indices (warns on unknown/plane layers), records
    `override:layers=...`, and routes only those layers (impedance target layer still wins
    with a conflict note). Route test confirms `B.Cu`-only net routes on layer 1.
  - **CLI behaviour**: `spcb plan` `--stage` is now optional; boards with existing
    tracks/vias default to `route` (no implicit placement moves) and note it, while
    unrouted boards still default to `all`. `spcb optimize` gained `--no-skip-existing`
    (MCP parity) with a note when existing copper is skipped. Router
    `no nets require routing` error now suggests `no_skip_existing=true` on routed boards.
    `spcb rules` no longer forces `skip_zone_nets=true`; requirements/project value is
    preserved unless the CLI flag is given (note text fixed). `spcb apply --verify` emits
    a compact `apply verify: ... DRC ... OK/FAILED` summary on stderr even on success.
  - **Rescue via dedup**: `dedup_plan_vias` removes identical same-net/location/size/layer
    planned vias after fine-retry / neck-down rescue merges.
  - **Netlist benign diffs**: `compare_netlist` ignores schematic `unconnected-*` nets
    and PCB-only pins/nets belonging to mounting-hole/board-only footprints as notes
    rather than failing `ok`. Custom/unsupported pad shapes are excluded from
    adjacent-pad gap feasibility with an explicit approximation warning (no more
    `0.000 mm` USB-C false positives).
- **Files Changed:** `crates/spcb-kicad/src/project.rs`,
  `crates/spcb-kicad/src/board.rs`, `crates/spcb-kicad/src/config.rs`,
  `crates/spcb-kicad/src/netlist.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** Multiple field reports (AR1400X/AF1400X) showed post-apply DRC clearance
  failures from ignored netclass patterns / neighbour clearances, crystal `_P/_N`
  false-positive diff-pair failures, no layer restriction, misleading feasibility
  warnings and routed-board CLI traps.
- **Root Cause:** `project.rs` read only legacy `classes[].nets`, ignoring KiCad 6+
  `netclass_patterns`; router/validator used only the active net's clearance; diff-pair
  auto-detection had no opt-out; `RuleOverride` lacked layers; `cmd_rules` hardcoded
  `skip_zone_nets=true`; plan stage defaulted to `all` even on routed boards; netlist
  compare had no benign NC/mounting-hole handling.
- **Validation:** `cargo test --release`: **62 tests pass** (new tests for glob/netclass
  pattern assignment, neighbour-clearance validation, `override.layers` + auto-diff opt-out).
  AR1400X board `spcb rules`: netclass sources now `Battery`/`USB`/`Default` as above;
  feasibility warnings reduced to 1 custom-pad approximation note. 2-layer `interf_u`
  benchmark `p0check` now correctly applies the project's Power pattern to GND/VCC and
  routes **108/110** (previously 106/110 with the pattern ignored wrongly) in 15.9 s wall.
  Note: the synthetic debug target directory was corrupted by a rustc crash during
  testing, so validation used a fresh release target directory (`target/perf2`).

## 2026-12-27 — Incremental net-selective routing, saved zone fill islands, docs/examples

- **Summary:**
  - **Incremental / net-targeted routing**: `RouteOptions.include_nets` / `exclude_nets`
    (exact names or KiCad glob patterns via shared `spcb_core::glob_match`); CLI
    `spcb plan` / `spcb optimize` gained `--include-nets` / `--exclude-nets` and MCP
    `spcb_plan` / `spcb_optimize` expose the same arguments. When `include_nets` is
    non-empty only matching nets are routed and they are re-routed even with
    `skip_existing` (existing copper replaced in the plan by apply), while all other
    existing copper is preserved. Added `RouteStats.nets_skipped_filter`, filter summary
    in plan warnings, clearer no-match error hints, and optimize summary filter fields.
  - **Plan/apply/validation consistency**: `merge_plan_copper` and
    `check_planned_clearance` now treat existing board copper of nets present in the plan
    as replaced (ignored as foreign obstacles), matching the apply script; incremental
    plans are validated against exactly the copper apply would produce.
  - **Saved zone fill geometry**: parser reads `(filled_polygon (layer ...) (pts ...))`
    into `Zone.filled: Vec<ZoneFill>` (per-island polygon + layer). Connectivity models
    fill islands as copper nodes (pads/tracks/vias touching islands connect, islands on
    the same layer connect when overlapping), detecting unfilled/split islands instead of
    trusting the zone outline; outline-only boards keep the legacy pour assumption.
    `reference_planes` checks actual fill polygons when present (split planes with full
    outline now fail), falling back to the outline otherwise.
  - **Via dedup guard**: router deduplicates identical same-net planned vias at finalize
    (in addition to CLI rescue merge dedup), preventing self-conflicting via hole errors.
  - **Rescue pass selection fix**: fine-grid retry and neck-down rescue now override
    `include_nets` with the still-unrouted nets of the current plan (and set
    `skip_existing=true`), so a prior `--include-nets` selection no longer makes rescue
    re-route already-routed selected nets against the kept plan copper and emit duplicate
    same-net vias near the finer grid (the field feedback's
    `hole: planned via ... conflicts with planned via hole` failure).
  - **Docs/examples**: expanded `examples/requirements.example.json` (VBUS power, override
    via size/layers, exclude_diff_pairs XTAL, auto_diff_pairs, delay skew); README covers
    incremental commands, dense-board parameter sweeps (`--grids 0.10,0.12,0.14`,
    `--seeds`, `--neck-caps`, `--rescue`, `--via-costs`), zone fill semantics and updated
    test count.
- **Files Changed:** `crates/spcb-core/src/glob.rs` (new), `crates/spcb-core/src/lib.rs`,
  `crates/spcb-core/src/model.rs`, `crates/spcb-kicad/src/board.rs`,
  `crates/spcb-kicad/src/project.rs`, `crates/spcb-route/src/router.rs`,
  `crates/spcb-validate/src/lib.rs`, `crates/spcb-cli/src/main.rs`,
  `crates/spcb-cli/src/mcp.rs`, `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `crates/spcb-kicad/tests/compat.rs`,
  `examples/requirements.example.json`, `README.md`, `log.md`.
- **Reason:** Field feedback feature requests: incremental optimization of already-routed
  boards with net-targeted rip-up/re-route and reviewable patch plans; zone/split-plane
  connectivity reliability; fine-retry self-conflicting via hole errors; dense-board
  parameter sweep guidance and example requirements schema.
- **Root Cause:** Router had no per-net selection filter (only skip-existing/all-reroute);
  validation merged plans additively while apply replaced planned-net copper; zone fills
  were never parsed so connectivity/reference-plane checks only saw zone outlines.
- **Validation:** `cargo test --release`: **65 tests pass** (new: `include_nets` re-route +
  preserve others + exclude glob + no-match hint; `merge_plan_copper` replacement semantics;
  zone fill island connectivity; synthetic parser fixture now includes two `filled_polygon`
  islands; reference-plane fill-void assertion added). Real AR1400X board dump verified
  4 zones / 15 fill islands parsed (GND layers 0/1/3, +3V3 layer 2); `spcb verify` on the
  untouched AR1400X board reports all 74/74 multi-pad nets connected with zone fills checked.
  Incremental AR1400X `spcb plan --include-nets "VBAT*"` routed 4/4 nets (18 tracks, 9 vias,
  grid 0.14 mm, 64/70 filtered) in 4.6 s wall and validated OK with `exclude_diff_pairs`
  (XTAL); without the exclusion the existing XTAL pair still reports partner-via distance.
  `--include-nets "VBAT*,USB*"` routed 9/10 selected nets in 5.9 s (USB_DP unrouted at
  0.14 mm grid). After the rescue selection fix, AR1400X
  `spcb plan --include-nets "USB*" --fine-retry --grid auto (0.18 mm)` routes **6/6 USB
  nets, 0 unrouted, validation OK** in 4.5 s: fine-grid retry (0.090 mm) rescued 2 nets
  (including USB_DP) with no same-net via hole conflicts (previously reproduced duplicate
  USB_DM planned vias 0.07 mm apart). Full AR1400X re-route still completes 56/74 with QFN-adjacent clearance
  findings when wide power-net rules cannot fit 0.4 mm pitch (existing board relies on
  narrower pad-exit copper) — per-pin neck-down routing remains open.

## 2026-12-27 — Fine-pitch pad-entry neck-down + re-route copper replacement semantics

- **Summary:**
  - **Pad-entry neck-down (`Track.pad_entry`, per-pin width):** `Track` gained an optional
    `pad_entry` flag (JSON omitted when false, serde default false). After routing, short
    pad-exit/entry segments that cannot carry the full netclass width at fine-pitch pads are
    split into `pad_entry` stub tracks narrowed to the largest width that clears foreign
    board copper/holes/edges/keepouts (floor 0.01 mm, never below the board minimum track
    width). Stubs are still clearance-checked segment by segment. Validation accepts
    `pad_entry` tracks down to the board minimum track width (instead of netclass width),
    `power_width` checks non-stub trunk routing, and the `neck_down` protected-net check
    and optimize `neck_nets`/`width_loss` scoring exclude intentional pad-entry stubs.
  - **Pad-escape anchors in A*:** pads with no full-width passable grid cell (e.g. 0.4 mm
    QFN power pin with 0.5 mm rule) now search up to 2 mm in distinct 45-degree directions
    for a full-width free grid cell reachable by a straight narrowed stub that clears board
    copper and does not cross router-owned cells; up to 4 anchor nodes become pad terminals
    and the chosen endpoint emits a `pad_entry` stub track connecting the pad centre to the
    anchor. Only the actually chosen anchor is added to the routing tree (prevents phantom
    tree nodes); multiple unconnected candidate anchors are never treated as copper.
  - **Re-route copper replacement (`RoutePlan.replaced_nets`):** new plan field listing all
    nets selected for routing. Router ignores existing board tracks/vias of `replaced_nets`
    as fixed obstacles (so full `--no-skip-existing` re-route is not blocked by the board's
    old routing; sibling selected nets may reuse the freed channels), while old copper of
    unselected nets remains a fixed obstacle for incremental plans. Validation
    (`merge_plan_copper`, `check_planned_clearance`) and `scripts/apply_plan.py` remove old
    copper of `replaced_nets` ∪ planned track/via nets, even when a selected net ended up
    unrouted, so validation matches apply exactly. Backward compatible: plans without
    `replaced_nets` keep the old track/via-net behavior.
  - **Rescue board state:** new `board_with_kept_plan` builds the base for fine-grid retry,
    neck-down rescue and optimize rescue by removing replaced-net old copper before adding
    kept plan tracks/vias (previously original board copper of re-routed nets remained in
    the rescue base and blocked rescued nets).
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-route/src/router.rs`,
  `crates/spcb-validate/src/lib.rs`, `crates/spcb-cli/src/main.rs`,
  `scripts/apply_plan.py`, `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `README.md`, `log.md`.
- **Reason:** Field feedback: full re-route on the dense 4-layer AR1400X failed with
  clearance errors at 0.4 mm-pitch QFN pads (wide power/clock rules could not physically
  touch pads) and only 56-63/74 nets routed; existing board copper was kept as fixed
  obstacles during re-route and rescue passes, blocking new routes and the board's own
  selected nets.
- **Root Cause:** The router had a single netclass width per net with pad-centre endpoints
  but no per-pin neck-down; full re-route treated every original track/via as a fixed
  obstacle and validation/apply replaced only nets present in plan tracks/vias; rescue
  bases still contained stale original copper.
- **Validation:** `cargo test --release`: **69 tests pass** (new: fine-pitch pad exit gets
  narrower `pad_entry` stub with clearance/connectivity validation OK; full re-route
  ignores stale old copper of replaced nets; `replaced_nets` removes old copper of an
  unrouted selected net in clearance/merge; `pad_entry` stub exempt from `power_width`
  while trunk is checked). AR1400X (real board, requirements `exclude_diff_pairs` XTAL):
  full re-route `--stage route --no-skip-existing --grid auto (0.14 mm) --route-passes 30
  --attempts 1 --seed 1` now routes **71/74 nets in 34.3 s**, `clearance_and_width` OK,
  `pad_entry` stubs emitted (3 escape + 3 post-split; 6 tracks), only the 3 unrouted nets
  fail connectivity/unrouted (`+3V3` U1.46, `BUZZER` R26.1, `NRF_IRQ` U1.22), vs 56/74 and
  265 clearance findings before. With `--auto-neck-down --fine-retry`: **72/74** in 78 s
  (fine-grid retry rescued 1). Incremental `--include-nets "VBAT*"` 4/4 and
  `--include-nets "USB*" --fine-retry` 6/6 still validate OK; `VIN_BB` incremental routes
  with two `pad_entry` stubs and validates OK. p0check 2-layer benchmark: 108/110, 300
  tracks, 123 vias, 14.97 s, zero pad-entry stubs (unchanged behavior). Note: cargo/rustc
  intermittently failed with metadata-stub / LLVM OOM under low free commit (llama-server
  ~28 GB); validation builds used `CARGO_INCREMENTAL=0 -j 1` on `target/perf3`.

## 2026-12-28 — Exact KiCad custom pad geometry (primitives) in parser/router/validator

- **Summary:**
  - **Pad geometry variants:** `PadGeometry` gained `Polygon { points, stroke }` (filled
    custom polygon with optional half-stroke inflation) and `Custom { shapes }` (copper
    union). Implemented `bbox`, `distance_point`, new `distance_segment`,
    `distance_to` (copper-to-copper gap), `polygon` (convex-hull fallback for legacy
    callers), `translate` and `rotate_around` (recursive; placement/validation now use
    these so custom pads move and rotate correctly with footprints).
  - **Parser (`spcb-kicad`):** `(pad ... custom ...)` is built from its `(options (anchor
    circle|rect))` anchor shape (pad `size`) plus `(primitives ...)` children:
    `gr_poly` (filled polygon or stroked outline capsules), `gr_line` (capsule),
    `gr_circle` (disk with stroke), `gr_rect` (rounded rect or stroked frame),
    `gr_arc` (arc polyline capsules). Primitive coordinates are pad-local and transformed
    by `rotate_ccw(p, pad_abs_rotation) + pad_center`, verified against KiCad 10.0.9
    `pcbnew.PAD.GetEffectivePolygon` (270° pad: local x 1.0..1.8, y -0.1..0.1 ->
    world-relative x -0.1..0.1, y 1.0..1.8). Unsupported primitives are listed in a
    warning; pads with no interpretable primitives still fall back to bounding rectangle
    with the existing approximation warning (no longer applied to parsed custom pads).
  - **Router/validator/feasibility:** `mark_pad` already uses `distance_point`, which now
    returns the exact minimum over the custom shape union; `check_planned_clearance`
    track-vs-pad uses `PadGeometry::distance_segment` (actual primitives, not bbox/hull).
    `width_feasibility_warnings` now uses `PadGeometry::distance_to` for true
    copper-to-copper adjacent-pad gaps and includes custom pads (drop the custom-exclusion
    approximation warning). Removed unused `Point2` import in rules.
- **Files Changed:** `crates/spcb-core/src/geometry.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/src/board.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-place/src/placer.rs`, `crates/spcb-kicad/tests/compat.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `README.md`, `log.md`.
- **Reason:** Field feedback: USB-C custom pads were approximated as bounding rectangles,
  producing false `0.000 mm` adjacent-pad gap feasibility warnings on DRC-clean boards and
  potentially over-blocking router clearance around concave/multi-part custom pads.
- **Root Cause:** The parser only supported circle/rect/roundrect/oval pads; every custom
  pad fell back to `build_pad_geometry` default bounding rectangle and feasibility excluded
  custom pads instead of using actual copper shapes.
- **Validation:** `cargo test --release`: **71 tests pass** (new: custom pad parser +
  rotation transform test matching pcbnew effective polygon bbox and distance; validator
  test that a track through the gap between two custom-pad fingers passes while a track
  clipping a finger fails). Real board `airgo_gate_main_v5.kicad_pcb`: 8 custom pads parsed
  as `custom` unions (e.g. A1.3 = anchor circle + polygon + 2 circles), zero
  approximation warnings; `spcb rules` feasibility now reports actual pad gaps (0.350 mm
  on U2) with no custom-pad-exclusion warning. Note: local build environment had very low
  free commit (leaked duplicate MCP Python processes); freed by stopping orphaned
  Python310 `kvm_mcp` processes before building.

## 2026-12-28 — Automatic plane return/stitching vias + authoritative replaced_nets

- **Summary:**
  - **Router `auto_stitch_vias` (default true, `RouteOptions.auto_stitch_vias`,
    `--no-stitch-vias`, MCP `auto_stitch_vias: false`):** after routing and pad-entry
    stubs, for every via of an impedance-target or differential-pair net (planned or
    existing non-replaced board vias) without a plane-net via within 2.0 mm, search grid
    cells within 2.0 mm by distance for the nearest legal plane-net stitching via inside a
    plane zone (saved fill islands when present, outline fallback). Candidate must pass a
    new `via_candidate_legal` audit mirroring `check_planned_clearance`: foreign
    pads (distance + clearance, drilled pad hole spacing), keepouts, board edge, existing
    board tracks/vias, planned tracks/vias, and hole spacing to all planned vias. Plane net
    via size comes from the plane net rule clamped to board minimum via size/drill. Added
    via is reported in plan warnings (`auto stitching: N plane return via(s) added near
    critical-net vias`).
  - **Authoritative `replaced_nets`:** when a plan's `replaced_nets` list is non-empty,
    validation (`merge_plan_copper`, `check_planned_clearance`) and
    `scripts/apply_plan.py` replace old copper only for `replaced_nets` (plus moved
    footprint nets); other nets appearing in the plan — notably stitch-only plane-net vias
    — keep their existing board copper and the new via is simply added. Plans without the
    list keep the legacy track/via-net fallback, so old plans remain compatible.
  - CLI/MCP parity: `spcb plan` / `spcb optimize` `--no-stitch-vias`; MCP `spcb_plan` /
    `spcb_optimize` schema `auto_stitch_vias` (false passes `--no-stitch-vias`).
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `scripts/apply_plan.py`, `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `README.md`, `log.md`.
- **Reason:** Field feedback feature request: automatic plane stitching/return via
  insertion for high-speed/diff-pair vias (validation already required return vias within
  2 mm but the router never generated them).
- **Root Cause:** `reference_planes` validation required a plane-net via within 2.0 mm of
  every impedance/diff-pair via, but the router had no post-route stitching step; also
  validation/apply replacement sets were derived from all planned tracks/vias, which would
  have deleted the plane net's existing copper when adding a stitch-only via.
- **Validation:** `cargo test --release`: **73 tests pass** (new: 4-layer diff pair A_P/A_N
  routed F.Cu↔B.Cu with In1/In2 GND plane zone automatically gets GND stitching via,
  clearance audit + validation OK; `auto_stitch_vias=false` emits no GND via and
  `reference_planes` fails; validator test proves non-replaced stitch-only net GND keeps
  its existing track, a crossing planned track is reported, and merge keeps old GND track
  while adding the stitch via). p0check 2-layer board has no plane layers/zones so auto
  stitch is inactive and 108/110 behavior is unchanged (re-checked before this batch).

## 2026-12-28 — Experimental soft pad-escape anchors (`--soft-pad-escape`)

- **Summary:** `RouteOptions.soft_pad_escape` (default false; CLI `--soft-pad-escape` on
  `spcb plan` / `spcb optimize`; MCP `soft_pad_escape`) allows congestion passes to use
  soft (router-owned cell) pad-escape anchors when no hard-free anchor exists for a dense
  pad. `find_pad_escapes` now runs a hard-free pass first and only falls back to soft
  anchors (max 2, tracked as conflict nodes in `used_nodes`/`conflict_nodes` together with
  their stub corridor) when the option is on; hard-free behavior and speed remain the
  default. Stub corridor/endpoint conflicts are recorded for rip-up arbitration so
  legalization and repair can resolve them rather than treating the pad as unreachable.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-cli/src/main.rs`,
  `crates/spcb-cli/src/mcp.rs`, `README.md`, `log.md`.
- **Reason:** AR1400X full re-route remained at 71/74 because densely routed QFN pads had
  no hard-free escape anchor during congestion passes, so missing nets could not even try
  soft paths for rip-up.
- **Root Cause:** `find_pad_escapes` rejected anchors/corridors touching any router-owned
  cell even when `soft_ok` was active, effectively making those pads hard-unroutable under
  congestion.
- **Validation:** `cargo test --release`: **73 tests pass** (default hard-free behavior
  unchanged). AR1400X `--stage route --no-skip-existing` default: 71/74, 43.7 s wall;
  with `--soft-pad-escape`: **72/74** (2 unrouted: `+3V3` U3.7, `SPI_SCK` U1.17),
  `clearance_and_width` OK, 131.5 s wall. Feature is therefore opt-in, not default.

## 2026-12-28 — KiCad `.kicad_dru` custom DRC rule subset

- **Summary:**
  - **`spcb-kicad/src/dru.rs`:** loads `<board>.kicad_dru` (same stem as the PCB) using a
    new multi-form `SExpr::parse_many` and a `#` comment stripper (outside quoted strings).
    Parses `(rule "name" (constraint ...) (condition "..."))` blocks; supports multiple
    constraints per rule and length units (`mm`, `um`, `mil`, `in`, `cm`, `m`).
  - **Supported constraints:** `clearance` (min/max), `track_width` (opt preferred then
    min/max clamped), `via_diameter` (opt/min/max), `via_drill` and `hole_size`
    (mapped to via drill, opt/min/max). Unsupported constraint kinds are skipped.
  - **Supported conditions:** boolean expressions with `&&`, `||`, `!`, `and`/`or`/`not`,
    parentheses, and comparisons on `A.NetClass`, `A.NetName`/`A.Net`, `A.Type` with `==`
    or `!=`; comparison values support glob wildcards (`*`, `?`, `[...]`, case-insensitive).
    Rule conditions are resolved against the board nets after `.kicad_pro` netclass
    patterns are applied; matched rules are stored in new `Board.dru_rules:
    Vec<CustomDruRule>` (serde default) as per-net resolved entries.
  - **Unsupported subset handling:** layer-scoped rules (`(layer outer|inner|"F.Cu")`),
    `B.*` pair conditions, `intersectsArea`, `fromTo`, `inDiffPair`, differential gap/
    length constraints and unknown fields/properties are skipped and summarized in one
    board warning (`kicad_dru: N rule(s) skipped (unsupported subset: ...)`), never silently
    guessed.
  - **Rule compiler (`spcb-core::rules`):** `compile_rules` applies `board.dru_rules` to
    per-net derivations before explicit user `requirements.overrides` (user overrides keep
    final precedence), records `dru:<rule>=<value>` in each rule's `source`, and adds notes
    per applied rule plus a `custom DRC rules: N rule(s) applied across M net rule(s)`
    summary. Validation/router then enforce the compiled width/clearance/via sizes.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/src/dru.rs` (new), `crates/spcb-kicad/src/sexpr.rs`,
  `crates/spcb-kicad/src/lib.rs`, `crates/spcb-kicad/src/board.rs`,
  `crates/spcb-kicad/tests/compat.rs`, `crates/spcb-route/tests/route_basic.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `crates/spcb-place/tests/place_basic.rs`,
  `README.md`, `log.md`.
- **Reason:** Known limitation from earlier feedback/reports: `.kicad_dru` custom DRC rules
  were not interpreted, so netclass-specific board DRC minimum clearance/width/via rules
  were invisible to rule compilation and routing.
- **Root Cause:** Board parser never looked for `<stem>.kicad_dru`; rule compiler only
  merged netclasses, power/impedance requirements and user overrides.
- **Validation:** `cargo test --release`: **76 tests pass** (new `dru` unit tests for
  condition parser/evaluator wildcards and length units; integration test creates a temp
  board + `.kicad_pro` netclass patterns + `.kicad_dru` with comments, supported
  clearance/via_diameter on `A.NetClass == 'Power'`, track_width opt/min/max on
  `A.NetName == 'SIG'`, plus a layer-scoped rule and an `intersectsArea` rule: 3 resolved
  entries stored, 2 rules skipped warning, compiled rules get +5V clearance 0.5 / via
  diameter >= 0.8 / SIG width 0.25 with `dru:power_clr` source and compiler notes).
  AR1400X (no `.kicad_dru`) `spcb rules` output unchanged (VBAT_RAW Battery 0.8/0.15, USB
  0.2/0.15).

## 2026-12-28 — Optimize baseline comparison against existing copper

- **Summary:**
  - `spcb optimize` summary now includes `comparison: { objective, existing, candidate,
    delta_unrouted, delta_vias, delta_tracks, delta_length_mm, existing_better,
    recommendation }` (serde default optional). `existing` is computed from the current
    board restricted to the best plan's `replaced_nets` (fallback: plan track/via nets):
    connected multi-pad nets via `check_connectivity` (zone-aware), track/via counts and
    routed copper length; `candidate` comes from the selected candidate; deltas are
    candidate - existing.
  - `existing_better` compares the existing baseline and the best candidate with the same
    `optimize_score` key for the chosen objective (existing treated as full-width,
    zero neck-down/hard-ok) and `recommendation` is `keep_existing_or_review_candidates`
    or `candidate_improves_existing`. A compact baseline/candidate line is printed on
    stderr during optimize.
  - `OptimizeCandidate` derives Clone for baseline comparison; zero existing length is
    normalized to 0.0.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `README.md`, `log.md`.
- **Reason:** Field feedback: `spcb optimize` on a fully routed board gave no indication
  whether any candidate was actually better than the existing routing; users need an
  explicit baseline comparison before applying a plan.
- **Root Cause:** Optimize only ranked candidates among themselves and never measured the
  board's existing copper on the nets being replaced.
- **Validation:** `cargo test --release`: **76 tests pass**. Manual checks:
  p0check unrouted board optimize (single candidate): comparison baseline routed 0/110,
  vias 0, tracks 0, length 0 mm vs candidate routed 108/110, vias 123, tracks 300,
  5265.3 mm -> `candidate_improves_existing`; AR1400X `--include-nets "VBAT*"`
  incremental optimize: baseline existing 4/4 nets, 8 vias, 44 tracks, 111.5 mm vs
  candidate 4/4, 8 vias, 17 tracks, 108.0 mm -> `candidate_improves_existing`
  (-27 tracks, -3.6 mm), 4.1 s.

## 2026-12-28 — Apply zone fill island report + `--clean-islands` (and BOM-tolerant plan JSON)

- **Summary:**
  - `scripts/apply_plan.py` now reads placement/route plan JSON as `utf-8-sig` (tolerates
    Windows UTF-8 BOM, matching the Rust `read_json` behavior).
  - New `--clean-islands` flag (`spcb apply --clean-islands`; MCP `spcb_apply`
    `clean_islands: true`): before zone refill, sets every zone's island removal mode to
    `pcbnew.ISLAND_REMOVAL_MODE_ALWAYS` and reports how many zones changed in
    `island_mode_updated`.
  - Apply report now always includes `zone_fills` (per zone: net, island_removal_mode,
    per-layer `{layer, outlines, islands}` from `GetFilledPolysList` + `IsIsland`) and
    `zone_island_count`; errors are captured in `zone_fill_warning` instead of failing.
- **Files Changed:** `scripts/apply_plan.py`, `crates/spcb-cli/src/main.rs`,
  `crates/spcb-cli/src/mcp.rs`, `README.md`, `log.md`.
- **Reason:** Remaining earlier-feedback item: apply zone refill/island cleanup automation;
  also support PowerShell/Windows-editor BOM in plan JSON files passed to `apply`.
- **Root Cause:** Apply script did not inspect filled zone islands or offer island-removal
  control during refill, and Python `utf-8` json read rejected BOM.
- **Validation:** `cargo build --release` OK. Manual apply test on a temp copy of the
  p0check board with `--confirm --clean-islands --no-backup` and a BOM-encoded plan JSON:
  exit 0, `ok=true`, `refilled=true`, `island_mode_updated=0`, `zone_island_count=0`,
  `zone_fills=[{net:"GND", island_removal_mode:0, layers:[{layer:"bottom_copper",
  outlines:29, islands:0}]}]`. Existing tests unchanged (76 pass prior to this script/CLI
  option addition; no test changes).

## 2026-12-28 — `--auto-neck-down-all`: full-board global neck-down fallback for dense boards

- **Summary:**
  - New CLI `spcb plan --auto-neck-down-all` (MCP `spcb_plan` `auto_neck_down_all`):
    when nets remain unrouted after normal routing + rescues, `auto_neck_down_all_retry`
    tries a full-board `route_board` pass with a global width cap (`max_width_mm`) and
    `rules.neck_down_width_mm` starting at the auto floor (60% of default netclass, min
    0.15 mm, snapped 0.05) then the board minimum track width (rounded up to 0.01 mm).
    Protected nets (impedance target, power current, diff-pair member) keep full width via
    existing `is_neck_down_protected`; each candidate uses `attempts=1` and the same grid/
    seed/passes/other options. A candidate is selected only when
    `(unrouted, vias, length)` is strictly better than the current plan (then early-exits if
    0 unrouted); the rules JSON is rewritten with the chosen `neck_down_width_mm` and a note,
    and the plan warning records `auto neck-down-all: global width cap X mm selected
    (old unrouted -> new)`.
  - Climbed MCP schema macro recursion with crate-level `#![recursion_limit = "256"]` in
    `spcb-cli/src/main.rs`.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `README.md`, `log.md`.
- **Reason:** AR1400X full re-route was stuck at 71-72/74 with full-width routing and
  rescue passes; a global narrow fallback (0.1 mm) completed the board. Automating the
  width search with candidate selection makes dense-board completion practical without
  manual requirements edits.
- **Root Cause:** Existing `--auto-neck-down` only retried missing nets against kept
  copper (too late/congested) and stopped at 0.15 mm; there was no automatic full-board
  re-route with a lower global cap.
- **Validation:** `cargo test --release`: **76 tests pass**. AR1400X full re-route
  (`--stage route --no-skip-existing --requirements exclude XTAL --auto-neck-down-all
  --route-passes 30 --attempts 1 --seed 1`): normal 71/74; candidate 0.150 mm 67/74
  (7 unrouted); candidate 0.100 mm **74/74, 0 unrouted, 442 tracks, 170 vias, auto grid
  0.110 mm, validation ok=true, neck_down_width_mm=0.1 in rules**, wall 117.1 s; plan
  warning `auto neck-down-all: global width cap 0.100 mm selected (3 unrouted -> 0)`.
  Earlier baseline full-width run 71/74 (~43 s).

## 2026-12-28 — Via span / annular ring validation and blind/buried/microvia apply support

- **Summary:**
  - `spcb-validate::check_planned_clearance` now checks every planned via for:
    - `via_span`: non-empty, duplicate-free, contiguous copper stack indices that exist in
      the board stack (through, blind, buried or microvia spans);
    - `annular`: positive annular ring `(diameter - drill) / 2 >= board.rules.min_annular_ring`.
  - `scripts/apply_plan.py` sets the KiCad via type when adding plan vias:
    `kind` `micro`/`microvia` -> `VIATYPE_MICROVIA`; `kind` `blind`/`buried`/
    `blind_buried` or a partial layer span (`top_idx > 0` or `bot_idx < last`) ->
    `VIATYPE_BLIND_BURIED`; otherwise `VIATYPE_THROUGH`, and sets the via layer pair from
    the span indices.
  - Existing board blind/buried/microvia parsing was already span-based; router output
    remains through-via only (documented as a known limit).
- **Files Changed:** `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`, `scripts/apply_plan.py`, `README.md`,
  `log.md`.
- **Reason:** Remaining known-limit item: blind/buried via and microvia support. Full
  routing with blind/micro vias is a larger A* change, so this step makes via spans/types
  first-class in validation and apply, rejecting bad spans/annular rings and preserving
  micro/blind/buried intent from plan JSON.
- **Root Cause:** Planned via checks only compared diameter/drill against net rules; layer
  spans were not validated and apply always created `VIATYPE_THROUGH` regardless of span.
- **Validation:** `cargo test --release`: **77 tests pass** (new test
  `planned_via_span_and_annular_ring_are_validated`: valid through via passes; drill 0.4 on
  0.6 diameter gives annular 0.10 < 0.13 -> `annular:` finding; non-contiguous `[0,2]` and
  duplicate `[0,0]` spans -> `via_span:` findings). Re-ran apply on temp p0check copy with
  `--clean-islands` and empty route plan: exit 0, `ok=true`, zone_fills=1, islands=0
  (script syntax/apply path intact).

## 2026-12-28 — Blind/buried/microvia A* transitions, `.kicad_dru` layer/pair rules, plane-void-aware critical routing

- **Summary:**
  - **Via kinds and A* transitions:** new `ViaKind` enum (`Through` default, `Blind`,
    `Buried`, `Micro`) and optional `Via.kind` (omitted from JSON for through).
    `RouteOptions` gained `microvias`, `microvia_diameter_mm`, `microvia_drill_mm`,
    `microvia_cost_factor` (default 0.75) and `via_pairs: Vec<(lo, hi)>`; CLI flags
    `--microvias`, `--microvia-diameter`, `--microvia-drill`, `--via-pairs "F.Cu:In1.Cu,..."`
    on `spcb plan` / `spcb optimize` and MCP parity. `via_transition_spec` chooses the
    cheapest allowed transition per layer pair: through (factor 1.0), adjacent-layer
    microvia when enabled (micro size derived from net rule/min annular unless overridden),
    or explicit blind/buried pair (factor 0.9, span `lo..=hi`, kind Buried if both inner).
    A* now receives precomputed `via_targets` per slot (cost per target layer) instead of a
    single through `via_cost`; path decomposition emits the matching `Via` kind/size/span.
    Obstacle/via-exclusion masks remain the conservative through-via footprint.
  - **`.kicad_dru` layer/pair extension:** condition parser now supports both `A.*` and
    `B.*` (`NetClass`, `NetName`/`Net`, `Type`) with a `side` in the AST; `uses_b` routes
    pair rules. `(layer outer|inner|"F.Cu")` resolves to copper stack indices; rules store
    `layers`. Clearance rules with `B.*` conditions resolve to explicit unmatched net pairs
    (`CustomDruRule.pairs`) across Track/Via type combinations and both orientations;
    `compile_rules` applies them to new `RouteRule.pair_clearance_mm: BTreeMap<other, mm>`
    (both directions) and adds `dru:pair:<net>=<mm>` sources. Layer-filtered single-net
    rules apply only when the filter covers all effective routing layers of the target net
    (otherwise noted as skipped). New `RouteRules::clearance_between(a, b)` = max of both
    netclass clearances and pair overrides; router and validator now call it for every
    foreign-copper clearance computation.
  - **Zone/plane-aware critical routing:** `RouteOptions.avoid_plane_voids` (default true;
    CLI `--no-avoid-plane-voids`, MCP `avoid_plane_voids: false`). `build_plane_cover_mask`
    caches per-plane-layer coverage (saved fill islands, outline fallback, keepouts void)
    for adjacent designated plane layers; impedance and differential-pair nets block grid
    cells with zero coverage in `build_static_obstacles`, so tracks avoid split/void regions
    instead of failing `reference_planes` validation afterwards.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/src/board.rs`, `crates/spcb-kicad/src/dru.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-kicad/tests/compat.rs`, `README.md`, `log.md`.
- **Reason:** User-approved remaining feature list: actual blind/buried/microvia route
  generation, `.kicad_dru` layer-scoped and pair conditions, zone-aware routing quality.
- **Root Cause:** A* only supported a single through-via transition/cost and Via had no
  kind; dru parser rejected any layer attribute or B.* condition and rules had only
  per-net symmetric clearance; router ignored plane zone fills/voids for critical nets.
- **Validation:** `cargo test --release`: **80 tests pass**. New tests:
  - `microvia_and_blind_via_transitions_are_generated`: microvias F.Cu..In1.Cu emit
    `ViaKind::Micro` span [0,1] with clearance/validation OK; `via_pairs=[(0,2)]` emits
    `ViaKind::Blind` span [0,1,2] with clearance/validation OK.
  - `parses_supported_condition_forms` updated for A/B evaluation; compat integration
    test now exercises `(layer outer)` (resolved layers [0,1]) and pair rule
    `A.NetClass == 'Power' && B.NetClass != 'Power'` -> pairs `[("+5V","SIG")]`,
    `clearance_between("+5V","SIG") == 0.6`, 1 unsupported rule skipped.
  - `custom_dru_pair_clearance_is_used_by_clearance_audit`: pair clearance 0.5 flags a
    0.6 mm-spaced planned track pair that passes base 0.2 clearance.
  - `critical_net_avoids_reference_plane_void`: impedance net on F.Cu detours through the
    covered bridge around an In1 plane void and passes `reference_planes`; with
    `avoid_plane_voids=false` the straight track crosses the void and validation fails.

## 2026-12-28 — `.kicad_dru` differential-pair constraints (`diff_pair_gap`, `diff_pair_uncoupled`, `inDiffPair`)

- **Summary:**
  - `dru.rs` condition AST supports `A.inDiffPair('pattern')` / `B.inDiffPair(...)`
    (function-style predicate, wildcard pattern matching auto-detected `_P`/`_N` pair base
    or net name); `NetCtx` carries optional pair base resolved from board nets.
    `uses_b` handles predicate nodes.
  - `dru.rs` parses constraints `diff_pair_gap` and `diff_pair_uncoupled` (min/max/opt) in
    addition to clearance/track_width/via sizes; unsupported constraints still skipped.
  - `compile_rules` applies matching `.kicad_dru` diff-pair rules when resolving
    `diff_pairs`: a rule targets a pair when either member is in `dru.nets` (or glob match)
    and the rule layer filter covers both members' effective routing layers. Gap opt/min/max
    update the requested gap (spec gap wins for opt; min/max clamp) before the existing
    netclass-clearance floor; `diff_pair_uncoupled` max/opt lowers `max_uncoupled_mm`.
    Applied constraints add a `diff pair <name>: N .kicad_dru constraint value(s) applied`
    note; diff-pair dru entries are skipped by the single-net derivation loop.
- **Files Changed:** `crates/spcb-kicad/src/dru.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/tests/compat.rs`, `README.md`, `log.md`.
- **Reason:** Remaining `.kicad_dru` gap from the approved extension: real KiCad demo rules
  (e.g. impedance-target diff pair classes) express diff-pair gap/uncoupled limits with
  `A.inDiffPair('*')` or NetClass conditions.
- **Root Cause:** Condition tokenizer/parser rejected function-style predicates and the
  rule compiler ignored `diff_pair_gap`/`diff_pair_uncoupled` constraints when resolving
  differential pairs.
- **Validation:** `cargo test --release`: **80 tests pass**. Updated `dru` unit test covers
  `inDiffPair('*')` / `inDiffPair('USB*')` evaluation and wildcard matching; compat
  integration test board adds CLK_P/CLK_N nets and `.kicad_dru` rules
  `(constraint diff_pair_gap (min 0.25mm) (opt 0.3mm)) (condition "A.inDiffPair('*')")` and
  `(constraint diff_pair_uncoupled (max 4mm)) (condition "A.inDiffPair('CLK*')")`:
  auto diff pair CLK resolves gap 0.3 mm and max_uncoupled 4.0 mm with `.kicad_dru` note;
  7 resolved dru entries stored, 1 unsupported rule skipped.

## 2026-12-28 — Layer-aware microvia obstacle masks + via/pad layer-aware validation

- **Summary:**
  - **Router microvia masks:** `Ctx` now carries `opts`; `StaticObstacles` gained
    `micro_via_layers` (layer-slot-major bitset, l_count*n) and `micro_via_2d` (edge,
    drilled-hole spacing, keepouts) built only when `microvias` is enabled and a microvia
    size is available. Layer copper built per foreign pad layer/track layer/via layers with
    `clearance_between(net, other) + micro_r` (microvia radius), drilled holes with
    `micro_drill/2 + other_drill/2 + hole_clear`. `Obstacles` and `build_obstacles` expand
    these masks and add dynamic router-owned copper using a cached route mask with
    `micro_r` (per-layer track/via copper cells) plus 2D route-via drill holes; partner/done
    routes all included.
  - **A* transition checks:** `via_targets` entries are `(target_slot, cost, is_micro)`;
    the old 2D `via_blocked` gate now applies only to through/blind transitions. Microvia
    transitions check `micro_via_blocked[cell]`, `micro_via_layer_blocked[layer*n+cell]`
    and the target layer cell; through/blind use the previous 2D mask (blind still
    conservative). Free PTH transitions remain unconditional.
  - **Validator layer-aware via/pad clearance:** planned-via vs board-pad copper clearance
    now requires the pad to share a layer with the via span (`pad.layers` intersects
    `via.layers`), matching blind/microvia copper semantics; drilled-pad hole spacing still
    applies to all holes.
- **Files Changed:** `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** Previous micro/blind routing used the conservative through-via obstacle mask
  (through-via radius and all layers), so microvias could not use the smaller radius or
  ignore copper on layers they do not reach; validator also flagged blind/microvias
  against foreign SMD pads on unspanned layers.
- **Root Cause:** `via_blocked` was a single cell-major 2D mask built with the through-via
  diameter across all layers; planned via clearance did not check pad/via layer overlap.
- **Validation:** `cargo test --release`: **81 tests pass**. New route test
  `microvia_ignores_copper_on_unspanned_layers`: 4-layer board with huge foreign copper
  only on B.Cu (layer 3) and net A pads on F.Cu/In1.Cu: without microvias the route is
  unrouted (through via blocked by B.Cu copper); with `microvias=true` it routes with
  `ViaKind::Micro`, clearance audit and full `validate_plan` pass (including layer-aware
  via/pad clearance).

## 2026-12-28 — sEDA compatibility check and fix for numeric-only `(net N)` references

- **Summary:**
  - **sEDA compatibility finding:** sEDA KiCad mirrors (`seda-kicad::write_kicad_pcb`)
    emit tracks/vias/zones with legacy code-only net references such as `(segment ...
    (net 1))` while top-level `(net 1 "GND")` declares the code table. `net_from_expr`
    previously treated the single atom as the net name (`"1"`), so sEDA work boards
    parsed every track/via/zone under numeric net names, breaking sPCB incremental
    validation (clearance vs "existing 4 track", false connectivity failures and
    `spcb_exit_code = 2` on otherwise valid plans).
  - **Fix (`spcb-kicad/src/board.rs`):** for `(net X)` with one atom, parse `X` as an
    `i64` code and resolve it through the board net table (`net_names`), falling back to
    the atom string for KiCad 11 `(net "GND")` / named nets. Applies uniformly to pads,
    tracks, vias and zones.
  - **Tests:** new compat test `numeric_only_net_references_resolve_from_net_table`
    parses a fixture with `(net 0 "")`, `(net 1 "SIG")`, `(net 2 "GND")`, code-only
    segment/via `(net 1)` and zone `(net 2)` and asserts resolved names `SIG`/`GND`.
- **Files Changed:** `crates/spcb-kicad/src/board.rs`,
  `crates/spcb-kicad/tests/compat.rs`, `README.md`, `log.md`.
- **Reason:** User-requested sEDA compatibility check. sEDA invokes the installed
  `spcb` CLI for `route` / `route --optimize` / `route --incremental` / `route --joint`
  and imports the resulting route plan; the net-code parsing mismatch broke incremental
  route validation with the updated sPCB engine.
- **Root Cause:** `net_from_expr` only handled 3-item `(net CODE "NAME")` and 1-item
  string atoms; sEDA's writer uses 2-item numeric `(net CODE)` references. Also the
  requirements `skip_zone_nets: true` sent by sEDA is now honored by `load_rules` (CLI
  flag absent -> requirements/default value), matching sEDA expectations.
- **Validation:** `cargo test --release`: **82 tests pass**. End-to-end sEDA 0.1.47
  (`C:\MCP\sEDA\dist\seda.exe`, source untouched) with the rebuilt `spcb` release exe on
  a temp copy of `examples/blinky`:
  - `seda route --optimize`: `ok=true`, `spcb_exit_code=0`, imported 13 tracks / 1 via,
    0 unrouted, native DRC `ok=true`.
  - `seda route --incremental --nets "VIN"`: before fix `spcb_exit_code=2` with false
    clearance/connectivity failures; after fix `spcb_exit_code=0`, candidates
    `hard_ok=true validation_ok=true`, incremental import removed 3 tracks/1 via and
    added 3 tracks/1 via, native DRC `ok=true`, baseline comparison `candidate improves
    existing (-9 tracks, -1.4 mm)`.
  - `seda route --joint --place-candidates 1 --refine 0`: `ok=true` (0.57 s).
  - Compatibility notes: sEDA's `SpcbRoutePlan`/`SpcbTrack`/`SpcbVia` deserializers
    ignore additive sPCB fields (`replaced_nets`, `pad_entry`, `kind`); sEDA does not
    yet expose `--microvias`/`--via-pairs` flags so its plans stay through-via only;
    pad-entry stubs can appear as informational neck-down warnings in sEDA native DRC
    (not failures).

## 2026-12-29 — `.kicad_dru` `length` and `skew` constraints

- **Summary:**
  - `dru.rs` parses `length` (min/max/opt) and `skew` (max/opt) constraints in addition to
    the existing electrical/diff-pair constraints.
  - `compile_rules` applies `.kicad_dru` length/skew rules after building per-net rules:
    layer filter must cover every target net's effective routing layers (otherwise noted
    skipped). `length` with min/max (or opt when both absent) adds one single-net
    `LengthGroup` per matched net named `dru:<rule>:<net>` with `min_length_mm` /
    `max_length_mm`; `skew` (limit = max/opt/min) adds a group `dru:<rule>` over the matched
    nets (>=2) with `max_skew_mm`. Both add notes describing applied values; the single-net
    derivation dru loop skips these constraint kinds.
- **Files Changed:** `crates/spcb-kicad/src/dru.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-kicad/tests/compat.rs`, `README.md`, `log.md`.
- **Reason:** Close the remaining `.kicad_dru` constraint gap for length/skew rules with
  simple net/netclass/inDiffPair conditions (KiCad demos often express class length limits
  alongside gap/width rules).
- **Root Cause:** The dru loader silently ignored `length` and `skew` constraints; the
  rule compiler only used `requirements.length_groups`.
- **Validation:** `cargo test --release`: **82 tests pass**. Compat integration fixture now
  includes `(rule "sig_len" (constraint length (min 5mm) (max 20mm))
  (condition "A.NetName == 'SIG'"))` and `(rule "clk_skew" (constraint skew (max 0.5mm))
  (condition "A.inDiffPair('CLK*')"))`: 9 resolved dru entries stored, 1 unsupported rule
  skipped, compiled rules contain `dru:sig_len:SIG` group (min 5 / max 20 mm) and
  `dru:clk_skew` group over the 2 CLK nets with max skew 0.5 mm.

## 2026-12-29 — `spcb optimize --auto-neck-down-all` for sEDA bridge parity

- **Summary:**
  - `spcb optimize` accepts `--auto-neck-down-all` (MCP `spcb_optimize.auto_neck_down_all`);
    each candidate that still has unrouted nets is retried with the existing full-board
    global neck-down cap loop (`auto_neck_down_all_retry`), keeping the better plan and its
    updated rules (selected neck-down floor) for validation and artifacts.
  - sEDA's route bridge now forwards the new flag to both `spcb plan` and `spcb optimize`.
- **Files Changed:** `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `README.md`, `log.md`.
- **Reason:** Dense boards routed through sEDA/sPCB optimize could not reach the
  full-board neck-down fallback that already existed for `spcb plan`.
- **Root Cause:** `auto_neck_down_all_retry` was only wired into the `plan` command; the
  optimize candidate evaluation had no equivalent option.
- **Validation:** `cargo test --release`: **82 tests pass**. sEDA route on blinky with
  `--optimize --auto-neck-down-all --microvias` forwards the flags and returns `ok=true`,
  native DRC ok; 4-layer blinky selected a microvia and passed native DRC/KiCad mirror check.

## 2026-12-29 — `.kicad_dru` `A.Layer` / `B.Layer` condition support

- **Summary:**
  - `dru.rs` condition parser/evaluator now supports `Layer` on both sides, glob values
    (e.g. `'*.Cu'`), and property-to-property comparisons such as `A.Layer == B.Layer`
    (new `DruExpr::CmpFields`), plus `A.Layer != 'In1.Cu'`-style forms.
  - Layer-dependent conditions are evaluated per copper layer: each matched net (or pair)
    carries the exact matching layer set in `CustomDruRule.layers`; the rule compiler's
    existing `layer_cover` check applies the rule only when that set covers all effective
    routing layers of the target net(s) / both pair members, otherwise it is noted skipped
    (partial-layer rules are never applied globally). Non-layer rules keep the old path.
- **Files Changed:** `crates/spcb-kicad/src/dru.rs`, `crates/spcb-kicad/tests/compat.rs`,
  `README.md`, `log.md`.
- **Reason:** Close the documented `.kicad_dru` condition gap for `A.Layer`/`B.Layer`,
  which KiCad custom rules commonly use for layer-scoped width/clearance expressions.
- **Root Cause:** `parse_condition` only accepted `NetClass`/`NetName`/`Net`/`Type` string
  comparisons; layer properties returned "unsupported property".
- **Validation:** `cargo test --release`: **82 tests pass**. Unit tests cover `A.Layer ==
  'F.Cu'`, `A.Layer != 'In1.Cu'`, `A.Layer == '*.Cu'`, `A.Layer == B.Layer`; compat fixture
  adds `f_only_width` (A.Layer == 'F.Cu' on a 2-layer net → copied with layers [0] and
  skipped by compiler with layer-filter note, width unchanged), `outer_layer_width`
  (A.Layer != 'In9.Cu' matches both layers → applied 0.35 mm) and `same_layer_clr`
  (A.Layer == B.Layer pair clearance 0.55 mm → `clearance_between("OUTER_NET","SIG")`).

## 2026-12-29 — accurate layer-aware blind/buried via obstacle masks

- **Summary:**
  - Refactored microvia obstacle construction into `build_via_variant_masks` (layer-major
    copper clearance mask + 2D edge/hole/keepout mask for a given via diameter/drill).
  - `StaticObstacles`/`Obstacles`/A* gain blind/buried pair masks (`pair_via_layers`,
    `pair_via_2d`, expanded into `pair_via_layer_blocked`/`pair_via_blocked`) built with the
    net's rule via diameter/drill when `RouteOptions.via_pairs` is non-empty, including
    dynamic router-owned copper holes/circles.
  - `via_targets` entries now carry `ViaCheck` (`Through`, `Micro`, `Span { lo, hi }`);
    A* checks the blind/buried pair layer mask only across the pair's spanned signal slots
    (+ shared 2D mask) instead of the conservative through-via mask.
- **Files Changed:** `crates/spcb-route/src/router.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** `--via-pairs` blind/buried transitions previously used the through-via
  obstacle footprint, so foreign copper on unspanned layers blocked legal micro-routes on
  HDI boards.
- **Root Cause:** A* via checks only distinguished `is_micro` (two-layer mask) vs all other
  vias (through-via 2D mask covering every layer).
- **Validation:** `cargo test --release`: **83 tests pass**. New
  `blind_via_pair_ignores_copper_on_unspanned_layers`: foreign copper on B.Cu blocks
  through-via routing; `via_pairs: [(0, 2)]` routes with a Blind via spanning layers
  [0,1,2] that avoids B.Cu, and planned clearance/validation both pass.

## 2026-12-29 — drill-aware same-net via-hole exclusion for microvia candidates

- **Summary:**
  - Replaced the single conservative own via-hole exclusion mask (`rule drill + hole
    clearance`) with two masks:
    - `via_exclude` for rule-drill candidates (through/blind/buried), marked around each
      placed via using that via's actual drill + `via_drill/2 + hole_clearance`;
    - `micro_via_exclude` for adjacent-layer microvia candidates, marked with the microvia
      drill instead of the rule through-via drill.
  - `AStarParams` carries `micro_via_exclude`; A* moved exclusion checking inside the
    per-target via loop and selects the mask based on `ViaCheck` (free PTH transitions still
    bypass exclusion).
- **Files Changed:** `crates/spcb-route/src/router.rs`, `README.md`, `log.md`.
- **Reason:** Same-net microvias could not be placed as close as the validator allows because
  A* used the larger rule through-via drill for hole-to-hole exclusion (documented limit).
- **Root Cause:** One scalar `via_exclude_radius = rule.via_drill_mm + hole_clearance` blocked
  every via transition regardless of its actual drill.
- **Validation:** `cargo test --release`: **83 tests pass** (existing microvia/blind via tests
  still validate planned hole spacing through `validate_plan`).

## 2026-12-29 — via-in-pad prevention and validation (reflow solder wicking)

- **Summary:**
  - `spcb-core`: `RouteRules.allow_via_in_pad` (default false; serde default keeps older
    rule tables compatible).
  - `spcb-route`: `RouteOptions.allow_via_in_pad` (default false). Default routing blocks
    via placement where a via drill hole would overlap an own-net SMD pad's copper on a
    shared layer: added to the through `via_blocked` mask, to the per-layer microvia and
    blind/buried variant masks (`build_via_variant_masks`), and to auto-stitching
    `via_candidate_legal` (passed through `add_stitching_vias`). Track routing and free
    PTH pad transitions are unchanged.
  - `spcb-validate`: new `via_in_pad` check on the final copper set (existing + planned
    vias) reports every via drill hole overlapping SMD pad copper on a shared layer with
    coordinates/net/pad id; fails validation unless `RouteRules.allow_via_in_pad` is set.
  - `spcb-cli`/MCP: `--allow-via-in-pad` on plan/optimize/verify (MCP `allow_via_in_pad`
    on `spcb_plan`/`spcb_optimize`/`spcb_verify`); sets `RouteRules.allow_via_in_pad` for
    validation/rules output and `RouteOptions.allow_via_in_pad` for the router.
- **Files Changed:** `crates/spcb-core/src/model.rs`, `crates/spcb-core/src/rules.rs`,
  `crates/spcb-route/src/router.rs`, `crates/spcb-validate/src/lib.rs`,
  `crates/spcb-cli/src/main.rs`, `crates/spcb-cli/src/mcp.rs`,
  `crates/spcb-validate/tests/validate_basic.rs`,
  `crates/spcb-route/tests/route_basic.rs`, `README.md`, `log.md`.
- **Reason:** JLCPCB reported insufficient solder at LED2/U2 on P3 SMT order
  `SMT026122160567_Y32` caused by open through-vias inside SMD pads (via-in-pad wicking
  solder during reflow). Prevention belongs in the router and validation gate.
- **Root Cause:** same-net SMD pads were never obstacles for via transitions (only foreign
  pads were clearance-checked), and validation had no SMD-pad/via-hole overlap check.
- **Validation:** `cargo test --release`: **85 tests pass**. New
  `router_avoids_placing_vias_inside_smd_pads_by_default` (cross-layer route on 4 layers:
  all planned vias clear SMD pads, `via_in_pad` check ok, full plan validation ok); new
  `via_in_pad_check_flags_smd_pad_overlap_and_can_be_allowed` (via at U1.1 center flagged,
  passes with `allow_via_in_pad = true`). `spcb verify` on the real AR1400X board reports
  the `via_in_pad` check and flags an actual GND via / C21.2 overlap. sEDA blinky
  regression route ok=true, native DRC ok.

## 2026-12-29 — external-program skill doc + MCP instructions sync

- **Summary:**
  - Added the `spcb` skill to the local skill registry (35 skills): full external-program
    contract covering CLI/MCP entry points, plan/verify/apply boundary, MCP tool arguments,
    plan JSON (`replaced_nets`, `pad_entry`, via `kind`/span), requirements JSON, `.spcb/`
    project/skill config, `.kicad_dru` supported subset, via-in-pad prevention and
    `allow_via_in_pad`, neck-down/microvia/via-pairs options, validation checks, sEDA-style
    bridge workflow and pitfalls.
  - Expanded MCP `initialize.instructions` for external clients (workflow, apply confirm,
    replaced_nets/via kind, unrouted/validation failure, via-in-pad default, auto_neck_down_all,
    microvias/via_pairs, incremental nets, kicad-cli DRC) and `spcb_verify` description.
- **Files Changed:** `crates/spcb-cli/src/mcp.rs`, `README.md`, `log.md`;
  skill registry `skills/spcb/SKILL.md`, `registry/registry.json`, `registry/ROUTER.md` (via
  skillctl create/update/sync, validated OK).
- **Reason:** External programs (sEDA and other MCP/CLI clients) need one current contract for
  sPCB usage, especially the new via-in-pad prevention/validation and recent routing options.
- **Root Cause:** No `spcb` skill existed and MCP instructions only had the old one-line flow.
- **Validation:** `skillctl validate`: VALIDATION OK (35 skills); `cargo test --release`:
  85 tests pass; release `spcb.exe` rebuilt (4,534,784 bytes).

## 2026-12-29 — Windows installer (Inno Setup 6) for Program Files\SYUBEA\sPCB-Routing

- **Summary:**
  - Added `scripts/installer.iss` (Inno Setup 6, x64, Windows 10+, admin, Korean/English):
    default install directory `{commonpf}\SYUBEA\sPCB-Routing`, installs `spcb.exe`,
    `README.md`, uninstaller; Start Menu group `SYUBEA\sPCB-Routing` with README, Command
    Prompt, Uninstall. Default-checked `modifypath` task adds the install directory to the
    HKLM system `PATH` (using `{olddata};{app}` + `NeedsAddPath` guard) so `spcb`/sEDA can
    find it; `CurUninstallStepChanged` removes exactly that PATH entry on uninstall.
  - Added `scripts/make_installer.ps1`: reads version from `Cargo.toml`, optionally builds
    release, locates Inno Setup 6 `ISCC.exe`, passes `AppVersion`/`AppVersionQuad`, writes
    `dist\sPCB-Routing-Setup-<version>-x64.exe` + `.sha256`.
  - Added `/dist` to `.gitignore`; documented installer in `README.md`.
- **Files Changed:** `scripts/installer.iss` (new), `scripts/make_installer.ps1` (new),
  `.gitignore`, `README.md`, `log.md`.
- **Reason:** Provide a standard Windows installer that places sPCB-Routing under
  `Program Files\SYUBEA\sPCB-Routing` and helps external programs (sEDA) discover `spcb`.
- **Validation:** `make_installer.ps1 -SkipBuild` compiled successfully with Inno Setup 6
  (`dist\sPCB-Routing-Setup-0.1.0-x64.exe`, 3,175,773 bytes, SHA-256
  `b0671aff4ffb6333cb011a2e4922f701e72c6c47a3d57eb8eda6d75f502187a3`). Silent install test
  into a temporary `/DIR` with `/TASKS="" /NOICONS`: installed `spcb.exe` (4,535,808 bytes),
  `README.md`, uninstaller; installed `spcb.exe --version` reports `spcb 0.1.0`; silent
  uninstall removed the directory and left the machine `PATH` unchanged.

## 2026-12-29 - embedded sEDA subproject v0.1.66 (sEDA-only copy)

- **Summary:** sEDA now carries its own copied sPCB-Routing source tree under
  `sEDA/sPCB-Routing/` with an independent embedded version `0.1.66`, managed in
  lockstep with the sEDA release. The standalone KiCad-facing sPCB-Routing repository
  remains independently versioned (0.1.1).
- **Files Changed:** `Cargo.toml`, `Cargo.lock`, `log.md`; sEDA packaging scripts and
  documentation (bundled `spcb.exe`).
- **Validation:** `cargo test --workspace`; release `spcb.exe` reports `spcb 0.1.66`;
  bundled in sEDA 0.1.66 payload/zip/installer and discovered via sibling `spcb.exe`.

## 2026-12-31 - Rename to sEDA-Routing (0.1.94)

- Renamed the workspace, crates and binary from sPCB-Routing/spcb to sEDA-Routing/seda-routing:
  packages `seda-routing-{core,kicad,route,place,validate,cli}`, binary `seda-routing`,
  MCP serverInfo `seda-routing` and tools `seda_routing_*`, schema `seda-routing/1`,
  config directory `.seda-routing/`.
- Backward compatibility: legacy `.spcb/` project config directory, `spcb-project/1` /
  `spcb-skill/1` schemas, plan files with `spcb/1`, and `SPCB_DEBUG` remain accepted;
  new `.seda-routing/` config is preferred when both exist.
- Version 0.1.94 (lockstep with sEDA 0.1.94). Tests: 87 pass (including legacy config and
  schema fallback tests). README, installer scripts and examples updated.

## 2026-12-31 - Build 97 / 0.1.97 - Engine candidate progress events

- `seda-routing optimize` emits `@@SEDA_PROGRESS@@` JSON progress lines to stderr when
  `SEDA_ROUTING_PROGRESS=1` (set by sEDA CLI `route --progress`): start `0/total` then one
  `stage:"engine"` event per finished candidate with `current`/`total` and candidate label.
- Added `routing_progress_line` / `emit_routing_progress` helpers and a unit test
  (`progress_tests::engine_progress_line_is_valid_prefixed_json`); version 0.1.97 lockstep
  with sEDA; 88 tests pass.
