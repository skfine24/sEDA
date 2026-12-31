# sEDA-Routing

Standalone Rust **3D placement and routing engine for KiCad** (KiCad 9 / 10.0.x / 11 tolerant).
It is an independent project: it does **not** import or modify `kicad_mcp`. Board files are
read directly and committed through KiCad's own `pcbnew` Python API, with `kicad-cli` used as
the authoritative DRC/netlist checker.

The release artifact is a **single self-contained executable** (`seda-routing.exe` on Windows,
`seda-routing` elsewhere). KiCad is the only external runtime dependency (for `apply` and `--drc`).


> **Versioning note:** this source tree is the **sEDA-embedded sEDA-Routing** engine
> (version 0.1.94, versioned in lockstep with sEDA releases). It was formerly named
> sPCB-Routing (`spcb`). Legacy `.spcb/` project configs, `spcb-project/1` and
> `spcb-skill/1` schemas, plan files with `"schema": "spcb/1"`, and the `SPCB_DEBUG`
> environment variable remain accepted for backward compatibility.

## What it does (8-step workflow)

| Step | Command | Output |
|---|---|---|
| 1. Board shape & fixed parts | `seda-routing inspect` | Outline closure, cutouts, locked + explicit fixed footprints, copper stack, 3D STEP heights |
| 2. Schematic connectivity | `seda-routing inspect --schematic` / `seda-routing plan --schematic` | `kicad-cli` netlist export and schematic-vs-PCB parity report |
| 3. Per-net track widths | `seda-routing rules` | Width/clearance/via rule table from netclasses + IPC-2221 current + IPC-2141 impedance + overrides |
| 4. Schematic-driven placement | `seda-routing plan --stage place` (or `all`) | `PlacementPlan` JSON proposal, never edits the board |
| 5. 2/4/6/8-layer 3D routing | `seda-routing plan --stage route` (or `all`) | `RoutePlan` JSON (tracks, through vias, unrouted list, stats) |
| 6. Fixed footprints applied | same | Fixed list enforced at commit and verified after reload |
| 7. Apply to real PCB | `seda-routing apply --confirm` | pcbnew commit: staging, backup, revision guard, reload verification, rollback on failure |
| 8. Validation | `seda-routing verify [--drc]` | In-engine checks + optional `kicad-cli pcb drc` summary |

## Design

- **3D model**: `(x, y, layer-z)`. Copper layers from the KiCad stackup (any generic count,
  verified on 2/4/6/8) are the Z axis; through vias are vertical spans; copper shapes are
  extruded at their layer; component bodies come from STEP model bounding boxes and are tested
  with parry3d 3D AABB collision. This is a geometry/collision kernel, not a renderer or an
  electromagnetic solver.
- **Router** (`seda-routing-route`): octilinear A* on a `(x, y, layer)` grid with per-net width,
  clearance, via size and edge/keepout/zone-pad guard rules. Multi-terminal nets grow as a
  tree. Negotiated congestion (PathFinder-style) reroutes every net each pass, charges a
  present-congestion penalty for crossing other router copper, accumulates history cost on
  conflicting cells only, and gives conflicted nets priority in the next pass; a legalization
  phase keeps conflict-free routes by priority, hard-reroutes dropped nets, and a bounded
  recursive rip-up chain re-places any kept nets that a missing net's soft path displaces
  (depth 4, budget 48, transactional revert on failure). A seeded net-order tie-break enables
  multiple attempts (`--attempts`, default 3 in the CLI): attempts are independent full
  routings evaluated **in parallel** (Rayon, max 4 concurrent attempts to bound memory) and
  the best plan by (unrouted, vias, length) wins in deterministic attempt order. After repair,
  a two-pass post-route via/length
  cleanup re-routes via-using nets with a higher via cost against the kept set and keeps a new
  route only when it is legal and has fewer vias (or equal vias and shorter length). Through
  vias connect all copper layers; plane layers are excluded from signal routing.
  **Fine-pitch pad neck-down:** when a pad has no full-width passable grid cell, the router
  searches up to 2 mm for a full-width free anchor reachable by a straight narrowed stub and
  emits a `pad_entry` track (largest width that clears neighbouring board copper); after
  routing, pad-exit/entry segments that cannot carry the full netclass width are likewise
  split into short `pad_entry` stubs. Stubs are clearance-checked normally and excluded from
  netclass-wide/power-width minimums so wide power nets can escape 0.4-0.5 mm-pitch packages.
  **Re-route copper semantics:** nets selected for routing (`RoutePlan.replaced_nets`) are
  removed from the fixed-obstacle set during routing, so a full `--no-skip-existing` re-route
  is not blocked by the board's own old tracks; `apply`, validation and rescue passes replace
  exactly the old copper of `replaced_nets` (old copper of unrouted selected nets is removed
  too, keeping validation and apply consistent). `replaced_nets` is authoritative when
  present: a net that only appears through extra plan copper (for example automatic plane
  stitching vias) keeps its existing board copper and the via is added.
  **Auto stitching / return vias (`auto_stitch_vias`, default on):** after routing, vias of
  critical nets (impedance targets and differential pairs) without a plane-net via within
  2.0 mm get an automatically placed plane-net stitching via on the nearest grid cell that
  lies inside a plane zone and passes the full planned-via clearance/hole/edge/keepout audit.
  Disable with `--no-stitch-vias` (MCP `auto_stitch_vias: false`).
  **Performance:** board-only obstacles are rasterized once per net into packed bitsets, and
  router-owned route obstacles are cached as inflated cell lists per route version and rule
  signature, so congestion passes, legal repair and cleanup do not re-rasterize the board and
  every routed net from scratch. A* keeps passability in the `owner` grid (`-1` free,
  `-2` hard, `-3` partner-gap hard, `>= 0` soft), uses unchecked hot-loop accesses guarded by
  debug assertions, skips history loads via a `const HAS_HISTORY` generic, and uses
  precomputed heuristic goal offsets plus hoisted layer/row offsets. Obstacle masks avoid
  allocating preferred-cell, free-via and via-ok arrays when unused (`via_blocked` is used
  directly). `RouteStats.timings` records the wall-clock breakdown
  (`setup_ms`, `congestion_ms`, `legalization_ms`, `repair_ms`, `cleanup_ms`,
  `length_tuning_ms`, `finalize_ms`, selected-attempt `attempt_ms`, whole-call `total_ms`);
  `seda-routing plan` prints it and `seda-routing report` includes it when present. `scripts/bench_router.py`
  runs repeatable wall-clock benchmarks of `seda-routing plan --stage route`.
- **Placer** (`seda-routing-place`): simulated annealing on weighted netlist HPWL plus a displacement
  regularization term (`--place-displacement-weight`, default 0.05 per mm moved) so deliberate
  layout structure is not scrambled for a small wire-length gain. Per-net HPWL multipliers
  (`--net-weight NET=W`, repeatable; or `project.json` `placement.net_weights`, merged with
  the CLI winning per net) keep critical nets short, e.g. `--net-weight RF=4.0
  --net-weight CLK=3.0`; rules `notes` record the effective weights. Hard constraints: courtyard
  polygon gap, board outline/cutouts, 3D body collision, optional height limit, and fixed
  anchors (KiCad locked footprints + `--fixed`). The original placement is always the baseline:
  pure HPWL never gets worse.
- **Rules** (`seda-routing-core::rules`): IPC-2221 width for power nets, Hammerstad-Jensen /
  stripline estimate from the stackup for impedance targets (microstrip includes the
  finite copper thickness correction to effective width), netclass width/clearance, and
  overrides. `.kicad_pro` `net_settings.netclass_patterns` (KiCad glob wildcards `*`, `?`,
  `[...]`, first match wins) and explicit `netclass_assignments` are resolved to per-net
  netclasses; the resolved class name is recorded in each rule's `source`. Neighbouring
  netclass clearances are honoured (the router and validator use
  `max(clearance_A, clearance_B)` against each other's copper), and `RuleOverride.layers`
  can restrict a net to named signal layers. `auto_diff_pairs: false` or
  `exclude_diff_pairs` disables/selects automatic `_P`/`_N` diff-pair detection;
  KiCad custom pads (`shape custom`) are parsed into exact copper unions from their anchor
  and `primitives` (`gr_poly`, `gr_line`, `gr_circle`, `gr_rect`, `gr_arc`; pad-local
  coordinates rotated by the pad orientation), used by router obstacles, validation
  clearance and adjacent-pad copper-to-copper gap feasibility; unsupported primitives or
  unparsable pads are reported as approximate bounding rectangles.
  `<board>.kicad_dru` is loaded for the electrical subset: constraints `clearance`,
  `track_width` (opt preferred, min/max clamped), `via_diameter`, `via_drill` / `hole_size`,
  `diff_pair_gap`, `diff_pair_uncoupled`, `length` and `skew` with conditions built from
  `A.*` and `B.*` `NetClass`/`NetName`/`Net`/`Type`/`Layer` (`*`/`?` glob values allowed),
  property-to-property comparisons such as `A.Layer == B.Layer`,
  `A.inDiffPair('pattern')` (auto-detected `_P`/`_N` pair membership), `&&`, `||`, `!` and
  parentheses. Layer-dependent conditions resolve to the copper layers where they hold;
  a rule applies only when that set covers every routing layer of the target net(s) (and
  both pair members for pair clearances), otherwise it is noted as skipped — partial-layer
  rules are never applied globally. Single-net rules apply to compiled rule
  width/clearance/via and are recorded as `dru:<rule>` sources; diff pair constraints
  resolve gap min/opt and max-uncoupled limits onto compiled `diff_pairs`; `length` rules
  add single-net `LengthGroup`s (`dru:<rule>:<net>`, min/max) and `skew` rules add a group
  of the matched nets with `max_skew_mm` (`dru:<rule>`); `B.*` pair conditions on
  `clearance` resolve to per-net-pair clearances used by router and validator via
  `RouteRules::clearance_between` (max of both netclass clearances and pair overrides).
  `(layer outer|inner|"F.Cu")` filters resolve to copper stack indices. Area/fromTo/fromTree
  conditions and other unsupported forms are skipped with one concise warning (never
  silently guessed).
  Conflicts and assumptions are reported in `notes`, never silently resolved. An
  `impedance` requirement (`net`, `layer`, `target_ohm`, optional `tolerance_pct` default 10,
  optional stackup overrides `dielectric_height_mm` / `dielectric_er` /
  `copper_thickness_mm`) compiles to an exact impedance-derived width and restricts the
  net to that target signal layer (router honours `RouteRule.layers`); multiple targets on
  one net keep the wider target with a note, and plane-layer targets stay reference-only.
  Stackup overrides feed single-ended Z0, differential Zdiff, delay estimation and
  validation for that net/layer; supplying both height and Er removes the assumed-stackup
  warning for that requirement. Width changes from
  power/override rules are noted and checked by validation. Per-net `max_vias` and
  `max_layer_transitions` can be set through `overrides` (Phase 1 counts through vias).
  Optional
  `length_groups` (`nets`, `min_length_mm`, `max_length_mm`, `max_skew_mm`, optional
  `max_skew_ps` for stackup-dependent electrical delay skew) are tuned and checked
  against per-net routed lengths/delays; shorter/faster nets receive 45-degree chamfered
  octilinear meander bumps in free grid cells (post-route tuning; delay tuning measures
  actual stackup-dependent delay after each meander and keeps geometric length/skew limits
  satisfied), and any remaining violation is reported by the validation
  `length_groups` check. Differential pairs (`diff_pairs`: `name`, `p_net`, `n_net`, optional
  `gap_mm`, `max_skew_mm`; pairs ending in `_P`/`_N` are auto-detected unless
  `auto_diff_pairs: false` or `exclude_diff_pairs` excludes them) use
  follow-the-leader routing: P is routed first at higher priority, then N treats P's copper as
  hard-blocked at the resolved gap and receives a cost discount on free cells parallel to P
  at the grid-snapped pair spacing. `gap_mm` is raised to the larger netclass clearance when
  smaller so DRC stays clean; `max_skew_mm` adds an automatic geometric length group and
  optional `max_skew_ps` adds an automatic delay group (both tuned by the meander step,
  with delay computed from stackup Er/width and via delay). Optional `max_uncoupled_mm`
  limits routed length without a parallel partner segment within the mating band
  (checked in `diff_pairs` validation). The follower also receives a via-cost discount on free cells beside the
  partner's vias (snapped pair spacing) so layer transitions stay coupled/symmetric, and a
  per-cell partner-distance penalty (multi-source BFS band from the partner centerline;
  moves farther than the ideal pair spacing add 0.35 cost per extra cell) to keep N close
  to P around obstacles. This is pair-aware follower routing, not a simultaneous coupled
  2-net A*.
- **Validation** (`seda-routing-validate`): connectivity union-find over pads/tracks/vias, planned
  copper clearance/width/edge/keepout audit, fixed-footprint invariant, plus electrical.
  Saved zone fill islands (`Zone.filled`) are parsed from `filled_polygon` and modelled as
  copper nodes in connectivity, so split planes and unfilled islands fail instead of being
  trusted from the zone outline (outline-only boards keep the legacy pour assumption).
  A route plan replaces existing copper of its `replaced_nets` (or, for older plans without
  the list, the nets in tracks/vias) matching apply, so incremental and full re-route plans
  are validated against exactly the copper that apply would produce; other nets such as
  stitch-only via nets keep their existing copper. `pad_entry` stub tracks are accepted down
  to the board minimum track width; `power_width` checks the trunk routing, not pad-entry
  stubs. Planned vias are checked for a valid contiguous copper-layer span (through, blind,
  buried or microvia) and a minimum annular ring (`(diameter - drill) / 2`); via-to-pad
  copper clearance only applies to pads sharing a layer with the via (blind/microvias do
  not see copper on unspanned layers); microvias are
  validated by positive geometry + annular ring + exactly two adjacent layers instead of
  the through-via netclass minimum size; `apply` uses the plan via `kind` (`micro` ->
  microvia, `blind`/`buried` or a partial layer span -> blind/buried, otherwise through)
  and sets the layer pair from the via span. The validation report includes a `via_in_pad`
  check that flags any final via whose drill hole overlaps SMD pad copper on a shared layer
  (solder-wicking risk), unless `RouteRules.allow_via_in_pad` is enabled.
  **Blind/buried/micro via routing:** `--microvias` (MCP `microvias`) permits
  adjacent-layer `ViaKind::Micro` transitions with lower transition cost (`microvia_cost_factor`
  default 0.75; optional `--microvia-diameter` / `--microvia-drill`, derived from the net
  rule otherwise); `--via-pairs "F.Cu:In1.Cu,B.Cu:In3.Cu"` (MCP `via_pairs`) permits
  explicit blind/buried layer-pair transitions with cost factor 0.9 and emits `Blind`/
  `Buried` vias spanning those layers. Microvias use accurate layer- and radius-aware
  obstacle masks: static board copper per layer and dynamic router-owned copper per layer
  are rasterized with the smaller microvia radius only on the two spanned layers, plus a 2D
  microvia edge/hole/keepout mask. Blind/buried pair transitions use the same accurate
  layer/radius-aware approach with the rule via size: static and dynamic copper masks are
  checked only across the pair's spanned signal layers, while a shared 2D edge/hole/keepout
  mask covers foreign drills. Same-net via-hole exclusion uses each placed via's actual
  drill: rule-drill candidates (through/blind/buried) share one exclusion mask, while
  adjacent-layer microvia candidates use a tighter mask with the microvia drill; planned
  validation remains the final guard.
  **Via-in-pad prevention (reflow solder wicking):** by default the router blocks via
  placement wherever a via drill hole would overlap same-net SMD pad copper on a shared
  layer (through mask plus per-layer microvia/blind/buried masks, auto-stitching candidate
  legality, and rescue/cleanup passes reuse the same options). Validation adds a
  `via_in_pad` check on the final copper set (existing + planned vias) and fails with
  itemized via coordinates, net and pad ids. `--allow-via-in-pad` (MCP
  `allow_via_in_pad` on plan/optimize/verify; persisted as `RouteRules.allow_via_in_pad`)
  opts in only for filled/capped via processes; `seda-routing verify --allow-via-in-pad` accepts an
  existing board using them. See also KiCad DRC / Gerber pre-flight for final sign-off.
  **Plane-void-aware critical routing:** impedance and differential-pair nets avoid grid
  cells whose adjacent designated plane layer has no zone copper (saved fill islands when
  present, outline fallback, keepouts void), using a cached per-layer coverage mask;
  disable with `--no-avoid-plane-voids` (MCP `avoid_plane_voids: false`).
  Clearance against custom pads uses the exact union of primitive shapes (segment-to-shape
  distance), and width feasibility uses copper-to-copper pad gaps so disjoint custom pad
  fingers are not treated as one bounding box.
  checks: `impedance` (target layer match and actual-width Z0 within tolerance from the
  stackup), `power_width` (track width not below the recorded IPC-2221 requirement),
  `impedance` also covers differential targets with an approximate edge-coupled
  microstrip/stripline Zdiff model (width solved for the target differential impedance at
  the resolved pair gap; simultaneous coupled routing is still not implemented),
  `via_limits` (`max_vias` / `max_layer_transitions`), `diff_pairs` (routed tracks,
  layer-set, via-count and trace-width symmetry, partner-via proximity <= 2.0 mm,
  minimum P/N edge gap >= pair gap, optional maximum uncoupled length, max skew),
  `length_delays` (`max_skew_ps` using
  stackup-dependent propagation delay per layer/width plus through-via delay),
  `reference_planes` (high-speed / diff-pair nets must have an adjacent plane layer whose
  zone copper covers the whole track path — sampled every 0.5 mm, detecting plane splits,
  zone voids and keepouts; saved zone fill islands (`filled_polygon`) are used when present
  and the outline is the fallback for unfilled boards; a plane layer with no zone geometry
  is treated as solid; vias on
  those nets need a plane-net return/stitching via within 2.0 mm when plane-net zones are
  known),
  `power_integrity` (optional `max_voltage_drop_mv` with conservative total track+via
  resistance, plus aggregate via current capacity from drill/plating at the configured
  temperature rise), `crosstalk` (victim-net `max_parallel_mm` against other nets within
  `spacing_mm`, default 3W edge gap = 2x victim width; the router also applies a soft
  per-cell penalty on victim paths inside that aggressor spacing band so it separates
  or crosses instead of running alongside), and
  `neck_down` now fails when a
  protected net (impedance target, power current, or diff-pair member) is thinned.
  `check_planned_clearance` also uses the stricter of the two connected nets' netclass
  clearances. Auto and
  global neck-down rescue/cap skip protected nets. KiCad DRC remains the final authority;
  differential impedance uses an approximate engineering model (not a field solver), and
  delay/IR-drop/via-capacity values are engineering estimates from the
  available stackup (assumed Er=4.5 and 25 um via plating when data is missing).

## Workspace

```
crates/seda-routing-core/      Board3D model, 2D copper geometry, 3D body collision, rule compiler
crates/seda-routing-kicad/     .kicad_pcb reader, .kicad_pro loader, STEP bbox, netlist, kicad-cli
crates/seda-routing-place/     simulated-annealing placer
crates/seda-routing-route/     3D multi-layer negotiated-congestion router
crates/seda-routing-validate/  in-engine validation
crates/seda-routing-cli/       `seda-routing` binary (embeds scripts/apply_plan.py)
scripts/apply_plan.py  pcbnew commit script, embedded into the binary at build time
scripts/bench_router.py repeatable route benchmark (wall time + RouteStats.timings)
```

## External project config & skill packs (`.seda-routing/`, no rebuild needed)

Put a `.seda-routing/` directory next to the board (or in any ancestor up to four levels):

```
.seda-routing/
  project.json            # project defaults (CLI flags always win)
  rules/requirements.json # normal Requirements JSON referenced by project.json
  skills/index.json       # { "skills": [ { "id", "version", "file" } ] }
  skills/<id>.json        # declarative skill packs (schema "seda-routing-skill/1")
```

- `project.json` (`schema: "seda-routing-project/1"`): `requirements_file`, `skills_index`
  (default `skills/index.json`), `plane_layers`, `fixed`, `placement`
  (`displacement_weight`, `margin_mm`, `max_height_mm`, `iterations`, `net_weights` map
  `{ "RF": 4.0 }`) and `routing`
  (`grid_mm`, `route_passes`, `attempts`, `via_cost`, `soft_penalty`).
- **Precedence**: explicit CLI argument > `.seda-routing/project.json` > built-in default.
  `--rules` bypasses requirements/skills and uses the rule table as-is.
- Skill pack: `id`, `version`, `applies_to` (`layers` exact or `layers_in` list; skipped
  automatically when it does not match the board's copper layer count), `rules`
  (`power`, `impedance`, `overrides`, `length_groups`, `diff_pairs`, `plane_layers`) and
  `checks` (`min_track_width`, `min_clearance` floors; unknown check types are reported in
  `notes`). Skill rule entries are merged after the requirements file in index order and are
  compiled by the same rule compiler.
- Applied skills are recorded in every rule table (`applied_skills`: id, version, file,
  SHA-256) so plans are reproducible; `seda-routing rules` lists them and all merge/check notes.
- Example layout: `examples/seda-routing-config/.seda-routing/` (copy `.seda-routing` beside your board).
- A missing skills index simply means no skills; a missing skill file or bad schema is
  reported in `notes`/warnings instead of being silently ignored.

## Multi-strategy virtual routing — `seda-routing optimize`

```
seda-routing optimize board.kicad_pcb --grid 0.2 --out-dir plans-opt --objective completion
```

Runs several **virtual routing candidates in memory** against the unmodified board, validates
each, ranks them and writes the best plan (the board itself is never edited; apply is still a
separate `seda-routing apply --confirm` step).

- Candidate grid = `{full netclass width} ∪ --neck-caps` (default `0.3,0.25` mm) ×
  `--grids` (or `--grid` / project auto grid) × seeds (`--seed` plus `--seeds 2,3`) ×
  optional rescued variants (`--rescue`: fine-grid retry + neck-down rescue of remaining
  nets) × via costs (`--via-costs 12,30`, or the single `--via-cost`, default 12).
  `--auto-neck-down-all` applies the full-board global neck-down retry to each candidate that
  still has unrouted nets. Each
  candidate runs the normal router with its width cap (`max_width_mm`) and via cost and stores
  artifacts under `<out-dir>/candidates/<NN>_<name>/<stem>.rules.json|route.json|validation.json`;
  candidate names end with `_s<seed>`, `_r` for rescued variants and `_v<cost>` when more
  than one via cost is swept (e.g. `full_g0.200_s3_v30`).
- Per-candidate metrics: routed/unrouted nets, tracks, vias, length, `via_cost`, number of
  necked-down nets, width-loss (mm²), hard-check status (all checks except
  connectivity/unrouted) and full validation status.
- **RF / critical-net workflow:** anchor RF connectors/ICs with `--fixed REF,...` (or KiCad
  locked footprints), emphasize critical nets during placement with
  `seda-routing plan --stage place --net-weight RF=4`, and sweep via cost with
  `seda-routing optimize --via-costs 12,30 --objective vias` (or `completion`). Higher via cost
  reduces vias and detours less but may leave one extra unrouted net in dense 2-layer boards;
  the sweep reports both candidates so the trade-off is explicit.
- Ranking (`--objective`):
  - `completion` (default): hard-ok → fewer unrouted → fewer necked-down nets → fewer vias →
    shorter length
  - `width`: hard-ok → zero necked-down nets first → fewer unrouted → fewer vias → length
  - `vias`: hard-ok → fewer unrouted → fewer vias → fewer necked-down nets → length
- Outputs: best `<stem>.rules.json/.route.json/.validation.json` at `<out-dir>` (directly
  usable with `seda-routing apply`) plus a JSON summary (stdout) with all candidates and the best
  choice. Exit 0 when the best plan passes validation.
- Candidates are independent virtual routings and are evaluated **in parallel** with Rayon;
  writing and ranking stay in deterministic order.
- Example (2-layer `interf_u`, `--grid 0.2 --seeds 1,3 --attempts 1 --passes 12`, Ryzen 7
  8845HS, after the P0 pad/zone/hole fixes): the `w0.250` candidates reach **110/110 nets**
  with seed 3 (339 tracks, 139 vias, validation OK, 26 s single attempt); seed 2 candidates
  reach 109/110 (`w0.300`). The optimal seed shifts when the obstacle field changes, which is
  why `--seeds` and `seda-routing optimize` exist.
- Example (4-layer `interf_u`, `--grids 0.15 --neck-caps 0.25 --seeds 2 --rescue
  --attempts 1 --passes 12`): 8 candidates run in parallel; `full_g0.150_s2` → **110/110,
  48 vias, neck_nets 0, validation OK**; `w0.250_g0.150_s2` → 110/110 with 27 vias but all
  110 nets necked-down. Objective `completion` prefers the full-width plan (fewer necked-down
  nets); total 97 s.

## Report, auto neck-down, height fallback

- `seda-routing report <board> [--plans DIR] [--out report.md] [--drc]`: Markdown before/after report
  from `<stem>.placement.json/.route.json/.validation.json` (placement HPWL change, routing
  metrics, unrouted reasons with notes, longest nets, validation table, optional kicad-cli DRC
  summary of the on-disk board).
- `seda-routing plan --auto-neck-down`: after normal full-width routing, still-unrouted nets are
  retried at a floor of 60 % of the netclass width (min 0.15 mm, snapped to 0.05 mm; 0.40 →
  0.25 mm) without needing `--neck-down-width`. This is a rescue of remaining nets (plan
  validation accepts the floor and reports them in `neck_down`); global capping from the start
  is still `--neck-down-all` + `--neck-down-width`.
- `seda-routing plan --height-map heights.json`: JSON map `{"REF": height_mm}` fills footprint 3D body
  heights for parts without a readable STEP model (source recorded as `height_map`), so
  placement 3D collision / `--max-height` can use them.

## Dedicated MCP server — `seda-routing mcp`

```
seda-routing mcp        # MCP server on stdio (newline-delimited JSON-RPC 2.0, tools capability)
```

The MCP server is built into the single-file executable (no Python/Node runtime) and wraps
the same CLI internally, so MCP and CLI results are identical. Nothing is written to stdout
except protocol messages; logs go to stderr.

| Tool | Purpose |
|---|---|
| `seda_routing_inspect` | Board outline, copper stack, locked/fixed parts, 3D heights, optional schematic netlist parity |
| `seda_routing_rules` | Compile netclass/`.seda-routing`/skill/power/impedance/override/diff-pair/length rules + notes |
| `seda_routing_plan` | Virtual placement/routing plan (never edits the board): stage, requirements/rules, grid, passes, attempts, placement `net_weights`, neck-down, fine-retry, PTH transitions; blocks via-in-pad by default (`allow_via_in_pad` opt-in), supports microvias/via-pairs and incremental `include_nets`/`exclude_nets` |
| `seda_routing_optimize` | Multi-strategy virtual routing (width caps × grids × seeds × rescue × auto_neck_down_all × via costs) ranked by objective |
| `seda_routing_verify` | In-engine checks (via-in-pad, connectivity, clearance/width, length groups, neck-down) + optional netlist + KiCad DRC; `allow_via_in_pad` accepts filled/capped via boards |
| `seda_routing_apply` | Apply placement/route plans to the real `.kicad_pcb`; requires `confirm=true`; optional `verify` for post-apply DRC + rollback and `clean_islands` |

Example MCP client entry (OpenCode `mcp.servers`, already added to the local config):

```jsonc
"seda-routing": {
  "type": "local",
  "command": ["C:\\MCP\\sEDA-Routing\\target\\release\\seda-routing.exe", "mcp"]
}
```

Typical flow: `seda_routing_inspect` → `seda_routing_rules` → `seda_routing_plan`/`seda_routing_optimize` → `seda_routing_verify`
→ `seda_routing_apply` (confirm=true). The MCP `initialize` response includes concise `instructions`
for external clients, and the local `seda-routing` skill documents the external-program contract:
plan-only boundary, `replaced_nets`/via-kind import semantics, via-in-pad prevention
(`allow_via_in_pad` only for filled/capped vias), microvia/blind-buried options, `.kicad_dru`
support, and validation/manufacturing gates.

## 3D viewer — `seda-routing serve` (embedded WebGL, offline, single file)

```
seda-routing serve board.kicad_pcb --plans plans --port 8765
```

The HTML/JS/WebGL viewer is embedded in the executable (`include_str!`), so no assets,
browser plug-ins or network access are needed; the default browser opens automatically
(`--no-open` disables it). `--plans <dir>` loads `<stem>.placement.json`,
`<stem>.route.json` and `<stem>.validation.json` (omitted files are simply not shown).

- **Smooth motion**: orbit drag with damped/inertial camera (exponential smoothing every
  frame), smooth wheel zoom, auto-rotate, Top/ISO presets, double-click reset; layer
  explosion and routing reveal are animated with easing.
- **GPU buffer caching**: vertex buffers are rebuilt/uploaded only while geometry actually
  changes (layer explosion, route reveal, layer toggles, net filter, ratsnest/box toggles);
  once settled, orbiting/zooming only updates the MVP uniform, so the GPU redraws cached
  buffers at 60 fps without per-frame JS geometry work.
- **3D representation**: copper layers are translucent plates in a Z stack whose spacing is
  controlled by the "레이어 분리" slider; tracks are flat ribbons on their layer plane; pads are
  layer-coloured polygons; through vias are vertical gold pillars spanning the stack;
  components are wireframe boxes extruded from the STEP body height (top/bottom side aware,
  locked footprints green); the board outline is a wireframe prism.
- **Route plan playback**: planned tracks are revealed progressively (play/pause, timeline
  slider, ~4 s ease-in-out on load), vias appear with the plan; unrouted nets are drawn as red
  ratsnest in 3D, with an optional faint all-net ratsnest.
- **Copper zones & keepouts**: zone polygons are drawn as translucent tints on their layers
  (keepouts in red) with outlines; pads use their own layer colour per copper layer; planned
  tracks are tinted lighter than committed copper.
- **Net highlight**: type a net name (datalist from the board) to light that net's pads,
  tracks, vias and zones in yellow and dim everything else to 12 % opacity.
- **Panels**: layer visibility toggles with colours, board summary, plan stats (routed nets,
  unrouted, tracks/vias, length, grid/passes, placement HPWL) and the validation check list.
- API: `GET /` (viewer) and `GET /api/state` (board + plans JSON, re-read from disk on each
  request so refreshing picks up new plans). Server binds `127.0.0.1` only; `--port 0` lets
  the OS pick a free port and prints the bound URL.

## Build (single file)

Requirements: Rust stable (MSVC toolchain on Windows). No Python/maturin is needed to build.

```
cargo build --release
```

The result is `target/release/seda-routing.exe` (Windows) or `target/release/seda-routing`. The workspace
`.cargo/config.toml` links the MSVC C runtime statically so the executable needs no VC++
redistributable. The apply script is embedded with `include_str!`, so no files need to be
copied next to the binary. `discover_kicad_cli` checks `KICAD_CLI`, `PATH`, then KiCad install
roots newest-first (11.0, 10.0, 9.0).

### Windows installer (Inno Setup 6)

Requirements: Inno Setup 6 (`ISCC.exe`) on the build machine. Build the release binary and
installer with:

```
powershell -ExecutionPolicy Bypass -File scripts\make_installer.ps1
```

(`-SkipBuild` reuses `target\release\seda-routing.exe`; `-ISCC PATH` overrides compiler discovery.)
Outputs (under `dist\`, git-ignored):

- `sEDA-Routing-Setup-<version>-x64.exe`
- `sEDA-Routing-Setup-<version>-x64.exe.sha256`

The installer is a Windows x64 package (Windows 10+, administrator required) with Korean and
English setup UI and installs by default to **`{commonpf}\SYUBEA\sEDA-Routing`**
(`C:\Program Files\SYUBEA\sEDA-Routing`), containing `seda-routing.exe` and `README.md` plus the
uninstaller. Options:

- `modifypath` (checked by default): adds the install directory to the system `PATH` so `seda-routing`
  and sEDA (`find_routing_bin`) can find it; uninstall removes exactly that entry. Restart open
  terminals/apps (including sEDA) after installing to pick up the new `PATH`.
- Start Menu folder `SYUBEA\sEDA-Routing`: README shortcut, Command Prompt in the install
  dir, and Uninstall.

Uninstall removes only the installed files/shortcuts/registry entries and the PATH entry; it
does not touch projects or plans outside the install directory.

## KiCad support

- **KiCad 10.0.9**: tested end-to-end on this machine (board parsing, netlist export,
  `kicad-cli` DRC 10.0.9, `pcbnew` apply/refill).
- **KiCad 11**: forward-compatible, tolerant parser and CLI discovery
  (single-name `(net "GND")` and legacy `(net N "GND")`, `property`/`fp_text`, unknown tokens
  ignored). Covered by a synthetic KiCad-11-style fixture test. A KiCad 11 binary is not
  installed on this machine, so real KiCad 11 execution is not yet verified.
- **KiCad 9**: same tolerant parsing path.
- **sEDA compatibility**: sEDA-generated KiCad mirrors reference nets as numeric
  code-only `(net 4)` in tracks/vias/zones; the parser resolves these through the board
  net table (falling back to the atom for KiCad 11 single-name nets), so sEDA `route`
  (plan / optimize / incremental / joint) validates and imports with `seda_routing_exit_code = 0`.

## Usage

```
seda-routing doctor
seda-routing inspect board.kicad_pcb --schematic board.kicad_sch
seda-routing rules   board.kicad_pcb --requirements examples/requirements.example.json --out board.rules.json
seda-routing plan    board.kicad_pcb --stage all --rules board.rules.json --schematic board.kicad_sch \
             --fixed BUS1,J1 --out-dir plans --grid 0.2 --route-passes 12 --seed 1
seda-routing verify  board.kicad_pcb --rules board.rules.json --placement plans/board.placement.json \
             --route plans/board.route.json
seda-routing apply   board.kicad_pcb --placement plans/board.placement.json --route plans/board.route.json --confirm
seda-routing verify  board.kicad_pcb --schematic board.kicad_sch --drc --out verify.json
seda-routing dump    board.kicad_pcb --out board3d.json
seda-routing serve   board.kicad_pcb --plans plans --port 8765
```

- `plan` never writes the board. It writes `<stem>.rules.json`, `<stem>.placement.json`,
  `<stem>.route.json`, `<stem>.validation.json` and prints a summary. Exit code 2 means the
  plan was produced but validation is not fully passing (for example unrouted nets).
  If `--stage` is omitted, unrouted boards default to `all` while boards that already
  contain tracks/vias default to `route` only (no implicit placement moves).
  `seda-routing optimize --no-skip-existing` evaluates re-routing all existing copper (old copper
  of selected nets is ignored as fixed obstacles and replaced on apply); without it,
  candidates skip already-routed nets and print a note. The optimize summary includes a
  `comparison` block (existing copper on the plan's replaced nets vs the best candidate:
  routed/unrouted nets, vias, tracks, length, deltas, `existing_better` and
  `recommendation: candidate_improves_existing | keep_existing_or_review_candidates`
  using the same objective ranking) and prints the comparison on stderr, so optimizing an
  already-routed board clearly shows whether a candidate actually beats the existing
  routing before `apply`.
- **Incremental / net-targeted routing**: `--include-nets "VBAT*,USB*"` / `--exclude-nets`
  (comma-separated exact names or glob patterns, also MCP `seda_routing_plan` / `seda_routing_optimize`)
  select nets to (re-)route. Matching nets replace their existing copper in the plan even
  when existing copper is normally skipped, while every other net's copper is preserved;
  `apply` reports `replaced_nets` and `planned_nets` so the patch can be reviewed per net.
  ```
  seda-routing plan     board.kicad_pcb --include-nets "VBAT*,USB*" --out-dir plans-inc
  seda-routing optimize board.kicad_pcb --objective vias --include-nets "VBAT*,USB*" \
                --grids 0.10,0.12,0.14 --seeds 1,2 --neck-caps 0.25,0.2 --rescue \
                --out-dir plans-opt
  ```
  `--exclude-nets` skips matching nets entirely (e.g. an unroutable RF net during a full
  candidate sweep). The route stats record `nets_skipped_filter` and plan warnings record
  the effective selection.
- **Automatic return/stitching vias**: when plane layers and plane-net zones exist, the
  router adds a legal plane-net via within 2.0 mm of every impedance / differential-pair net
  via lacking one (reported as `auto stitching: N plane return via(s) added` in plan
  warnings); `--no-stitch-vias` disables it. Since the plane net is not in `replaced_nets`
  for incremental plans, its existing copper is preserved and only the new via is added.
- **Dense-board parameter sweeps**: the automatic grid is half the finest
  `width + clearance`, clamped to 0.10-0.25 mm (0.14 mm for a 0.15/0.12 mm Default class,
  including 0.4 mm-pitch QFN boards). For very dense QFN/USB-C regions sweep
  `--grids 0.10,0.12,0.14`, several `--seeds`, `--rescue` (fine-grid + neck-down rescue)
  and `--via-costs 12,30` with `--objective completion` or `vias`; every candidate is
  validated and ranked, and candidate directories keep all artifacts.
  `--soft-pad-escape` (experimental, off by default; MCP `soft_pad_escape`) allows a
  congestion pass to use soft (router-owned) pad-escape anchors when a dense pad has no
  hard-free anchor, so rip-up/repair can resolve the conflict; on the AR1400X 4-layer
  board it improved full re-route 71/74 -> 72/74 at ~3x runtime (131 s vs 43 s), so it is
  opt-in for dense QFN boards.
- `--plane-layers In1.Cu,In2.Cu` reserves layers as planes (excluded from signal routing).
- `--grid` selects the routing grid (default: half the finest width+clearance, clamped to
  0.10-0.25 mm). Finer grids route more nets but cost memory/time.
- Experimental tuning flags (off by default; measured on the 2-layer `interf_u` benchmark):
  `--grid-offset-cells X,Y` shifts the grid lattice in cell fractions (0.5 shifts gave
  104-106/110 vs 108/110), `--direction-penalty P` penalises moves perpendicular to a layer's
  preferred direction (1.12/1.3 gave 107/106/110 vs 108/110). Both are available for board
  specific experiments but the defaults (0,0 and 1.0) remain best.
- `--fine-retry` (off by default): after routing, treats the kept plan copper as board
  copper and retries only the still-unrouted nets on a half-size grid (fine-pitch escape /
  narrow edge channels). On the 2-layer `interf_u` benchmark it rescued 0 of the remaining
  2 nets because the coarse channels are already at the clearance-limited capacity; it adds a
  few seconds only when nets remain unrouted.
- `--neck-down-width W` (off by default, mm): after routing, retries still-unrouted nets at
  width `W` (missing net rules set to `W`, kept copper as obstacles). The effective floor is
  `max(W, board minimum track width)`; the plan rules file stores `neck_down_width_mm`, the
  validator accepts tracks down to that floor, and a `neck_down` validation check lists every
  net using tracks thinner than its netclass width (never fails by itself). On 2-layer
  `interf_u` it rescued 0/2 nets (0.25 mm is still too wide for the 0.8 mm coarse-lattice
  channels); `seda-routing verify` needs `--neck-down-width` when rules are recompiled instead of
  loaded with `--rules`.
- `--neck-down-all` (with `--neck-down-width W`): applies the width cap to every net from the
  start instead of only retrying missing nets. On 2-layer `interf_u` (0.2 mm grid, 12 passes,
  seed 2, 1 attempt) this routes **110/110 nets** (328 tracks, 128 vias, 0 unrouted, 28 s;
  plan validation OK with the `neck_down` check listing all 110 nets at 0.250 mm vs 0.400 mm
  netclass). After apply, KiCad DRC reports 0 unconnected, 0 clearance/short/hole errors and
  4 baseline `starved_thermal` zone errors. **Electrical caution:** every net's tracks are
  thinner than the netclass width, so verify current capacity/impedance; keep power nets wide
  by authoring per-net widths in requirements/rules instead of a global cap.
- `--auto-neck-down-all` (off by default; plan and optimize; MCP `auto_neck_down_all`): when
  nets remain unrouted after normal routing/rescue, retries a full-board route with a global
  neck-down
  cap starting at the auto floor (60% of the default netclass, min 0.15 mm) and stepping
  down to the board minimum track width; protected nets (impedance / power-current / diff
  pair) keep their full width. A candidate replaces the current plan only when it has fewer
  unrouted nets (then fewer vias, then shorter length), and the rules file is rewritten with
  the selected `neck_down_width_mm`. On the AR1400X 4-layer board full re-route
  (`--no-skip-existing`, 30 passes, seed 1, 1 attempt, XTAL pair excluded): normal route
  71/74; candidate 0.150 mm 67/74; candidate 0.100 mm **74/74 nets, 0 unrouted, 442 tracks,
  170 vias, grid 0.110 mm, plan validation OK** in 117 s wall. Thin global neck-down trades
  electrical margin for completion: inspect the `neck_down` validation report and keep
  power/controlled-impedance nets protected via requirements.
- `--pth-transitions` (off by default, experimental): a net may change layers for free inside
  its own through-hole pads (existing plated hole, no new via). On 2-layer `interf_u` seed 2
  it cut vias from 110 to 104 and still passed the planned clearance/connectivity audit, but
  completion dropped from 108/110 to 106/110, so it stays opt-in.
- Planning skips nets that already have tracks/vias (`--no-skip-existing` re-routes them).
  Nets covered by copper zones are routed as normal tracks too, so connectivity never depends
  on a fragile pour; `--skip-zone-nets` leaves zone nets to the pour instead.
- `apply` requires `--confirm`. It verifies the SHA-256 board revision recorded in the plans,
  refuses to move fixed footprints, replaces old copper only for nets of moved footprints and
  for nets present in the route plan, adds the planned tracks/vias, refills zones, writes to
  a local staging file, reloads it to check fixed footprints and placement, backs up the
  original (`*.bak-YYYYMMDD-HHMMSS`) and atomically replaces it. On any error the original
  board is untouched. When a placement plan is applied, visible reference designators are
  checked against pads, other footprint graphics/text and board silkscreen text; a colliding
  designator is moved to the nearest free position around its footprint (above, below, left,
  right, corners) and left unchanged if none is free. `seda-routing apply --verify` runs `kicad-cli`
  DRC immediately after applying; if errors, unconnected items or schematic parity issues
  remain, the backup is copied back over the board (`rolled_back: true`, exit 2) and the
  report includes the DRC summary. The apply report always includes `zone_fills` per zone
  and layer (`outlines` / `islands`) and `zone_island_count` from KiCad's filled polygon
  cache. `--clean-islands` (MCP `clean_islands: true`) sets every zone's island removal mode
  to `ALWAYS` before refilling so isolated copper islands are removed and reports
  `island_mode_updated`. Placement/route plan JSON files with a UTF-8 BOM are accepted.
- `verify --drc` runs `kicad-cli pcb drc` on the **on-disk** board; use it after `apply`.
  Plan-level checks (connectivity/clearance of an unapplied plan) are done in memory.

## Validation performed on this machine

- `cargo test`: 82 tests passing (geometry, rules incl. microstrip thickness correction
  and netclass pattern matching, parser incl. synthetic KiCad 11 fixture and numeric-only
  `(net N)` code resolution, custom pad
  primitive transform/geometry and `.kicad_dru` layer/pair/diff-pair subset, via
  span/annular validation, microvia/blind transitions including layer-aware microvia
  obstacles, plane-void avoidance,
  real KiCad demo board, 2/4/6/8-layer routing, vias, keepouts, determinism, placement,
  length-delay meander tuning, symmetric diff-pair via preference, validator incl.
  single-ended/differential impedance, power,
  neck-down, via-limit, diff-pair, delay, reference-plane, power-integrity and crosstalk
  checks, MCP/serve smoke tests, config/skills).
- **Router performance passes (2026-12-27, Ryzen 7 8845HS, release build, identical outputs):**
  - 2-layer `interf_u` stripped (grid 0.2 mm, 12 passes, seed 2, 1 attempt, full width):
    106/110 nets, 339 tracks, 146 vias, 5292.4 mm; selected-attempt time 34.9 s →
    **~16.4–17.2 s** (obstacle profiling 13.3 s → ~2.1 s; A* passability uses the owner grid
    alone, the hot loop drops bounds checks and repeated layer/row offset arithmetic,
    zero-history searches skip history loads via a const generic, and the heuristic uses
    precomputed goal offsets; A* soft searches remain the bottleneck).
  - 2-layer `interf_u` `--neck-down-width 0.25 --neck-down-all` seed 3: 110/110,
    339 tracks, 139 vias, 5547.4 mm, validation OK; wall time 27.5 s → **~13–14 s**
    (attempt ~12.2–12.9 s).
  - 4-layer `interf_u` (grid 0.15 mm, 12 passes, seed 2, 1 attempt): identical 109/110 result,
    wall time 42.1 s → **~19–21 s** (attempt 18.7–20.0 s, load dependent).
  - 3 parallel attempts (2-layer, grid 0.2, 12 passes, seed 1, full width): 107/110 selected,
    wall ~20.6–20.8 s (selected attempt 16.4 s, whole call `total_ms` 19.9 s).
  - Stage timings are recorded in every new `route.json`; older plan files load with zero
    timings (serde default). Rejected experiments: f32 heuristic (faster on seed 2 but
    regressed the neck-down benchmark to 109/110), a custom 4-ary heap (slower than
    `BinaryHeap`), interior-neighbour unrolling (slower), and a hard-search reachability
    precheck (no net gain).
- KiCad 10.0.9 demo boards copied to a temporary directory, tracks stripped, routed with
  `seda-routing`, applied with `seda-routing apply`, checked with `kicad-cli pcb drc`:
  - 2-layer `ecc83-pp`: DRC 0 errors, unconnected 0 (standing demo warnings only).
  - 4-layer `interf_u` variant (grid 0.15 mm, 12 passes, attempts default 3): 110/110 nets
    routed, 48 through vias (7 saved by cleanup), 0 unrouted, plan validation OK, 76 s; after
    apply DRC has 0 clearance/short/hole/unconnected findings, with 1 `starved_thermal` error
    of the kind already present on the stripped demo baseline.
  - 2-layer `interf_u` variant (grid 0.2 mm, 12 passes): seed 2 single attempt 108/110 nets
    (up from 102/110 before the congestion work; recursive rip-up chain placed 3 additional
    nets), 110 vias (5 saved by the two-pass cleanup), 5031 mm routed length, 26 s; the
    remaining 2 are listed in `unrouted[]`, plan clearance/width audit passes, and the
    legalization phase never leaves overlapping copper. With `--attempts 3` (seed 1) the
    three attempts run in parallel: 64.6 s wall time (roughly half of the sequential run),
    same 108/110 / 110 vias / 5031 mm best plan.
  - Differential pair test (`A_P`/`A_N`, gap 0.2 mm, max skew 0.4 mm, grid 0.2 mm): follower
    runs on the preferred row beside P (snapped 0.6 mm centre spacing), planned clearance
    audit empty, auto length group and skew tuning pass.
  - Length tuning on 2-layer `ecc83-pp`: length group `U1A-K` (12.50 mm) / `P4-P1`
    (13.04 mm) with `max_skew_mm: 0.2` → router inserted a 0.50 mm meander into `U1A-K`;
    validation OK, applied board KiCad DRC: 0 errors, 0 unconnected, no dangling tracks.
  - Placement + routing on `interf_u` (placement seed 3, 4000 iterations, 0.2 mm grid,
    10 passes, 2 attempts): placement HPWL 6883 → 5986 mm with displacement sum 262 mm (before
    regularization: 6157 mm and 390 mm displacement), 105/110 nets routed after placement
    (98/110 before regularization), fixed parts unchanged; applied + DRC: copper clearance/
    short errors 0, silkscreen overlap/over-copper errors 0 (13 before reference relocation),
    4 `starved_thermal` zone errors, unconnected items from the 5 unrouted nets.
  - 6-layer and 8-layer `interf_u` variants: all six/eight layers used; 8-layer applied and
    DRC checked with 0 error-severity violations (only footprint-library warnings).
  - Placement + routing with locked footprints (`BUS1`, `P1`, `G1`): fixed parts unchanged
    after apply; DRC copper errors 0; moving footprints moves silkscreen, so `silk_overlap` /
    `silk_over_copper` DRC findings appear until silkscreen is adjusted in KiCad.
- Known limits: the router is a grid router and can leave nets unrouted on dense boards
  (reported in `unrouted[]`, never hidden); coupled differential-pair routing, length
  matching, microvia routing uses adjacent-layer transitions only (no HDI stack-specific
  microvia span tables); `.kicad_dru` custom rules support the
  electrical/layer/Layer-condition/pair/diff-pair-gap/length/skew subset above
  (area/fromTo rules are skipped with a warning); zones are refilled and checked
  by KiCad DRC (the engine counts zone nets as connected through the pour, or uses saved
  fill islands when present); the placer does
  not adjust silkscreen, and its topology is HPWL-based, so proposals must be reviewed.
