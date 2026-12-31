# sEDA Reference

Detailed CLI reference, file formats, export details, validation history and known
limitations for sEDA 0.1.x. See [../README.md](../README.md) for the overview, screenshots
and quick start.

---

> Build 62 (v0.1.62) was a documentation/presentation build (GitHub-ready README,
> screenshots, LICENSE, packaged docs). Build 63 (v0.1.63) adds schematic functional
> blocks (`seda sch block ...`, SVG/PDF/Web frames, `seda_schematic_blocks` MCP tool).
> Build 64 (v0.1.64) adds a Windows installer (Inno Setup 6): `seda-<version>-setup.exe`
> installs to `C:\Program Files\SYUBEA\sEDA` with Start Menu/desktop shortcuts, an optional
> PATH entry and an uninstaller (`scripts/seda.iss`, `scripts/make_installer.ps1`).
> Build 103 (v0.1.103) improves schematic readability across the Web editor canvas and SVG/PDF drawings: Web wires get a dark halo + brighter `#3ddc84` stroke with larger junction dots, brighter/larger pin stubs/dots and pin number/name text, dark translucent rounded backgrounds behind symbol reference/value labels, and larger net-label dots with rounded background + colored border and bolder monospace text. SVG export separates pin label positions (number near the stub midpoint, name inside the body with a body-color halo), enlarges/brightens text (pin number 1.15 mm, pin name 1.05 mm, reference 1.8 mm, value 1.35 mm) with white/body halos (`paint-order="stroke"`), thickens wires/junctions/body/pin strokes, and draws net labels on white rounded pills with colored border + `[P]/[G]/[L]` markers. PDF schematic separates pin number/name positions, enlarges text, thickens strokes, adds white background behind references and rounded label pills with markers. New export test `schematic_svg_and_pdf_improve_pin_and_label_legibility` (189 sEDA tests); CLI `sch render`/`sch pdf` output checked (halo/pill/markers present). > Build 102 (v0.1.102) adds an explicit filled/capped via-in-pad process rule: new `design_rules.allow_via_in_pad` (serde default false, existing projects unchanged) makes the native `via_in_pad` DRC check pass with `N via hole(s) in SMD pads allowed (filled/capped via process)` (items suppressed) and forwards `--allow-via-in-pad` to sEDA-Routing in normal/optimize/place/joint/incremental route runs so the engine may intentionally place vias in SMD pads. Exposed via `board rules --allow-via-in-pad [BOOL]`, `update_rules` HTTP/action (`allow_via_in_pad` boolean), MCP `seda_board_rules` (`allow_via_in_pad`), AI proposal schema, and Web Rules checkbox `Allow filled via-in-pad`; 1 new ko/en/es label (772 keys, 33 rules). New unit test `via_in_pad_rule_accepts_filled_capped_via_process` (188 sEDA tests); CLI E2E verified rule parsing (flag/no-value/false), via-on-pad failing by default, passing with rule true, and `route --optimize` routing args containing `--allow-via-in-pad`. > Build 101 (v0.1.101) adds a native power-integrity DRC check `track_current_capacity`: optional `NetClass.max_current_a` (> 0) checks every track of the class against IPC-2221 capacity (`I = k * dT^0.44 * A^0.725`, external k=0.048, internal k=0.024, fixed 10 ?C rise, copper thickness from the board stackup or 0.035 mm default); violations report track id/net/layer/width, capacity, required current, layer side and copper thickness, and no-limit projects pass with `no max_current_a limits configured`. Exposed via `board netclass set --max-current-a`, `set_netclass` HTTP/actions/MCP (`max_current_a`), AI proposal schema, Web netclass form `Max current (A)` input and DRC datalist/check-name i18n; 2 new ko/en/es labels (771 keys, 33 rules). New unit test `track_current_capacity_uses_ipc2221_and_netclass_limit` (187 sEDA tests); CLI E2E verified default pass, 50 A limit fails 14 tracks (`capacity 0.88 A < required ...`), 0.01 A limit passes. > Build 100 (v0.1.100) improves PCB design/manufacturing quality with two new native DRC checks: `silkscreen_text` validates board silkscreen texts and visible footprint reference labels against the existing `design_rules.min_text_height`/`min_text_thickness` rules (default 0.8/0.06 mm; reports id/reference, layer, actual vs minimum), and opt-in `silkscreen_over_pad` (`design_rules.silk_pad_clearance_mm`, default 0 = disabled, older projects load unchanged) checks 5x7 bitmap silkscreen ink rectangles against exposed pad copper on the same outer side with rotation/mirroring matching the Gerber/STEP silk export, reporting text/reference, layer, gap, required clearance and pad reference/pin/net. Exposed through `board rules --silk-pad-clearance`, `update_rules` HTTP/action (`silk_pad_clearance_mm`), MCP `seda_board_rules` (`silk_pad_clearance`), AI proposal schema and the Web Rules form (`Silk to pad`), with DRC check names added to the datalist; 3 new ko/en/es labels (769 keys, 33 rules). New unit test `silkscreen_checks_detect_small_text_and_pad_overlap` (186 sEDA tests); CLI E2E verified default pass, tiny-text failure, pad-overlap failure at 0.2 mm and disabled pass at 0. > Build 99 (v0.1.99) expands the shared AI/CLI/Web/MCP edit-action whitelist to 33 action types in `actions.rs`: adds the schematic/zone deletions and edits that were previously only in the legacy HTTP command path (`remove_wire`, `remove_label`, `update_label`, `remove_junction`, `remove_nc`, `remove_symbol`, `remove_zone`, `move_footprints` with reference pre-validation before mutating) plus `add_board_text` (`text`, `x`,`y`, optional `layer`,`size`) and `update_routing` (validated via `apply_routing_patch`, `null` clears optional values, requires at least one routing field). AI `seda_propose_edit` and MCP `seda_apply_actions` descriptions and the REFERENCE whitelist/limitations were updated (all 33 types, `update_rules` documented with its 12 rule fields). New unit test `extended_actions_cover_schematic_zone_text_and_routing` (185 sEDA tests). > Build 98 (v0.1.98) adds safe routing cancellation: the Web loading overlay shows a **Cancel** button during `routeBoard` runs (`cancelActiveRoute` posts `/api/route/cancel` with the run id); `POST /api/route` maps a sanitized `run_id` to a temp cancel-flag file passed as `--cancel-file`, `progress::run_command` polls the flag and kills only the sEDA-Routing engine child while it runs, and `cmd_route`/joint/incremental check cancellation before importing or saving so the project stays untouched (`cancelled:true` result, "Routing cancelled" status, no result modal). Cancel flag files are removed when the stream ends (`CancelFileGuard`); 3 new ko/en/es labels (766 keys, 33 rules); run-id sanitization unit test (184 sEDA tests). > Build 97 (v0.1.97) adds engine-level routing candidate progress: `progress::run_command` runs the sEDA-Routing child with `SEDA_ROUTING_PROGRESS=1` and inherited stderr when `seda route --progress` is active, so `seda-routing optimize` emits `@@SEDA_PROGRESS@@` events per candidate (`stage:"engine"`, `current`/`total`, candidate label) straight through to `POST /api/route` and the Web overlay (`sEDA-Routing candidates {n}/{total}...` plus fallback `sEDA-Routing optimizing...`). 2 new ko/en/es labels (763 keys, 33 rules); progress-line unit test in sEDA-Routing (88 sEDA-Routing tests, 183 sEDA tests). > Build 96 (v0.1.96) adds live routing progress to the Web editor: new streaming endpoint `POST /api/route` spawns `seda route --progress` and forwards `@@SEDA_PROGRESS@@` stderr lines as NDJSON `progress` events plus periodic heartbeats and the final route `result`; `seda route` `--progress` emits stages `prepare`/`place`/`route`/`refine`/`incremental`/`import` (joint placement candidates and refinement evaluations include `current`/`total`). The loading overlay now shows an indeterminate bar, live elapsed timer, payload brief (grid/passes/attempts/candidates/refine/nets) and localized stage progress; Web `routeBoard` consumes the stream via `postRouteStream` (falling back to `/api/command` if `/api/route` is unavailable). 9 new ko/en/es labels (761 keys, 33 rules); `progress` module unit tests (183 sEDA tests). > Build 95 (v0.1.95) completes routing failure diagnostics: incomplete incremental routes now return a structured report instead of an error string (`ok:false`, `incomplete:true`, `existing_copper_kept:true`, `error`, `plan`, `tracks`/`vias`/`length_mm`, `unrouted`, `unrouted_details`, `routing_args`/`routing_exit_code`/`routing_stderr`/`routing_summary`), leave the project untouched (no save) and render in the Web result dialog with reasons, localized hints, error text and **Retry unrouted (rescue)**; joint summaries now include `unrouted_nets` and `unrouted_details` from the best routed candidate plan (`final.unrouted_details`) so joint results also show hints and the retry action. `routeSummaryFrom` also falls back to `route.error`. One new unit test (`incomplete_incremental_report_keeps_copper_and_exposes_diagnostics`, 181 sEDA tests). > Build 94 (v0.1.94) renames the bundled sPCB-Routing engine to sEDA-Routing (`sEDA-Routing/` subproject, executable `seda-routing`/`seda-routing.exe`, MCP tools `seda_routing_*`, schema `seda-routing/1`, config dir `.seda-routing/`) and improves routing diagnostics: `unrouted_details` now carries `{net, reason, kind, hint}` (kinds `pad_access`, `congestion`, `layer_restriction`, `generic`; `incremental::diagnose_unrouted_reason`/`read_plan_unrouted_details`), the Web route result dialog shows a localized hint per unrouted net and a **Retry unrouted (rescue)** button that reruns only the unrouted nets incrementally with fine-grid retry + neck-down rescue (`--auto-neck-down --auto-neck-down-all`) while preserving other copper; new CLI `--routing-bin` (legacy `--spcb` alias), env `SEDA_ROUTING_BIN` (legacy `SPCB_BIN`), route report keys `routing_bin`/`routing_args`/`routing_exit_code`/`routing_stderr`/`routing_summary`, doctor `routing_bin` + `capabilities.routing`, work dir `out/routing-work`. Legacy `.spcb/` configs, `spcb-project/1`/`spcb-skill/1`/`spcb/1` schemas, `SPCB_DEBUG` and old `spcb` binaries remain accepted. Six new ko/en/es labels (752 keys, 33 rules). > Build 93 (v0.1.93) improves routing controls and diagnostics: the Web Routing dialog now exposes include-nets, exclude-nets, per-net weights (`NET=weight` list), neck-down width, joint-mode placement candidate count and refine evaluation budget, forwarded to `/api/command route`; routing summaries for normal and incremental runs include `unrouted_details` (`{net, reason}` parsed from sEDA-Routing plan JSON via `incremental::read_plan_unrouted`) and the route result dialog lists each unrouted net with its reason. Six new ko/en/es labels (746 keys, 33 rules). Build 92 (v0.1.92) adds DRC result cross-probing in the Web editor: each Check-result item that mentions a board footprint and/or numeric coordinate `(x, y)` gets a **Locate** button (`drcItemTarget`/`focusDrcItem`) that switches to the PCB tab, selects the footprint and opens the Inspect dock, centers/zooms the PCB canvas on the coordinate (min scale 8), and reports `Located: x, y mm`; items with no parseable target keep only Waive. New ko/en/es strings (740 keys, 33 rules). Build 91 (v0.1.91) completes Web Rules panel coverage: the Design Rules form now edits 12 fields including `solder_mask_web_mm`, `via_smd_clearance_mm`, `min_text_height` and `min_text_thickness` (previously only the 8 core rules were editable), and the DRC waiver check datalist lists the full check set (`via_smd_clearance`, `solder_mask_web`, `isolated_copper`, `starved_thermal`, `reference_plane`, `impedance`, `net_length`, `diff_pair`, etc.). Labels localized ko/en/es (737 keys, 33 rules). Build 90 (v0.1.90) adds an opt-in via-to-SMD-pad clearance DRC rule for solder-wicking risk: `design_rules.via_smd_clearance_mm` (default 0 = disabled, older projects load unchanged) checks every via copper edge against SMD pad copper on shared layers (`gap = distance(via center, pad) - via diameter/2`; negative/overlapping or below-rule gaps are reported with via id/net/coordinates, gap and pad reference/pin/net), catching same-net vias whose annulus touches or sits too close to an SMD pad even when the drill does not overlap (e.g. P3 LED2 case). Configured with `board rules --via-smd-clearance <mm>`, `update_rules` actions/HTTP (`via_smd_clearance_mm`), and MCP `seda_board_rules` (`via_smd_clearance`; `solder_mask_web` is now exposed there too); the check name/localized detail are included in i18n (733 keys). Build 89 (v0.1.89) surfaces 3D model coverage in manufacturing packages: `seda package` manifest now includes the `model_check` report (`ok/total/resolved/missing_file/no_model/board_only/problems`) computed with the project base dir, and the package command JSON result includes the same `model_check` object, so packages record which footprints use external models, fallback bodies or board-only exemptions. Archive roundtrip verification confirms uploaded `libs/3dmodels/` assets are preserved. Build 88 (v0.1.88) adds interactive 3D floor-grid orientation and AI `set_model` actions: the WebGL viewer builds an 11x11 line grid on the floor plane (`min_z - max(0.6, radius*0.06)`) from the loaded mesh bounds (`viewer3dBuildGrid`), draws it under the mesh with depth testing (hidden when the camera is below the floor/center), and adds a **Grid** checkbox (default on) to toggle it. `apply_actions` / `seda_apply_actions` now supports action type `set_model` (same model path/offset/rotation/scale/clear validation as CLI/Web/MCP; `[x,y,z]` arrays or `"x,y,z"` strings) so AI edit proposals can assign 3D models too. Build 87 (v0.1.87) adds 3D model file upload to the Web 3D Model editor: `POST /api/upload-model?name=<file>` accepts raw model bytes (body limit 64 MB only for this endpoint), sanitizes the basename to safe ASCII (`A-Za-z0-9._-`), requires `.step/.stp/.stl/.obj` and non-empty content, creates the project `libs/3dmodels/` folder and writes the file there, returning `name`, `path` and `model` (`${KIPRJMOD}/libs/3dmodels/<name>`). The 3D Model modal adds a file input + **Upload** button (`modelEditUpload()`), which posts the selected file and fills the model path field before Apply; Apply then resolves the model in `/api/modelcheck` and the 3D preview. Six new ko/en/es UI strings (731 keys, 33 rules). Build 86 (v0.1.86) adds the Web **3D Model** editor to the 3D Preview dialog: board footprint state (`/api/state` / `board describe`) now exposes `model`, `model_scale`, `model_scale_xyz`, `model_offset` and `model_rotation`; a **Edit 3D model...** button opens a modal with a footprint selector (defaults to the first fallback reference), model path, offset/rotation/scale `x,y,z` fields, and hint text; Apply sends `/api/command` `set_model` (empty path clears the model/transforms), refreshes state and reopens the 3D preview. New UI strings localized ko/es (725 keys, 33 rules). Build 85 (v0.1.85) brings the 3D model/render features to MCP: new tools `seda_board_set_model` (same model path + offset/rotation/scale/clear validation as CLI `board set-model`, accepts `[x,y,z]` arrays or `"x,y,z"` strings) and `seda_model_check` (model coverage report JSON); `seda_render` `pcb_3d` now accepts `engine` (`native`/`kicad`/`auto`) plus `yaw`/`pitch` degrees for native camera views. MCP tool count is 65. Build 84 (v0.1.84) adds 3D model assignment: `seda board set-model <REF> [--model <path>] [--offset x,y,z] [--rotate x,y,z] [--scale x,y,z] [--clear]` (and Web `/api/command` `set_model`) updates a footprint's external model path, local offset/rotation/scale (uniform scale stored in `model_scale`, non-uniform in `model_scale_xyz`), validates finite values/positive scale, reports the updated model/offset/rotation/scale JSON, and auto-saves; `--clear` resets the model and transforms. Build 83 (v0.1.83) fixes STEP bottom-side procedural component placement: library `body` and synthesised fallback bodies for bottom-side footprints now mirror below the substrate (`z -> -thickness - z`, cylinders swap `z0/z1`), matching the native 3D `BottomSink` and external-model transform instead of floating above the board top. It also adds native 3D camera angle parameters: public `board_png_3d_with_base_view(..., yaw, pitch)` (radians, pitch clamped to +-1.45), CLI `seda board image --view 3d --yaw <deg> --pitch <deg>` (defaults 35.52/52.71, non-finite rejected) and `GET /api/render3d?yaw=<deg>&pitch=<deg>` (auto uses native when angles are supplied). Build 82 (v0.1.82) adds 3D preview coverage visibility and view export: `GET /api/modelcheck` returns the same model coverage report as `seda board model-check` (resolved/missing_file/no_model/board_only counts + problem list); the 3D Preview dialog displays `Models resolved/total` and fallback footprint references (hover shows package and status per footprint). The interactive WebGL toolbar gains **Save view PNG** (`viewer3dPngDataUrl()`/`viewer3dSavePng()`), exporting the current camera angle as `board_3d_view.png` from the preserved WebGL drawing buffer. Build 81 (v0.1.81) closes remaining silkscreen/model coverage gaps: the native 3D scene/WebGL mesh now renders visible footprint reference labels (`silk_ref`, size 0.9) at the same local `(0, courtyard_min_y - 0.8)` anchor rotated with the footprint that `.kicad_pcb` export writes, on top or bottom per footprint side; STEP silkscreen footprint references use that same anchored/rotated pose instead of a fixed unrotated offset. STEP component export now uses the procedural fallback bodies for footprints without an external model or library `body` (same USB-C/header/IC/fuse/switch heuristics as the native renderer) instead of a single axis-aligned proxy box, producing shaped closed B-rep solids. Build 80 (v0.1.80) makes the 3D view angle adjustable directly with the mouse in every preview mode: the WebGL viewer uses window-level pointer tracking (works even when pointer capture is unavailable or the mouse leaves the canvas) with left-drag orbit, Shift/right/middle-drag pan, wheel zoom, double-click Fit, and an on-screen mouse-control hint; the Image preview area is also draggable and switches to Interactive 3D while applying the drag rotation, so the view angle responds to the mouse even from the static preview. Build 79 (v0.1.79) extends the standalone 3D preview to the bottom side and missing-model coverage: native 3D/WebGL scenes now render bottom copper pads/tracks/vias (`B.Cu`) on the underside, bottom silkscreen texts (`B.SilkS`) mirrored in board space so they read correctly from below, and synthesised procedural fallback bodies for footprints without an external model or library `body` (footprint-local pad bbox + footprint rotation, package/refdes kind and colours: USB-C shell with opening slot, pin headers with pins, ICs with gull-wing pads and pin-1 dimple, fuse/jumper/switch/chip/LED bodies) instead of plain axis-aligned boxes. Build 78 (v0.1.78) fixes silkscreen text placement in the standalone renderers: KiCad board text (`gr_text`) uses horizontal-center/vertical-bottom anchoring (glyphs extend upward from the anchor, rotated around the text box center) instead of top-left anchoring, so labels in the native 3D/2D PNG outputs, the binary WebGL mesh and STEP silkscreen export now line up with their components and match KiCad board text placement. Build 77 (v0.1.77) extends the standalone 3D pipeline: footprint 3D transforms now carry full KiCad `(model (offset)(scale)(rotate))` data (`model_offset`, `model_rotation`, `model_scale_xyz`) through `.kicad_pcb` import/export and apply them in the native PNG/STEP renderers; native 3D rendering adds smooth per-vertex normals, two-light + specular shading, 5x7 bitmap silkscreen text, a projected floor shadow on a light background, bottom-side component placement below the board, improved package/refdes fallback heights/colours, and project-local `libs/3dmodels/<name>` model overrides; new `seda board model-check` reports resolved/missing/no-model footprints; the editor 3D Preview dialog gains an interactive offline WebGL viewer fed by `GET /api/model3d` (binary triangle mesh: drag orbit, Shift/right-drag pan, wheel zoom, Iso/Top/Bottom/Front/Back/Fit presets, auto-rotate, triangle stats) alongside the existing Image preview/engine selector/PNG download. (KiCad engine options/cache were intentionally excluded from this standalone-focused pass.) Build 76 (v0.1.76) upgrades realistic 3D PCB previews and adds the editor UI views: KiCad `.kicad_pcb` export now writes footprint `(model ...)` blocks; `seda board image --view 3d --engine native|kicad|auto` resolves `${KIPRJMOD}` / `${KICAD*_3DMODEL_DIR}` and local KiCad 3D-model directories, tessellates/caches STEP/STL/OBJ component models and applies realistic component/board/pad colours (native), or renders through `kicad-cli pcb render` with STEP models, solder mask, silkscreen, floor shadows and perspective (kicad; auto prefers KiCad and falls back to native); the Web editor gains a **3D** top-bar button/modal preview (engine selector, refresh, PNG download, `/api/render3d`) and a **Block Diagram** tab (non-mutating auto-classified functional blocks + inter-block net connections via `/api/blockdiagram`, SVG diagram, click-to-highlight edges, net-label toggle, refresh and Organize schematic blocks). Build 75 (v0.1.75) fixes native file-name handling on save (renamed `.seda.json` files are updated in place instead of creating a duplicate `<project.name>.seda.json`), adds `seda-gui.exe` command-line options (`--project <dir|file>` / positional path / `--help` / `--version`), reports the complete native DRC finding list without 40-item truncation so waivers and `waived_count` cover every finding, and treats courtyard-only edge-mounted footprint overhangs as allowed warnings while still failing when copper pads extend outside the board outline. Build 74 (v0.1.74) adds a manufacturing-package DRC quality gate: `seda package` runs native DRC first and refuses to build a package when any check fails (via-in-pad, clearance, connectivity, isolated copper, etc.) unless `--allow-drc-errors` is explicitly passed; manifest/output always record `drc` status and failed check names. Build 73 (v0.1.73) added a native `via_in_pad` DRC check (via drill hole overlapping SMD pad copper, solder-wicking risk; mirrors the sEDA-Routing validation check and lists via net/coordinates/drill and pad id/net; audited DRC waivers apply). Build 72 (v0.1.72) added background startup update checking (top-bar highlight + status-bar link), a Release selector for downloading/reinstalling/rolling back any published release, and `seda update --list` / `--release <version>`. Build 71 (v0.1.71) added the Web/GUI update dialog (top-bar Update button, command-palette entry, `POST /api/update` check/download with SHA-256 verification). Build 70 (v0.1.70) added release version checks and self-update (`seda update`, SHA-256 verified download/extract/install) from the SYUBEA `/seda` release directory. Build 69 (v0.1.69) added `opencode-bridge --init-project`. Build 68 (v0.1.68) maps OpenCode tool progress events to the AI panel; Build 67 added the AI/Console panel CLI console (`/api/cli`, streaming NDJSON command output/progress) and embeds opencode-bridge. Build 66 added live external-change sync to the embedded Web editor: the editor polls a cheap `/api/revision` file stamp every 600 ms and refreshes state automatically after CLI/external saves (skipping active drag/draw/command operations). Build 65 resolved the schematic block limitations: blocks are written into the
> `.kicad_sch` mirror, classification uses library category/tags (Interface / Sensors) and
> preserves custom blocks (`--reset` rebuilds), layout works with wires (netlist-verified,
> safe fallback) and moves free texts near symbols.

## Overview

**AI-first electronic design automation for Windows, macOS and Linux**: schematic capture +
ERC, BOM, PCB CAD with native DRC, design skills, an independent component library, native
Gerber/Excellon export, and routing through [sEDA-Routing](../sEDA-Routing).

- **Primary user: LLM / AI agents.** Every operation is available headlessly through typed CLI
  commands and a dedicated MCP stdio server (`seda mcp`); the Web editor uses the same command
  API.
- **Secondary user: humans.** `seda serve` starts an embedded offline Web CAD viewer/editor
  for schematic and PCB with layer display, drag-to-move footprints/symbols, wire/track/via
  tools, DRC/ERC checks, Save and a built-in **AI Assistant chat panel**.
- **Built-in AI assistant** (`seda ai`, Web UI AI panel, MCP `seda_ai_*` tools): chat with any
  OpenAI-compatible `/chat/completions` endpoint (OpenAI, OpenRouter, Ollama, LM Studio, vLLM)
  with compiled project context (layers, footprints, nets, ERC, native DRC, BOM) attached
  automatically. The model can call nine **read-only project tools** through function calling
  (ERC, DRC, BOM, netlist, board/board stats, schematic, library search, part details) plus
  `seda_propose_edit`, which validates a list of proposed edits on a project copy and returns
  it to the user as a proposal; proposals are **never auto-applied** and need explicit
  confirmation (Web UI **Apply** button, CLI `seda apply-actions --file ...`, HTTP
  `apply_actions`, or MCP `seda_apply_actions`). Applied changes can be rolled back with the
  built-in **undo/redo history** (last 20 content-changing saves; Web UI Undo/Redo buttons,
  `seda undo`/`seda redo`, MCP `seda_undo`/`seda_redo`). Endpoints that reject the `tools` field
  automatically fall back to plain chat. The Web UI streams replies token-by-token (SSE
  passthrough), shows tool activity, renders proposal cards with Apply/Dismiss, can stop
  generation, discovers endpoint models (`/models`) and persists chat history in the browser.
  API keys are never returned by status endpoints.
- **Single self-contained executable** (`seda.exe` on Windows, `seda` on macOS/Linux). No
  Python, Node or KiCad installation is required for schematic/BOM/PCB CAD/native DRC/routing
  plan import/Gerber export. KiCad is optional for cross-validation (`kicad-cli pcb drc`).
- **KiCad import (`seda import-kicad <file.kicad_pcb> <dir>`)**: converts an existing KiCad
  board into a board-only sEDA project: copper stackup/thickness, Edge.Cuts outline/cutouts,
  footprints (pads, local-net fallback, courtyards, reference/value, 3D model path), tracks
  (including arcs as polylines), vias, zone/keepout outlines and silkscreen text, plus
  netclasses (explicit assignments and wildcard `netclass_patterns`) and design rules from the
  sibling `.kicad_pro`. Tested against the 139-footprint AF1400X P3 1.0.2 board: 0 KiCad DRC
  errors, 0 unconnected and 0 parity after KiCad zone refill.
- **KiCad schematic import (`seda import-kicad-sch <file.kicad_sch> <dir>`)**: converts a flat
  single-sheet KiCad schematic into a schematic-only sEDA project and writes the imported
  `lib_symbols` as a project-local library overlay (`library/kicad_imported_<name>.json`):
  lib symbol pins/body, rotated and mirrored instances, wires/junctions/global/local labels,
  no-connects, text; power symbols become power labels while `PWR_FLAG`-style power-output
  drivers stay as non-BOM driver symbols. AF1400X flat schematic (135 components, 84 nets):
  KiCad netlist partition matches with 0 split nets, and the re-exported `.kicad_sch` run
  through `kicad-cli sch export netlist` keeps all 82 multi-pin nets and 0 net-name mismatches.
- **Merged KiCad board+schematic import (build 33+)**: `seda import-kicad <pcb> <dir> --sch
  <sch>` (MCP `seda_kicad_import` `sch` arg) imports the PCB and the flat schematic into ONE
  editable project: board footprints are linked to schematic symbols by reference
  (`part_id`/`footprint_id`/`value`), unmatched footprints become board-only (e.g. mounting
  holes), KiCad `unconnected-(...)` pad placeholder nets are cleared so schematic/fallback
  pad nets resolve, and the schematic library overlay is written to `library/`. Imported
  schematic placeholder footprints are flagged `placeholder`; `board sync` updates
  value/part/footprint metadata but preserves the real imported board pads/courtyard instead
  of overwriting them with pin-only dummy pads. The import report adds `merged`
  (`matched_symbols`, `board_only`, `symbols_without_board`, `nets`, `erc`, `drc`) and
  `schematic` summaries. AF1400X P3 1.0.2 merged import: 135/139 footprints linked, 4
  board-only (H1-H4), 0 symbols without board, 84 nets; ERC mirrors schematic import
  (2 source power-output conflicts, 2 single-pin warnings); native DRC findings equal the
  board-only import baseline (3 failed checks: 6 intended connector/switch courtyard
  overhangs, 40 clearance + 9 hole-clearance findings from native DRC not modeling rounded
  pads exactly; KiCad DRC of the re-exported board remains the authority).
- **Two save formats**: the sEDA-native project (`<name>.seda.json`, schema `seda/1`) is the
  source of truth; saving keeps the existing native file stem, so a renamed
  `<custom>.seda.json` is updated in place and no duplicate `<project.name>.seda.json` is
  created. Every save also writes KiCad-compatible mirrors (`<name>.kicad_sch`,
  `<name>.kicad_pcb`, `<name>.kicad_pro`) plus derived `out/netlist.json`, `out/erc.json`,
  `out/bom.csv`, `out/bom.xlsx`, `out/cpl.csv` and the two A4 landscape PDFs.
- **Independent component library** (`library/builtin/*.json` embedded in the binary, plus
  project/external JSON overlays) and **design skills** (`skills/*.json`, schema
  `seda-skill/1`).
- **Native Gerber RS-274X + Excellon drill export** (`seda gerber`).
- **Human/manufacturing outputs** (pure Rust, no external tools): A4 landscape schematic PDF
  (`seda sch pdf`), A4 landscape component placement drawing + coordinate table PDF
  (`seda board placement-pdf`), Excel BOM `.xlsx` (`seda bom --format xlsx`), JLCPCB-style
  BOM/CPL CSV (`seda bom --format jlc`, `seda pos --format jlc`), pick-and-place CPL CSV
  (`seda pos`), 2D top-view PNG and isometric 3D PCB PNG (`seda board image --view 2d|3d`).
  `seda save` additionally writes `out/schematic.pdf`, `out/placement.pdf`, `out/bom.xlsx` and
  `out/cpl.csv` automatically.
- **Manufacturing package — `seda package [--out DIR] [--zone-step MM]`**: one command builds
  Gerbers/Excellon (zone-filled), BOM (csv/xlsx/jlc), CPL (detailed + JLC SMT), A4 schematic and
  placement PDFs, 2D/3D PNGs, a `manifest.json` (`seda-package/1`) with file sizes and SHA-256
  checksums, plus two upload-ready archives: `gerbers.zip` (flat Gerber/Excellon files for the
  fab) and `package.zip` (every listed file + manifest, for archiving/hand-off).
- **Routing constraints forwarded to sEDA-Routing (build 31+)**: before calling `seda-routing`, `seda route`
  writes `out/routing-work/<name>.requirements.json` resolved from sEDA netclasses: explicit
  width/clearance/via overrides for every net (explicit assignment -> wildcard patterns ->
  Default), one `length_groups` entry per netclass with `max_length_mm`, explicit
  `diff_pairs` (`_P/_N`, `_DP/_DM`, `+/-`) for classes with `max_skew_mm`, and
  `auto_diff_pairs: false` (so crystal `XTAL_P/XTAL_N` nets are not mistaken for diff pairs).
  This works around sEDA-Routing ignoring KiCad `netclass_patterns`; the report returns
  `requirements` and `requirements_summary`.
- **Joint placement + routing and live move-and-reroute (build 32+)**: `seda route --joint`
  runs placement and routing as one operation. Placement candidates come from
  `seda-routing plan --stage place` (different seeds), each candidate is fully routed by
  `seda-routing optimize`, and candidates are scored by the ACTUAL routing result (unrouted count
  first, then via count, then copper length). The best candidate is then refined:
  high-wirelength movable footprints (not locked / not skill-fixed) are tried at nearby
  positions (towards the connected-pad centroid plus 8 compass offsets); only the affected
  nets are incrementally re-routed with `seda-routing optimize --include-nets`, a move is accepted
  only if the full-board routing score improves AND native DRC stays clean, all other copper
  is preserved. Report includes `placement.candidates`, `refinement.history` and
  `final.metrics`. `seda route --incremental --nets "A,B"` (or `--footprint REF`) reroutes
  just those nets, preserving other copper, and leaves the board untouched if any affected
  net cannot be routed. The Web editor's **Route** button now runs joint mode; dragging a
  footprint with the **Auto-route** toggle ON (default when tracks exist) calls the
  `move_and_reroute` server command, which moves the part, incrementally reroutes its routed
  nets, saves, and reports rerouted nets / track + via counts / DRC status; if incremental
  routing fails the move is reverted. `incremental_route` HTTP command reroutes arbitrary
  nets/reference; MCP `seda_route` accepts `joint`, `place_candidates`, `refine`,
  `place_iterations`, `incremental`, `nets`, `footprint`.
- **sEDA-Routing engine parity (build 58+ bridge):** the route bridge forwards `--auto-neck-down-all`,
  `--microvias`, `--microvia-diameter`, `--microvia-drill`, `--via-pairs`,
  `--soft-pad-escape`, `--no-stitch-vias` and `--no-avoid-plane-voids` to `seda-routing plan` /
  `optimize` (also joint and incremental reroutes), with matching `seda_route` MCP fields.
  Plan import honors authoritative `replaced_nets` (copper of nets not selected by the plan
  is preserved), imports `via.kind` (`blind`/`buried`/`micro`), and native DRC applies
  through-via minimum size rules only to non-microvias while keeping annular-ring checks.
  KiCad mirrors preserve via kind and layer spans (`(via micro|blind ...)` with the actual
  first/last copper layers) on export and import.
- **Web editor editing completeness (build 36+)**: multi-select with Shift+click on
  footprints (selected parts highlighted, dragging any selected part moves the whole group in
  one `move_footprints` command); schematic delete tool (`D` in Schematic) removes wires,
  labels, junctions, no-connects and (with confirmation) symbols; labels can be renamed via
  `update_label`; zone tool supports keepout zones (`Keepout zone (no copper)` checkbox,
  empty net allowed) and the PCB delete tool removes zones after confirmation; DRC results
  mark referenced footprints on the canvas with red dashed outlines and `!` badges until the
  next edit. Auto-route on drag stays enabled for single-footprint moves.
- **Live drag routing preview (build 37+)**: while dragging a single footprint with
  Auto-route ON and existing tracks, the editor debounces 280 ms and calls
  `preview_move_reroute`, which applies the move on an in-memory project copy, runs the same
  incremental reroute in `out/routing-work/preview` + `out/plans/preview`, and returns
  tracks/vias WITHOUT saving the project or changing state. The canvas swaps normal tracks/
  vias for the preview copper (with a white accent) and the ghost courtyard follows the
  pointer; stale responses are discarded via a request sequence number. On drop the existing
  `move_and_reroute` commit runs (and rolls back if incremental routing fails); group drags
  and Auto-route OFF skip preview.
- **Deflated ZIP + ZIP64 packaging (build 38+)**: manufacturing `gerbers.zip`/`package.zip`
  and portable project archives now use `seda_export::deflated_zip` (raw DEFLATE method 8 via
  `flate2` when an entry shrinks, stored otherwise; deterministic fixed timestamp) instead of
  stored-only entries, substantially reducing package/archive size. The writer emits ZIP64
  records (ZIP64 EOCD/locator + ZIP64 extra fields) automatically beyond 32-bit limits, and
  `read_zip`/`read_stored_zip` read method 0/8 entries and ZIP64 extra fields with CRC32,
  decompressed-size and 256 MiB/1000-entry safety bounds.
- **Marquee box select + multi-footprint live routing/reroute (build 39+)**: PCB rail adds
  a **Box select** tool (`B`, `tool-box`): drag a rectangle to select every footprint whose
  origin or courtyard point lies inside; selected footprints get the purple multi-select
  highlight. Dragging any selected footprint now shows a group ghost and debounces a
  multi-footprint `preview_move_reroute` (`moves: [{reference,x,y}]`) which applies all moves
  on an in-memory copy, unions the routed nets of the moved footprints, incrementally reroutes
  them in preview dirs and returns preview tracks/vias WITHOUT saving. On drop, group moves
  use `move_and_reroute` with `moves` when Auto-route is ON and tracks exist (rollback on
  failure, DRC report), otherwise `move_footprints` plain batch. `move_and_reroute` and
  `preview_move_reroute` remain backwards-compatible with single `reference/x/y` requests.
- **Supplier sourcing verification (build 40+)**: `seda lib verify` (single flags or
  `--file records.json` with an array / `{"records":[...]}` / `{"parts":[...]}`) and MCP
  `seda_library_verify` (`records` array) record distributor/SKU/stock/unit_price/currency/
  URL evidence against project library parts. Records are validated (known part, non-empty
  distributor/SKU, 3-letter currency, finite non-negative price, `http(s)` URL, and
  manufacturer MPN must match the library MPN case-insensitively ? a mismatch aborts before
  writing), then verified PartDef overrides are written atomically to
  `<project>/library/sourcing_verified.json` (`sourcing[].verified = true`, stock, price, URL,
  note; existing verified entry replacement emits a warning). Subsequent `lib show` reports
  the project override origin and BOM rows show `sourcing_verified: true` without the
  unverified-sourcing warning. Verification reflects the supplied supplier evidence only;
  it does not perform live distributor API lookups.
- **AI proposal review, partial apply and persistence (build 41+)**: the Web AI panel now
  renders each proposal as a reviewable list of actions with per-action checkboxes (default
  all checked; **All** / **None** shortcuts), a one-line `actionLabel` summary per action
  (type plus key fields such as reference/value/net/layer), and a collapsible **JSON details
  (diff preview)** block. **Apply selected (N/M)** posts only the checked subset to
  `apply_actions` (validated all-or-nothing on that subset); when some actions remain the
  card stays with the remaining actions and an assistant note records `Applied X of Y ...
  (Z remaining)`, and applying all removes the card. Pending proposals are persisted per
  project in `localStorage` (`seda.ai.proposals.<project>`, last 10, including checkbox
  exclusions), merged across new assistant replies instead of being replaced, restored on
  reload/project switch, and removed by Dismiss/Apply/Clear chat. Pending proposals survive
  sending further messages.
- **Unicode PDF text (build 44+)**: schematic and placement PDFs embed a system TrueType
  font (Type0 / CIDFontType2, `Identity-H`, deflated `FontFile2`, per-glyph `/W`, `ToUnicode`
  CMap) whenever a drawn string has non-ASCII characters, so Korean/`?` project names, values,
  labels and table cells render and extract correctly; PDFs whose text is pure ASCII stay
  font-free and small. `SEDA_PDF_FONT` selects a specific `.ttf` file.
- **Group rotation + polygon zone drawing (build 43+)**: the PCB tool options add
  **Rotate -90? / Rotate +90?** buttons (shortcuts `[` / `]`) that rotate the single selected
  footprint or the whole Shift+click/box multi-selection around the selection centroid
  (positions and footprint rotations updated, normalized 0?360) and commit through
  `applyMoves` (so Auto-route + tracks triggers `move_and_reroute` with the rotated `moves`,
  otherwise `move_footprints`). The zone tool adds a **Polygon zone** checkbox: click vertices
  on the canvas (snapped, dashed rubber-band preview with point count), finish with Enter or
  double-click (min 3 points), Esc cancels; polygon copper zones and keepout zones are sent
  through `add_zone` with arbitrary points (rectangle two-corner mode remains the default).
- **STEP 3D assembly export (build 45+)**: `seda board step --out board.step [--board-only]`
  (and MCP `seda_render` target `step`) writes an ISO-10303-21 AP214 (`AUTOMOTIVE_DESIGN`)
  file in millimetres. The board substrate is one closed `MANIFOLD_SOLID_BREP` extruded from
  the outline (top/bottom polygonal faces, cutout inner bounds, side and cutout walls;
  concave and clockwise outlines normalized) spanning z = -thickness..0 with the board top at
  z = 0. Each non-board-only footprint becomes one or more closed planar B-rep solids: from an
  attached STL/OBJ model when closed and manifold, else the library footprint's procedural 3D
  body (chip body + metallic end caps, LED lens, IC body + gull-wing pad blocks + pin-1
  dimple, header plastic + gold pins, USB-C shell + slot, cylinder + pin block, box), else a
  pad-extent fallback box. Every solid carries a `COLOUR_RGB` presentation style;
  `--board-only` emits just the PCB substrate, and warnings report skipped non-closed meshes.
  Cylinders (pin-1 dimple, cylinder bodies) are exported as analytic `CYLINDRICAL_SURFACE`
  solids with full-circle `CIRCLE` cap edges and a seam line, and non-ASCII identifiers/titles
  use Part 21 `\X2\...\X0\` UTF-16 escapes instead of being dropped. Assembles are
  structured as product hierarchies (build 47+): a root assembly product owning an empty
  `SHAPE_REPRESENTATION` plus child products for the PCB substrate and every component
  footprint (`NEXT_ASSEMBLY_USAGE_OCCURRENCE`, `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`,
  `ITEM_DEFINED_TRANSFORMATION` from the local origin to the footprint origin/rotation); each
  component's solids are written in footprint-local coordinates so MCAD tools can move/rotate
  parts independently. `--fuse-shapes` runs a BSP-tree CSG boolean union over the overlapping
  sub-parts of each procedural component body (chip body + metal end caps, LED body + lens,
  header plastic + pins, IC body + lead blocks) and emits one fused closed solid per
  footprint (4-10 micron deterministic separation offsets break exact coplanar contacts;
  results are validated and fall back to separate solids with a warning if not watertight),
  and `--timestamp TS` writes a fixed STEP header timestamp for reproducible output.
  `--fuse-shapes` also tessellates analytic cylinders (24-gon) into the CSG set, so a
  cylinder body + pin block fuse into one planar solid (the fused result has no
  `CYLINDRICAL_SURFACE`; fusion runs in footprint-local coordinates). External models with
  open, non-manifold or non-orientable components are no longer skipped: their faces are
  exported as a child product `<ref>_surf` holding a `SHELL_BASED_SURFACE_MODEL`
  (`OPEN_SHELL`) inside a `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`, placed by the same
  occurrence transform (closed components of the same model stay `MANIFOLD_SOLID_BREP`
  solids). `--copper` adds copper on every copper layer as a separate `Copper` child product
  (board coordinates): outer pads as extruded outlines/analytic cylinders, inner-layer pads
  and tracks positioned from the dielectric/copper stackup, track segments as capsule prisms
  (6-segment arcs per end) and vias as 16-gon plated annular tubes with drill holes. Plated
  THT pads keep their drill hole on every layer (circular pads as annular tubes, polygonal
  pads as prisms with a 16-gon hole) around a plated barrel tube (0.025 mm plating wall
  between the drill radius and the ring inner radius, spanning the outer copper surfaces);
  NPTH pads contribute no copper. Top copper sits at
  z = 0..t_top, bottom copper at z = -board_thickness - t_bot..-board_thickness and inner
  layers inside the substrate at `-(sum of preceding copper + dielectric gaps)`.
  `--silkscreen` adds flat silkscreen geometry as a `Silkscreen` open-surface child product:
  footprint reference labels (`silk_ref`, 5x7 bitmap font, 1 mm high, centered at
  `(fp.x, fp.y - 0.3)` like the 2D board SVG; bottom-side footprints mirrored on the bottom)
  and board texts (`F.*` layers on top at z = 0.01, `B.*` layers mirrored at
  z = -board_thickness - 0.01, rotated by the text rotation, size from `size_mm`).
  `--drill-holes` cuts every pad drill (plated THT and NPTH) and via drill through the
  board substrate as a 16-gon cylindrical hole (inner loops in the top/bottom plate faces
  plus 16 wall quads per hole; coincident drills are deduplicated keeping the larger).
- **STEP 3D import (build 46+)**: `seda step-import file.step [--out mesh.stl|obj]` and MCP
  `seda_step_import` tessellate STEP files (`PLANE` faces with `LINE`/`CIRCLE` edges, hole
  loops with bridge insertion + ear clipping, `CYLINDRICAL_SURFACE` walls, `SURFACE_CURVE` /
  `SEAM_CURVE` wrapper curves as written by OCCT/KiCad) into a triangle mesh with a
  solids/faces/cylinders/skipped-faces/bbox/names summary and optional ASCII STL or OBJ output.
  External footprint models may now be `.step`/`.stp` as well: the 3D PNG preview and STEP
  export read them through the same importer.
- **Double-click launcher (build 57+)**: running `seda` with no subcommand (for example
  double-clicking `seda.exe` in Explorer) starts the embedded Web editor instead of printing
  usage. It uses the project in the current directory when one exists; otherwise it opens
  (creating on first use) a default demo project at `%SEDA_HOME%\demo` (default
  `~/sEDA/demo`, 2 layers, 60 x 40 mm) and opens the default browser. The launcher scans
  ports 8765..8796 for an already running sEDA editor and just opens the browser at that URL
  (printing `existing: true`), otherwise binds the first free port in that range (other local
  services may occupy 8765). A double-clicked console window stays open while the server
  runs, and on a launcher error prints `Press Enter to close this window...` so the message
  does not vanish. `SEDA_LAUNCH_PORT` overrides the base port and `SEDA_LAUNCH_NO_OPEN`
  suppresses opening the browser (automation/tests).
- **Native Windows window (build 58+)**: `seda-gui.exe` is a GUI-subsystem Windows binary
  (no console window in release builds) that starts the embedded editor server in-process
  (`serve::spawn_server`, background thread, 127.0.0.1, first free port in 8765..8796) and
  shows the editor in a native Win32 window hosting Microsoft Edge WebView2 (`tao` 0.38 +
  `wry` 0.58; deps are Windows-target only, other platforms build a stub). Window title
  `sEDA - <project>`, 1440 x 900 (min 900 x 600), runtime icon from `assets/seda_64.rgba`,
  external http(s) links open in the default browser, WebView2 user data under
  `%LOCALAPPDATA%\sEDA\WebView2`. Command-line arguments (build 75+):
  `seda-gui.exe [--project <dir|file> | -p <path> | <path>]`, plus `--help` and `--version`
  (shown in a native message box because the release binary has no console). An explicit
  project path must load (no demo fallback); with no argument the GUI resolves the current
  folder project, else creates the `SEDA_HOME/demo` default project on first use. If the window or WebView2
  cannot be created (e.g. WebView2 Runtime missing) a native message box explains it and
  the editor opens in the default browser instead. The Windows icon, VERSIONINFO
  (FileDescription/FileVersion/ProductName) and PerMonitorV2/longPathAware manifest are
  embedded via `build.rs` (`winresource`, `assets/seda.ico`, `assets/seda.manifest`;
  generated by `scripts/make_icon.py`). `seda.exe mcp` still serves stdio; `seda.exe` stays
  the console CLI and browser launcher. `SEDA_GUI_AUTO_CLOSE_MS` closes the window after
  N ms (automation/tests). Error message boxes follow the Windows UI language
  (Korean / Spanish / English; `GetUserDefaultUILanguage`).
- **UI languages / i18n (build 59+)**: the Web editor UI is available in **한국어 (ko)**,
  **Español (es)** and **English (en)**. A language selector in the top bar switches all
  labels, buttons, tooltips, panels, dialogs, palette commands and status/toast messages
  live (no reload); the choice is stored in `localStorage` (`seda.lang`) and
  `<html lang>` is updated. Default language is auto-detected from the browser/Windows UI
  language (`ko*` -> Korean, `es*` -> Spanish, anything else -> English); `?lang=ko|es|en`
  overrides it for that load. Implementation: the English source string is the dictionary
  key (`tr(text, vars)` with `{name}` interpolation), embedded as a JSON
  `<script id="i18n-data">` block (649 ko + 649 es entries and 32 ordered regex rules per
  language for composed dynamic messages, generated by `scripts/build_i18n.py` from
  `scripts/i18n_table.py`). Static mixed-markup nodes use `data-i18n-html`; raw data views
  (`#info`, `#check-result`, AI reply bodies, JSON previews) are `data-i18n-skip`. The DOM
  pass (`localizeTree`) remembers English sources per text node/attribute so language
  switches re-translate in place. DRC check names and passing-detail summaries are
  translated; raw failure item text from the engine, ERC messages, AI replies and CLI/JSON
  output remain English. `scripts/check_i18n.py` validates key parity (ko/es), rule parity,
  static HTML coverage and runs `node --check` on the editor script; the Rust test
  `editor_i18n_dictionary_covers_ko_es_en` validates the embedded dictionary.
- **Versioning:** `0.1.<build>` — build increments on every improvement pass (this build is
  `0.1.65`). Git history commits previously labeled v0.2.0/v0.3.0 correspond to build 1 and 2.

## Quick start

```bash
# 1. Project + component library
seda new ./blinky --name blinky --layers 2 --width 60 --height 40
seda --project ./blinky lib list
seda --project ./blinky lib show AMS1117-3.3

# 2. Schematic (AI/CLI; also available in `seda serve` UI)
seda --project ./blinky sch add-part --part AMS1117-3.3 --ref U1 --value 3.3V --x 60 --y 40
seda --project ./blinky sch add-part --part ATtiny85-20SU --ref U2 --x 115 --y 45
seda --project ./blinky sch add-label --name VCC --at-pin U1.2 --kind power
seda --project ./blinky sch add-label --name VCC --at-pin U2.8 --kind power
seda --project ./blinky sch connect --from R1.2 --to D1.2      # or wire/connect via labels
seda --project ./blinky sch add-nc --at U2.1
seda --project ./blinky erc
seda --project ./blinky netlist

# 3. BOM
seda --project ./blinky bom
seda --project ./blinky bom --format csv --out ./blinky/out/bom.csv
seda --project ./blinky bom --format xlsx --out ./blinky/out/bom.xlsx
seda --project ./blinky bom --format jlc --out ./blinky/out/bom_jlc.csv
seda --project ./blinky pos --out ./blinky/out/cpl.csv                    # detailed CPL/POS
seda --project ./blinky pos --format jlc --smd-only --out ./blinky/out/cpl_jlc.csv

# 4. PCB CAD (native document synchronized from the schematic)
seda --project ./blinky board sync
seda --project ./blinky board move J1 --x 12 --y 12 --lock
seda --project ./blinky board add-track --net VCC --layer F.Cu --width 0.25 --points "10,10;20,10"
seda --project ./blinky board add-via --net VCC --x 15 --y 12
seda --project ./blinky board check

# 5. Drawings / images / Excel BOM
seda --project ./blinky sch pdf --out ./blinky/out/schematic.pdf          # A4 landscape vector PDF
seda --project ./blinky board placement-pdf --out ./blinky/out/placement.pdf
seda --project ./blinky board image --view 2d --out ./blinky/out/board_2d.png
seda --project ./blinky board image --view 3d --out ./blinky/out/board_3d.png
seda --project ./blinky board step --out ./blinky/out/board.step          # 3D assembly STEP (AP214)
seda --project ./blinky bom --format xlsx --out ./blinky/out/bom.xlsx
#    (`seda save` also writes out/schematic.pdf, out/placement.pdf, out/bom.xlsx)

# 5b. Save native + KiCad-compatible files
seda --project ./blinky save

# 6. Route with sEDA-Routing (clean work board exported, plans imported back)
seda --project ./blinky route --place --seed 1 --grid 0.25 --passes 10
seda --project ./blinky route --optimize --grid 0.25 --via-costs 12,30 --drc
seda --project ./blinky route --place --drc        # includes kicad-cli DRC when installed

# 7. Design skills
seda --project ./blinky skill list
seda --project ./blinky skill apply blinky-basics
seda --project ./blinky skill check

# 8. Manufacturing export
seda --project ./blinky gerber --out ./blinky/out/gerbers

# 9. Human UI / AI MCP server
seda --project ./blinky serve --port 8765          # includes the AI Assistant chat panel
seda mcp

# 10. Built-in AI assistant (OpenAI-compatible endpoint; env vars also supported)
seda --project ./blinky ai setup --base-url http://localhost:11434/v1 --model llama3.1
seda --project ./blinky ai status
seda --project ./blinky ai models                  # list model ids from the endpoint
seda --project ./blinky ai ask "Review the ERC and BOM, then list manufacturing risks"
seda --project ./blinky ai chat                    # interactive multi-turn terminal chat
# or: set SEDA_AI_BASE_URL / SEDA_AI_MODEL / SEDA_AI_API_KEY (override .seda/ai.json)
```

`seda --help` lists every subcommand. Global flags: `--project <DIR|FILE>` (default `.`),
`--no-save` (batch edits without autosave; use `seda save` afterwards). Mutating commands
autosave by default.

## Project layout

```
blinky/
  blinky.seda.json        # sEDA native project (schematic + board + rules + skills), schema seda/1
  blinky.kicad_sch        # KiCad-compatible mirror
  blinky.kicad_pcb        # KiCad-compatible mirror (imported by sEDA-Routing for routing)
  blinky.kicad_pro        # KiCad-compatible netclasses/design rules
  .seda/
    ai.json               # optional AI assistant settings (base_url, model, api_key, ...)
    history/undo/*.json   # previous native project snapshots (last 20 content-changing saves)
    history/redo/*.json   # undone snapshots (cleared by a new content-changing save)
    skills/index.json     # enabled skills + version + sha256
    skills/<id>.json
  library/                # optional project-local part overrides (JSON)
  out/
    netlist.json, erc.json, bom.csv, bom.xlsx, cpl.csv
    bom_jlc.csv, cpl_jlc.csv          # optional JLCPCB-style exports (commands)
    schematic.pdf, placement.pdf      # A4 landscape PDFs (written on save)
    board.svg, schematic.svg          # SVG renders (via render commands)
    board_2d.png, board_3d.png        # PNG images (via `board image`)
    routing-work/            # clean work .kicad_pcb/.kicad_pro sent to sEDA-Routing
    plans/                # sEDA-Routing placement/route/validation plans
    gerbers/              # Gerber/Excellon output
```

## CLI overview

| Area | Commands |
|---|---|
| Project | `doctor`, `new`, `import-kicad <pcb> <dir> [--name N] [--pro P] [--sch P] [--force]`, `import-kicad-sch <sch> <dir> [--name N] [--force]`, `info`, `save`, `undo`, `redo`, `archive export [--out FILE]`, `archive import --file ZIP --dir DIR` |
| Library | `lib list [--query]`, `lib search <q>`, `lib show <id>`, `lib lint [--part id]`, `lib add <part.json>`, `lib verify --file records.json \| --part ID --distributor D --sku S [--mpn M --stock N --price P --currency USD --url U --note T]` (supplier sourcing verification; MPN mismatch/unsafe URL/negative price rejected; writes `library/sourcing_verified.json`) |
| Schematic | `sch describe`, `sch pins [--ref R]`, `sch add-part`, `sch connect --from A.1 --to B.2`, `sch wire --points "x,y;..."`, `sch add-label --name N --at x,y \| --at-pin R.1 --kind local\|global\|power`, `sch add-junction`, `sch add-nc`, `sch move`, `sch set`, `sch render --out file.svg`, `sch pdf --out file.pdf` (A4 landscape) |
| Checks/derived | `erc`, `netlist`, `bom [--format json\|csv\|md\|xlsx\|jlc] [--out file] [--require-verified]` (xlsx defaults to `out/bom.xlsx`; jlc to `out/bom_jlc.csv` in MCP), `pos [--out file] [--format detailed\|jlc] [--smd-only]` (omitting `--out` prints CSV) |
| Release update | `update [--check] [--list] [--release VER] [--server URL] [--installer] [--apply] [--out DIR] [--current VER]` - fetch `seda-release/1` JSON from the release server (default `http://192.168.0.25:9000/seda`, override `--server` or `SEDA_UPDATE_URL`); `--check` reports current/latest/`update_available`, available `versions` and `release_list`; `--list` returns published releases with notes/files; `--release VER` selects a specific published release (upgrade, reinstall or downgrade) as `target` with `direction`; default downloads the portable ZIP, verifies size + SHA-256, extracts to `<SEDA_HOME>/updates/seda-<version>-win64` (default `%USERPROFILE%\sEDA\updates\...`); `--installer` downloads `seda-<version>-setup.exe`; `--apply` runs it with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART` on Windows. |
| PCB CAD | `board sync`, `board describe`, `board setup --outline x0,y0,x1,y1 --layers 2\|4\|6\|8 --thickness`, `board rules [--min-track-width M] [--min-clearance M] [--min-via-diameter M] [--min-via-drill M] [--hole-clearance M] [--copper-edge-clearance M] [--min-annular-ring M] [--hole-to-board-edge M]` (show/update DRC rules), `board waiver list \| add --check C --contains S [--reason R] \| remove ID` (audited DRC waivers), `board netclass list \| set NAME [--width --clearance --via-diameter --via-drill --nets "A,B" --patterns "USB_*,CC[12]" --max-length MM --max-skew MM --impedance-ohm OHM --impedance-tolerance-pct PCT --max-current-a A] \| remove NAME` (netclass management; nets are assigned exclusively, wildcard patterns are matched in class order after explicit nets, optional max-length/skew limits are DRC-enforced, and Default cannot be removed), `board stats` (design-quality metrics, net lengths, layer usage, DRC summary), `board model-check` (3D model coverage), `board set-model REF [--model PATH] [--offset x,y,z] [--rotate x,y,z] [--scale x,y,z] [--clear]`, `board add-footprint --part ID --ref H1 --x --y [--rotation --side --lock]` (board-only mechanical parts), `board move REF --x --y --rotation --side --lock/--unlock`, `board set REF [--value V] [--mpn M]` (value mirrors to the schematic symbol), `board remove-footprint REF` (locked footprints must be unlocked), `board add-track`, `board add-via`, `board remove-track`, `board remove-via`, `board add-zone`, `board add-text`, `board import-plan`, `board check [--strict]`, `board render --out file.svg`, `board image --out file.png [--view 2d\|3d] [--engine native\|kicad\|auto] [--width N] [--height N] [--yaw DEG] [--pitch DEG]`, `board placement-pdf --out file.pdf`, `board step --out file.step [--board-only] [--fuse-shapes] [--timestamp TS] [--copper] [--silkscreen] [--drill-holes]` (AP214 3D assembly STEP) |
| Skills | `skill list`, `skill show <id>`, `skill add <file>`, `skill apply <id>`, `skill disable <id>`, `skill remove <id>`, `skill check` |
| Routing | `route [--optimize] [--place] [--joint] [--place-candidates N] [--refine N] [--place-iterations N] [--incremental --nets "A,B" | --footprint REF] [--grid] [--passes] [--attempts] [--seed] [--via-cost] [--via-costs] [--net-weight NET=W] [--neck-down-width] [--auto-neck-down] [--objective] [--neck-caps] [--routing-bin PATH] [--drc]` |
| Export | `gerber [--out DIR] [--zone-step MM]` (Gerber + Excellon, copper zone fill), `package [--out DIR] [--zone-step MM] [--allow-drc-errors]` (complete manufacturing package: gerbers, BOM/CPL, PDFs, PNGs, `manifest.json`, `gerbers.zip`, `package.zip`; blocked by failing native DRC unless `--allow-drc-errors`), `sch render`, `board render` (SVG), `step-import <file.step> [--out mesh.stl\|obj]` (STEP B-rep tessellation summary + optional STL/OBJ) |
| AI assistant | `ai status`, `ai setup --base-url URL --model NAME [--path P] [--api-key K\|--clear-api-key] [--temperature T] [--max-tokens N] [--timeout-secs N] [--system-prompt S\|--clear-system-prompt] [--reset]`, `ai ask [--text] [PROMPT...]` (stdin if no prompt; exit 2 + `{ok:false,error}` on failure), `ai chat` (stdin REPL; `/clear`, `/status`, `/exit`), `ai models` (`GET <root>/models`; exit 2 + `{ok:false,error}` on failure), `ai prompt`, `apply-actions --file actions.json` (apply explicit edit action batch / AI proposal object and save; all-or-nothing, max 20 actions) |
| Interfaces | `serve [--host 127.0.0.1] [--port 8765] [--no-open]`, `mcp` |

Exit codes: `0` success, `2` design/check failure (ERC error, DRC violation, BOM `--require-verified`
failure, skill check failure, routing incomplete), `1` usage/IO/runtime error. JSON is printed to
stdout; diagnostics go to stderr.

## Schematic, ERC and netlist

- Schematic model: symbols (`part_id`, reference, value, footprint variant, position, rotation,
  unit, DNP, lock), wire polylines, junctions, labels (`local`/`global`/`power`), no-connect
  flags, texts, functional block frames (`blocks`: name, sheet rect, optional `#rrggbb`
  color, member `symbols`, `custom` flag for user-defined blocks).
- Symbols use KiCad library convention (Y up in symbol definitions; flipped to sheet Y down on
  placement), so exported `.kicad_sch` connectivity matches sEDA netlist and pins.
- Connectivity: points coincident with wire segments/pins/labels/junctions are joined; same-name
  labels join through a hub; crossing wires connect only where a junction/label/wire endpoint
  exists.
- Net names: power > global > local label priority, otherwise deterministic
  `Net-(<REF>-<pin name/number>)`.
- ERC: `unknown_part`, `duplicate_reference`, `unannotated_reference`, `missing_footprint`,
  `pin_pad_mismatch`, `unconnected_pin`, `single_pin_net`, `output_conflict` (signal and power
  outputs), `power_not_driven`, `floating_label`, `multiple_net_names`, `nc_pin_connected`.
  `erc` prints a structured JSON report and exits 2 on errors.
- **Functional blocks (build 63+, expanded build 65)**: `seda sch block auto [--no-layout]
  [--reset]` classifies schematic symbols using library metadata (category, tags, name,
  description), reference prefixes and the extracted netlist:
  - `Power`: regulators / power conversion (category Power, tags ldo/regulator, LDO/DC-DC
    names), fuses, ferrite beads, virtual power flags (`#FLG`), power-only connectors,
    passives on power nets;
  - `Controller`: category/tags MCU/microcontroller/processor/FPGA and known MCU families,
    plus generic parts with bidirectional/tri-state pins or >=6 pins with IO (op-amps,
    timers, comparators, current-sense amplifiers);
  - `Interface`: RF / wireless modules (category RF, tags rf/wifi/ble/bluetooth/lora/nfc),
    USB-UART bridges, CAN/RS-485/Ethernet transceivers, motor drivers, and passives sharing
    their signal nets;
  - `Sensors`: category/tags sensor, IMU, barometer, accelerometer, gyroscope, magnetometer,
    temperature/humidity/proximity and common sensor part names (BMI270, BMP280/BMP580,
    LSM6, MPU6x, BME280, ...), checked before the generic IO-pin Controller rule;
  - `Indicators`: category/tags LED/indicator and passives on their nets (excluding LED
    drivers);
  - `Connectors`: category Connector, connector reference prefixes (J/P/JP/CN/CON/X/XS/XP),
    header/terminal/USB keywords, when wired to any non-power net;
  - `Other`: anything unclassified; 2-pin passives/discretes not sharing a signal net with a
    functional group, and passives otherwise join the group they serve (priority Controller,
    Interface, Sensors, Indicators, Connectors, Power).

  User-defined blocks (`sch block add --name NAME --refs "U1,C1" [--color #rrggbb]`, stored
  with `custom: true`) are preserved by later `auto` runs and laid out with the automatic
  groups; automatic members of a group whose name matches a custom block are merged into it.
  `--reset` (HTTP `reset: true`, MCP `reset`) discards custom blocks and rebuilds every group
  automatically. `remove --name`, `clear` manage frames.

  Layout (`auto`, unless `--no-layout`) rearranges every block (custom blocks first, then the
  automatic groups in the order above) into a grid inside titled frames (3 columns max per
  block, cell 46x40 mm, flow-wrapped rows with 14 mm gap), moving: symbols, pin-attached
  labels and no-connect markers, junctions on moved pins, wire vertices coinciding with moved
  pins, and free texts within 40 mm of a moved symbol (nearest symbol). Wires with pins on
  their segment interior are split at the pin before the vertex moves; wire segments between
  moved pins stretch between the new pin positions. The extracted netlist is compared before
  and after the move; if any net would change (for example a branch wire that only touches
  another wire's unmarked interior, or a label floating on a moving segment) the original
  placement is restored, the layout reports `layout_applied: false` with a warning, and the
  blocks frame the existing placement. Reports include `moved_symbols`, `moved_texts`,
  `preserved_custom_blocks` and `reset_custom`.

  Blocks are drawn (tinted dashed frame + filled title tab) by `sch render` (SVG), `sch pdf`,
  the Web editor schematic view, and written into `.kicad_sch` by `seda save` as top-level
  KiCad `rectangle` items (stroke dashed, color from the block palette/accent, no fill) with
  bold `text` titles above the top-left corner (KiCad 9/10 parse and render them);
  `sch describe` / `/api/state` expose `blocks`. HTTP:
  `{cmd:"schematic_blocks_auto", layout?, reset?}`, `{cmd:"schematic_blocks_clear"}`; Web
  palette commands organize/clear. Web **Block Diagram** tab (top-bar Blocks / center Block
  Diagram doc tab) renders an SVG block diagram from `GET /api/blockdiagram` (custom blocks
  first, then automatic classification, plus aggregated inter-block net connections, no
  project mutation); click a block to highlight connected edges and show their net labels,
  toggle Show net labels, Refresh, or Organize schematic blocks (runs `schematic_blocks_auto`
  with layout and reloads the diagram). MCP `seda_schematic_blocks` (`action`:
  auto|add|remove|clear; `layout`, `reset`).

## Independent component library

- **267 built-in parts** embedded from `library/builtin/*.json` (catalog + generated files,
  `seda lib list/search/show/lint`):
  - Hand-authored core (11): `R_0603`, `C_0603`, `LED_0603`, `Conn_01x02`, `Conn_01x04`,
    `AMS1117-3.3`, `ATtiny85-20SU`, `STM32F103C8T6`, `USB_C_16P`, `MountingHole_3.2mm`,
    `PWR_FLAG`.
  - Basic catalogs (148, generated by `library/generate_catalog.py`): 88 resistors
    (0402/0603/0805/1206 x 22 values: 0R, 10R, 22R, 47R, 100R, 220R, 330R, 470R, 1K, 1K5, 2K2,
    3K3, 4K7, 5K1, 10K, 22K, 33K, 47K, 68K, 100K, 470K, 1M; YAGEO RC series with single-L MPN
    suffix, e.g. RC0603FR-0710KL), 14 MLCC capacitors (0402 10nF/100nF, 0603 22pF/100nF/
    1uF/10uF, 0805 100nF/1uF/10uF/22uF, 1206 1uF/10uF/22uF/47uF; Samsung CL), 6
    inductors/ferrite beads (incl. 0603/0805 ferrite beads), 6 LEDs (0603/0805) + 3 diodes
    (1N4148W, 1N5819WS, SS34), 9 transistors/MOSFETs (S8050/S8550, 2N7002, AO3400A, AO3401A,
    BSS138, BC847B, MMBT3904, MMBT3906), 4 power regulators (AMS1117-5.0, XC6206P332MR,
    MCP1700-3302E/TT, LM7805 TO-220), 5 ICs (LM358DR, NE555DR, LM393DR, ATtiny85-20PU,
    ATmega328P-PU DIP-28), 8 connectors (1x03/05/06/08/10/12/16 headers, 1mm test point),
    5 mechanical/timing parts (6x6 tactile switch, 3225/HC-49S crystals, M2.2/M4.3 NPTH
    mounting holes).
  - **`drone_toy_fc` project set (46 parts, `catalog_drone_toy_fc.json`, generated by
    `library/import_kicad_project.py` from the project's `.kicad_sch/.kicad_pcb` + BOM CSV):**
    real symbol pin definitions and footprint pad geometry extracted for every BOM row —
    GD32F303CCT6 (LQFP-48), Si24R1 (QFN-20 + EPAD), TPS63031DSKR (WSON-10), LSM6DS3TR-C
    (LGA-14), BMP580 (LGA-10), 4× DRV8837DSGR (WSON-8), AO4407A (SOIC-8), AO3400A (SOT-23),
    XL-5050RGBW 8-pin RGBW LED, KT-0603B/R LEDs, SMF5.0A TVS, JFC2410-1500TS fuse,
    A1251WR-S-2P/4P PicoBlade 1.25 mm connectors, SRN4018 2.2uH, 0402 RF inductors
    (8.2/2.7/3.9nH), 16/8 MHz 3225 crystals, slide switch, 0402 resistors/capacitors with
    exact project MPNs and LCSC numbers (stored as sourcing notes; still DigiKey-unverified),
    and board-only pads (BAT± wire pads, antenna pad, 1x08 debug / 1x04 SWD pads).
  - **`drone-esp32-2e` P3 project set (62 parts, `catalog_drone_esp32_2e.json`, imported with
    the same script):** ESP32-S3FH4R2 (QFN-56), BMI270 (LGA-14), BMP580 (LGA-10), Si24R1
    (QFN-20), TPS63802DLAR, USBLC6-2SC6, INA181A1IDBVR, W25Q16/other P3 BOM rows, 0402/0603/
    0805/1210 passives (100n/1u/4u7/10u/22u/100u, 1p–33n C0G/X7R), PMEG3020ER-FS diodes,
    SI2333DDS P-MOSFET, AO3400A, 40/16 MHz crystals, U.FL connectors, JST PH/BT2.0 headers,
    B3U-1000P buttons, MSK12C02 slide switch, 2410 fuse, 0603 ferrite bead and RF inductors
    with project MPNs/LCSC numbers (USB-C 24-pin symbol trimmed to the 16 pads present in the
    project footprint). Generated by `library/import_kicad_project.py` from the P3_1.0.1
    schematic/PCB/BOM (0 pin/pad problems).
- **3D body metadata** on footprints (`body`): `kind` (`box`, `chip`, `led`, `ic`, `header`,
  `usbc`, `cylinder`), `size_mm` `[x,y,z]`, `offset_mm` `[x,y]`, optional `color` `#rrggbb`,
  optional `pins`. External 3D meshes: `model` path (ASCII/binary STL, OBJ or STEP, units mm, origin
  at footprint origin, z=0 at board top) + optional `model_scale`; relative paths resolve
  against the project directory, then the library file directory.
- Dense fine-pitch parts: `USB_C_16P` uses 0.22 mm wide pads on 0.5 mm pitch; with the default
  0.2 mm netclass clearance, route it with a fine grid (`seda route --place --grid 0.15`) as
  validated in the USB-C fixture. Footprints are simplified library placeholders; verify the
  mechanical land pattern against the chosen connector datasheet before manufacturing.
- Part schema `seda-part/1`: identity/MPN/manufacturer/lifecycle/ref prefix/BOM+board flags,
  `symbol` (Y-up body rect + pins with electrical type/orientation), `footprints` (package,
  SMD/THT pads with drill/plated, courtyard, pin→pad map, height), sourcing info, alternates.
- Lookup order: built-in → `<project>/library/*.json` → `<project>/.seda/library/*.json` →
  `project.library_paths`; later entries override by `id` with a warning.
- `lib lint` checks schema, unique pin numbers, pad coverage for every pin, pin_map integrity,
  pad sizes/drills, default footprint, missing MPN and unverified sourcing.
- **Sourcing honesty:** built-in parts carry real MPNs but their DigiKey stock/price
  verification entries are deliberately marked `verified: false`. `seda bom` reports them as
  warnings; `seda bom --require-verified` fails (exit 2) until verified sourcing entries are
  added. Per workspace rules, never claim a part is orderable without DigiKey confirmation.

## Design skills

Skill packs live in `C:\MCP\sEDA\skills` (embedded) and `<project>/.seda/skills` (enabled via
`skill add`/`skill apply`). Built-in skills:

| Skill | Purpose |
|---|---|
| `blinky-basics` | MCU + 3.3V LDO + LED: required parts/nets, VCC placement weight 2.0 |
| `usb-c-5v-sink` | USB-C 5V sink: regulator/decoupling requirements, VBUS/VCC weights, via cost 24 |
| `rf-short` | RF/clock focal routing: RF/ANT weight 4.0, CLK 3.0, via cost 30 |
| `drone-fc` | Drone FC routing preferences: RF/ANT/CLK/OSC weights, via cost 30, 0.2 mm grid, 12 passes, checklist |

A skill pack declares `parts.required/preferred/forbidden`, `checks`
(`min_part_count`, `required_net`), `bom` rules (`require_verified`, `forbidden_mpns`) and
`pcb` constraints (`fixed`, `net_weights`, `via_cost`, `grid_mm`, `route_passes`,
`plane_layers`). `skill apply` copies the pack to the project, records its SHA-256 in
`.seda/skills/index.json` and `project.applied_skills`, and `skill check` evaluates enabled
skills against the current schematic. `seda route` merges skill `pcb` constraints into sEDA-Routing
arguments (project defaults → skill → CLI overrides).

## sEDA-Routing bridge

1. `seda route` writes a clean work board (no tracks/vias) to
   `out/routing-work/<name>.kicad_pcb` + `.kicad_pro` (with netclasses/rules from the project)
   and `out/routing-work/<name>.requirements.json` (resolved per-net overrides, length groups and
   explicit diff pairs; passed as `--requirements` to `seda-routing plan`/`seda-routing optimize`).
2. Locates `seda-routing` via `--routing-bin` (legacy alias `--spcb`), `SEDA_ROUTING_BIN`
   (legacy `SPCB_BIN`), the bundled `seda-routing.exe` next to `seda.exe` (release
   payload/installer), PATH, or `sEDA-Routing/target/{release,debug}/seda-routing(.exe)`
   (including the embedded `sEDA/sEDA-Routing/` source subproject). Legacy `spcb(.exe)` /
   `sPCB-Routing/` are still found as fallbacks after the new names.
3. Runs:
   - `seda-routing plan --stage all` when `--place` is given, else `seda-routing plan --stage route`
     (adds `--auto-neck-down` when requested);
   - `seda-routing optimize` (multi-strategy width/grid/seed/via-cost sweep) with `--optimize`;
   - `--optimize --place`: a placement-only step (`seda-routing plan --stage place` into
     `out/plans/place`) imports the placement, re-exports the placed work board, and then runs
     `seda-routing optimize`. The placement step is reported in `placement_step` (its `ok` reflects the
     produced placement plan; the raw exit code may be 2 because placement-only validation has
     no routed connectivity yet).
   Net weights from `--net-weight`, project placement and skills are passed to `seda-routing plan`;
   `--fixed` receives skill-fixed references (locked footprints are also read from the board);
   skill `plane_layers` are passed as `--plane-layers`.
4. Imports `<name>.placement.json` and `<name>.route.json` from `out/plans` into the native
   board, saves native + KiCad files, runs native DRC and optionally `kicad-cli pcb drc`
   (`--drc`), and returns a structured report. Non-zero exit (2) if routing or any requested
   check is incomplete.
5. `--joint` (single placement+routing operation, routing-optimized placement): evaluates
   `--place-candidates` (default 2) seeded placements, routes each with `seda-routing optimize`,
   picks the best routing score, then performs up to `--refine` (default 6, 0 disables)
   incremental reroute evaluations moving high-wirelength footprints (centroid pull + compass
   neighbours) and accepting only score-improving, DRC-clean moves. Work files live under
   `out/routing-work/` (board/pro/requirements) and `out/plans/joint/{place_N,route_N,refine_N}/`.
   `--incremental --nets` / `--footprint` reroutes only affected nets on the current
   placement (existing copper preserved; incomplete plans are rejected before modifying the
   board).

### sEDA-Routing-first routing workflow (build 60+)

sEDA-Routing is the primary routing engine for every routing entry point (Web editor, CLI,
MCP). Build 60 adds project-level routing defaults, a routing dialog in the Web editor and a
normalized routing summary.

- **Project routing defaults** (`project.routing`, all optional/serde-defaulted so older
  projects load): `grid_mm`, `route_passes`, `attempts`, `via_cost`, `soft_penalty`
  (existing), plus `strategy` (`route` | `optimize` | `place` | `joint`; default mode
  offered by the Web dialog), `seed`, `objective` (`completion` | `width` | `vias`),
  `auto_neck_down`, `auto_neck_down_all`, `fine_retry`, `microvias`, `microvia_diameter`,
  `microvia_drill`, `via_pairs` (`LAYER:LAYER` pairs), `soft_pad_escape`, `no_stitch_vias`,
  `no_avoid_plane_voids`, `skip_zone_nets`. CLI/MCP flags override scalar defaults; boolean
  options are OR-combined with CLI flags; placement skill values still seed
  `grid_mm`/`route_passes`/`via_cost` when project values are unset. The same defaults drive
  `seda route` (all modes), incremental auto-route on footprint moves/previews
  (`move_and_reroute`, `preview_move_reroute`, `incremental_route`), joint refinement and the
  Web routing dialog.
- **CLI (`seda route`)**: new passthrough flags `--fine-retry`, `--neck-down-all` (requires
  `--neck-down-width W`), `--skip-zone-nets`, `--no-skip-existing`, `--grids`, `--seeds`,
  `--grid-offset-cells`, `--direction-penalty`, `--pth-transitions`, `--include-nets`,
  `--exclude-nets`, `--soft-penalty`; `--objective` is now optional and falls back to the
  project default (`completion`). `--optimize` maps `auto_neck_down` to `--rescue` and
  passes `--grids`/`--seeds`/`--skip-zone-nets`/`--include-nets`/`--exclude-nets`; `plan`
  passes `--auto-neck-down`, `--fine-retry`, `--neck-down-all`, `--skip-zone-nets`,
  `--grid-offset-cells`, `--direction-penalty`, `--pth-transitions`,
  `--include-nets`/`--exclude-nets`; both get the common via/plane flags (`--microvias`,
  `--microvia-diameter`, `--microvia-drill`, `--via-pairs`, `--soft-pad-escape`,
  `--no-stitch-vias`, `--no-avoid-plane-voids`, `--auto-neck-down-all`). `--joint` passes
  the objective, `--skip-zone-nets`, plane layers on the placement step and
  `--soft-penalty`/`--rescue` in refinement; `--incremental` passes the objective,
  `--rescue`, `--skip-zone-nets` and the common flags to `seda-routing optimize --include-nets`.
- **Route report summary**: every route mode now includes
  `summary: {mode, tracks, vias, length_mm, unrouted_count, unrouted_nets, best?, nets?}` in
  the JSON output (joint uses final metrics + best candidate; plan/optimize read the imported
  plan metrics; incremental reports its rerouted nets).
- **Web editor routing dialog** (Route button, palette `Route board with sEDA-Routing...`, or
  `Route board (saved settings)` for a one-click run with saved defaults): mode selector
  (Route only / Optimize / Place + route / Joint placement + routing / Incremental with nets
  or footprint), grid, passes, attempts, seed, via cost, soft penalty, objective, microvia
  diameter/drill, blind/buried via pairs, checkboxes for auto neck-down, auto neck-down all,
  fine retry, microvias, soft pad escape, no stitch vias, no avoid plane voids, skip zone
  nets, optional kicad-cli DRC, and "Remember as project routing defaults". After routing
  a result dialog shows mode, tracks, vias, routed length, unrouted nets, native DRC verdict
  and elapsed time; the raw JSON is placed in the Check panel. Routing posts
  `{cmd:"route", mode, ...}` (all `seda route` options accepted) and
  `{cmd:"update_routing", ...}` (validated, saved to `project.routing`; `null`/empty clears
  optional values); `/api/state` exposes `routing`.
- **MCP**: `seda_route` adds `mode`, `soft_penalty`, `neck_down_all`, `fine_retry`,
  `skip_zone_nets`, `no_skip_existing`, `grids`, `seeds`, `grid_offset_cells`,
  `direction_penalty`, `pth_transitions`, `include_nets`, `exclude_nets`.

## Firmware / behavior logic (build 61+)

The board's operating logic is designed in the same project as the schematic/PCB:
`project.firmware` holds the target controller, a signal map, reactive behavior rules and
optional custom code. It is validated against the schematic netlist, simulated tick by tick
and used to generate firmware skeletons.

- **Model** (`FirmwareDoc`, serde-defaulted): `target` (MCU symbol reference, e.g. `U2`),
  `language` (`arduino` | `c` | `micropython`, default `arduino`), `name` (output stem,
  default `firmware`), `signals` (`{name, pin, net?, direction, active_low, initial?,
  comment?}` where direction is `output` | `input` | `input_pullup`), `behaviors`
  (`{name?, when?, actions[], comment?}`) and `custom_code`.
- **Behavior grammar**: `when` is empty/`always` (every tick), `start` (once in setup /
  simulation step 1), or terms joined by `&&`: `NAME`, `!NAME`, `NAME == 0|1|high|low`,
  `NAME != ...`, `rise(NAME)`/`fall(NAME)` (input edges). Actions: `NAME = 0|1|low|high|off|on`
  or `NAME = toggle`. Writing to an input signal is rejected; `rise`/`fall` require an input.
- **Validation** (`seda firmware validate` / Web `firmware_validate`): target symbol exists,
  each signal's pin exists on the target part, is not a power pin, is assigned to only one
  signal and matches the schematic net (`net` is auto-filled from the schematic on
  `firmware add-signal` when omitted); rule grammar/references/directions are checked.
  Errors are returned as a list; exit code 2 for invalid documents.
- **CLI**: `seda firmware describe | set-target --ref U2 --language arduino --name blinky_fw |
  add-signal --name LED --pin 5 --direction output [--net N] [--active-low] [--initial-high]
  [--replace] | remove-signal --name X | add-behavior --name toggle --when "rise(BTN)" --do
  "LED = toggle" | remove-behavior --name X [--index N] | set-code --file F | --text S |
  --clear | validate | simulate [--steps N] [--input "BTN=0,1,0"]... [--stimulus file.json] |
  generate [--out DIR]`. Mutating commands save the project; outputs are JSON reports.
- **Simulation** (`seda firmware simulate`): deterministic tick simulation, outputs per step
  `{step, inputs:{}, outputs:{}, fired:[...]}` plus `final_outputs`. Stimulus maps input
  signals to level arrays (`--input "BTN=0,1,1,0,1"` or JSON `{"steps":N,"inputs":{"BTN":[0,1]}}`);
  missing values are 0; `steps` defaults to the longest stimulus.
- **Code generation** (`seda firmware generate`, default `<project>/firmware/`): writes
  `<name>.ino` / `<name>.c` / `<name>.py` and `pinmap.md`. Generated code defines pin macros
  (`PIN_<SIGNAL>`), state variables, input edge tracking, `setup()`/`loop()` (Arduino),
  `firmware_setup()`/`firmware_tick()` with HAL stubs (C) or `setup()`/`tick()` (MicroPython)
  implementing the behaviors, plus the custom code verbatim. Pin macros use the schematic pin
  number (comment shows pin name, e.g. `PB0`) - review pin numbering for your board core
  before flashing; skeletons are starting points, not board-core-verified builds. Validation
  errors abort generation.
- **Web editor "Logic" dock tab**: target MCU selector (auto-detected controller symbols with
  input/output/bidirectional pins), language, output name, signal rows (name, pin selector
  with schematic net hints, direction, active-low), behavior rows, custom code, stimulus
  field, and Save / Validate / Generate / Simulate buttons with inline validation/simulation/
  generated-file output; localized (ko/es) like the rest of the UI. HTTP commands:
  `update_firmware` (replace doc, saved), `firmware_validate` / `firmware_simulate` /
  `firmware_generate` (no save; accept an optional `firmware` override for unsaved edits);
  `/api/state` exposes `firmware`, `firmware_validation`, `mcu_candidates`.
- **MCP** (63 tools total): `seda_schematic_blocks`, `seda_firmware_describe`, `seda_firmware_set`,
  `seda_firmware_validate`, `seda_firmware_generate`, `seda_firmware_simulate`. The AI
  assistant system prompt also includes the firmware signal/behavior summary and validation
  status.

## Project undo/redo history (build 21+)

Every save whose project content actually changes records the previous native `.seda.json`
text into `<project>/.seda/history/undo/<timestamp>.json` (kept up to the last 20 snapshots)
before overwriting the native file; a new content-changing save clears `.seda/history/redo`.
No-op saves (same content revision) do not add history entries, and `--no-save` mutations do
not touch files/history until a later save.

- `seda --project <dir> undo` pops the newest undo snapshot, pushes the current native project
  onto the redo stack, restores the snapshot and regenerates KiCad mirrors plus `out/`
  artifacts **without** recording a new history entry (the snapshot file is removed from undo).
  `seda redo` mirrors the operation from the redo stack. JSON output:
  `{ok:true, action:"undo"|"redo", save:{revision, files, ...}, history:{undo, redo}}`.
  Empty stack -> error (exit 1).
- Web UI header **Undo** / **Redo** buttons are enabled from `/api/state` `history:{undo,redo}`
  counts and post `/api/command` `undo` / `redo` (which run the same restore-and-regenerate path
  and are not double-saved by the command pipeline). All editor commands, CLI/MCP mutations,
  `apply-actions` and AI-proposal **Apply** share the same save path, so any applied change can
  be undone.
- MCP `seda_undo` / `seda_redo` expose the same operations (63 tools total). History snapshots
  are plaintext native project JSON inside the project folder; deleting `.seda/history` simply
  clears undo/redo availability.

## Project archives (build 25+)

`seda --project <dir> archive export [--out FILE]` writes a portable deflated ZIP archive
(default `<project>/out/<name>.seda.zip`) using `seda_export::deflated_zip` (raw DEFLATE
method 8 when it shrinks an entry, otherwise stored; ZIP64 records for >32-bit sizes). It contains the
editable project sources, sorted by relative path: native `<name>.seda.json`, KiCad mirrors
(`.kicad_sch/.kicad_pcb/.kicad_pro`), `.seda/skills/**`, project `library/**`, `skills/**` and
other regular project files, plus `archive.json` (`seda-archive/1` manifest with tool version,
project name/revision, `created_unix` and per-file `{path, bytes, sha256}`). Excluded on
purpose: `out/`, `target/`, `.git/`, `.seda/history/` (undo snapshots), `.seda/ai.json` (API
keys), any `*.seda.zip` and symlinks (never followed). Output:
`{ok, out, name, revision, files, bytes}`.

`seda archive import --file FILE --dir DIR` reads the ZIP (`read_zip`, backwards-compatible
alias `read_stored_zip`: stored method 0 and deflate method 8, ZIP64 extra fields, CRC32 and
decompressed-size verified, no data descriptors, max 1000 entries / 256 MiB), rejects unsafe
entry paths (absolute, `..`, `.`, backslash, `:`, duplicates), optionally validates the
`archive.json` schema and SHA-256 hashes before writing anything, requires a root
`*.seda.json`, and requires `DIR` to be new or empty (no merging into existing projects). It
writes the files, loads the native project and runs the normal save (regenerating KiCad
mirrors and `out/` artifacts, including PDF/XLSX/CPL). Output:
`{ok, dir, name, revision, native, files, manifest, save:{...}}`.
MCP `seda_archive_export` (`project`, optional `out`) and `seda_archive_import` (`file`, `dir`)
expose the same operations (52 tools total). Archives are unencrypted; `archive.json` protects
integrity (tampering fails import), not confidentiality.

## PCB CAD and native DRC

`board sync` rebuilds footprint snapshots (pads, courtyard, pin→pad map, height) from the
schematic, keeps existing placement/locks, adds new footprints packed inside the outline and
removes stale ones; board-only mechanical footprints added with `board add-footprint` (e.g.
`MountingHole_3.2mm` NPTH holes) are preserved across sync. `board move` edits
placement/rotation/side/lock; `board add-track`, `board add-via`, `board add-zone`,
`board add-text` add CAD objects directly and `board remove-track`/`remove-via` delete them.

`board check` runs native DRC checks (cross-platform, no KiCad required):

- `outline` — closed outline polygon (>= 3 vertices, area > 0.5 mm²), non-adjacent edge
  self-intersection detection (bow-tie outlines), non-degenerate cutouts and cutout vertices
  inside the outline
- `footprints_inside_outline`, `courtyard_overlap` (same-side footprint courtyard intersections):
  `footprints_inside_outline` fails when any copper pad extends outside the board outline;
  a courtyard-only overhang (intended edge-mounted connector/switch) passes and is listed
  in the DRC `warnings` array
- `schematic_parity` — every on-board schematic symbol must exist on the board with matching
  part id, resolved footprint id and value; reports missing footprints (`run board sync`),
  stale board snapshots, extra non-board-only footprints not in the schematic, duplicate
  schematic/board references and unknown library parts. Board-only footprints are ignored.
- `track_width` — minimum width rule (+ warning when narrower than netclass width)
- `via_size` — diameter/drill/annular-ring rules
- `via_in_pad` - open via drill holes overlapping SMD pad copper on shared copper layers
  (solder wicking during reflow); reports `via of net ... at (x, y) drill ... overlaps SMD pad REF.N`
  for every overlap. Mirrors the sEDA-Routing validation check. For explicitly ordered filled/capped
  via processes set `design_rules.allow_via_in_pad = true` (`board rules --allow-via-in-pad [BOOL]`,
  `update_rules` HTTP/action `allow_via_in_pad`, MCP `seda_board_rules` `allow_via_in_pad`, AI
  `update_rules` schema, Web Rules checkbox "Allow filled via-in-pad"): the check then passes with
  `N via hole(s) in SMD pads allowed (filled/capped via process)` and `seda route` forwards
  `--allow-via-in-pad` to sEDA-Routing in plan/optimize/place/joint/incremental runs (default false).
- `pad_annular_ring` — plated through-hole pads: `(min(width, height) - drill) / 2` must be at
  least `design_rules.min_annular_ring` (default 0.13 mm; NPTH/SMD pads skipped)
- `clearance` — copper-to-copper clearance between different nets on shared layers (pads,
  track segments, vias; netclass clearance and design-rule floor)
- `zone_fill` — copper zone fill audit using the same scanline fill engine as native Gerber
  export at 0.25 mm step (build 12+): checks every non-keepout zone for a valid polygon, valid
  layer indices in the copper stack, and non-empty fill (zone fully blocked by keepout/outline/
  clearance or smaller than the fill step fails). Detail reports zone/filled-layer/pour-region/
  scanline-run counts; 0 zones passes with `no copper zones defined`.
- `connectivity` — every multi-pad net connected by pads/tracks/vias across layers, now
  including copper zone fill: scanline runs are grouped into connected **pour regions**
  (region DSU over adjacent-row overlapping runs, so separate pour islands stay separate);
  same-net pads/tracks/vias touching a filled pour region are unioned with that region node.
  Zone-only nets pass when a filled pour actually connects their pads; disconnected pad groups
  still fail. Detail mentions the number of zone fill layers included.
- `isolated_copper` ? net-assigned zone fill regions that touch no same-net pad, track or
  via are reported as isolated copper islands. Native scanline fill creates tiny single/few-cell
  pockets in dense areas (KiCad island-removal cleans these), so only islands >= 1.0 mm? are
  flagged; the detail shows connected regions and ignored tiny pockets. Unassigned (empty-net)
  zones are skipped.
- `starved_thermal` ? same-net plated through-hole pads inside a zone fill must have at
  least 2 of the 4 thermal-relief spokes connected to the pour (sampled inside the thermal
  gap along ?X/?Y from the pad with rotation-aware half extents; zone polygon membership and
  clearance ring modeled). Reports each pad/layer with the connected directions.
- `reference_plane` ? on 4+ layer boards with inner-layer zone fills, every outer-layer track
  segment midpoint must be referenced by copper on the adjacent inner plane (5 probes within
  ~0.25 mm); wide reference-plane voids are reported with net, layers and location. Boards
  with no inner plane fills (e.g. 2-layer) pass with `no inner reference-plane fills`.
- `impedance` ? for netclasses with `impedance_ohm` set, estimates single-ended
  characteristic impedance for each routed (net, layer, width) group from the dielectric
  stackup (`BoardDoc.dielectrics`: gap thickness, `epsilon_r`, material between copper
  layers) and nearest inner reference-plane layer(s) with zone fill: outer layers use an
  IPC-2141 microstrip formula, inner layers between two planes use IPC-2141 stripline,
  inner layers with one plane use microstrip; tolerance is
  `impedance_tolerance_pct` (default 10%). No dielectric stackup ? explicit finding instead
  of a bogus Z0; no `impedance_ohm` targets ? passes with
  `no impedance_ohm limits configured`. KiCad import reads stackup dielectric thickness /
  `epsilon_r` / material and export writes the stackup back to `.kicad_pcb`.
- `dangling_tracks` — stub detection for tracks with a non-empty net: both polyline endpoints
  must touch same-net copper on the track layer — a pad (circle/polygon overlap with half track
  width), a via spanning the layer, another track segment (or a non-adjacent own segment), or a
  same-net zone fill run. Unconnected endpoints are reported with track id, net, coordinate and
  layer; closed loops, zero-length tracks and empty-net graphic copper are skipped.
- `keepout` — copper primitives overlapping a keepout zone polygon on its layers
- `hole_clearance` — plated/non-plated pad holes and via holes to foreign copper and
  hole-to-hole spacing against `design_rules.hole_clearance`
- `board_edge_clearance` — copper pads (SMD + THT), track segments and vias vs **outline and
  cutout edges** against `design_rules.copper_edge_clearance` (default 0.3 mm); copper outside
  the outline or inside a cutout is reported. Pads use exact polygon/circle edge distance,
  tracks use segment-to-edge distance minus half width, vias use center distance minus radius.
- `hole_to_board_edge` — every drill hole (PTH/NPTH pad holes, via holes) keeps
  `design_rules.hole_to_board_edge` (default 0.3 mm) from outline and cutout edges; holes
  outside the outline or inside a cutout are reported.

- `net_length` ? total routed track length per net (polyline segments) against netclass
  `max_length_mm`; passes with `no max_length_mm limits configured` when unset.
- `diff_pair` ? length skew between `_P`/`_N`, `_DP`/`_DM` or `+`/`-` pair nets present in
  copper against the stricter `max_skew_mm` of the pair's netclasses; passes with
  `no max_skew_mm limits configured` (and lists candidate pairs) when unset. Via barrel length
  is not included in the measured length.
- `track_current_capacity` ? for netclasses with `max_current_a` set, estimates each track's
  IPC-2221 continuous current capacity from width, copper layer thickness from the stackup
  (default 0.035 mm = 1 oz when unset), external/internal layer coefficient (0.048 / 0.024)
  and a fixed 10 ?C temperature rise (`I = k * dT^0.44 * A^0.725`, A in mil?); tracks below
  the class limit are reported with track id/net/layer/width, capacity, required current,
  external/internal layer and copper thickness. Passes with `no max_current_a limits
  configured` when no class sets it (via current sharing is not modeled).
- `solder_mask_web` ? minimum gap between different-net pads sharing an outer side against
  `design_rules.solder_mask_web_mm` (default 0 = disabled); checks pad polygon/circle distance
  (our solder-mask openings equal pad copper, mask expansion is not modeled).
- `silkscreen_text` ? every board silkscreen text and visible footprint reference label
  (fixed 0.9 mm / 0.15 mm) against `design_rules.min_text_height` (default 0.8 mm) and
  `min_text_thickness` (default 0.06 mm); reports text id/reference, layer and actual vs
  minimum dimensions.
- `silkscreen_over_pad` ? opt-in clearance from silkscreen ink (5x7 bitmap glyph runs,
  rotated/mirrored per side) to exposed pad copper on the same outer side
  (`design_rules.silk_pad_clearance_mm`, default 0 = disabled); checks both board texts and
  footprint reference labels against SMD/THT pads and reports text/reference, layer, gap,
  required clearance and pad reference/pin/net.

DRC rules can be inspected or tuned without editing JSON by hand:
`seda --project <dir> board rules` prints `design_rules`; pass any of `--min-track-width`,
`--min-clearance`, `--min-via-diameter`, `--min-via-drill`, `--hole-clearance`,
`--copper-edge-clearance`, `--min-annular-ring`, `--hole-to-board-edge`, `--solder-mask-web`,
`--via-smd-clearance`, `--silk-pad-clearance`, `--min-text-height`, `--min-text-thickness`,
`--allow-via-in-pad [true|false]` to
update and save (negative/non-finite values rejected). MCP `seda_board_rules` exposes the same
read/update operation; older project files without `hole_to_board_edge` load with the 0.3 mm
default and older projects without `silk_pad_clearance_mm` load with 0 (disabled).

**Audited DRC waivers** (`project.drc_waivers`, build 15+): each waiver is
`{id, check, contains, reason}`. `check` matches a check name (e.g. `dangling_tracks`) or `*`;
`contains` is a substring of the violation item text (empty matches any item). Matching items
are removed from the check's `items`, and the check passes when no unwaived items remain
(its detail gets ` (N item(s) waived)`). Every suppressed item is preserved in the report under
`waived` as `{check, item, waiver_id, reason}` with `waived_count`, keeping a full audit trail;
native DRC collects the complete finding list (no 40-item truncation, build 75+), so a broad
waiver and `waived_count` cover every matching violation. Non-matching waivers have no effect. Manage them with
`seda --project <dir> board waiver list | add --check <name|*> --contains <substring> [--reason <text>] | remove <id>`
(waiver ids are deterministic `w-<8 hex>` from check/contains/reason; add with an existing id
updates it; empty check/contains rejected and add/remove save the project) or MCP
`seda_board_waivers` (`action: list|add|remove`). Waivers only suppress item-driven failures;
non-item failures (e.g. missing outline polygon) remain.

**Board statistics — `seda --project <dir> board stats` (`seda_board_stats` MCP / AI tool)**
returns `{ok, stats}` JSON with:
- `via_smd_clearance` - opt-in minimum copper edge clearance between a via and an SMD pad on a
  shared outer layer (`design_rules.via_smd_clearance_mm`, default 0 = disabled). Uses the via
  copper radius (`gap = distance(via center, pad) - via diameter/2`) so same-net vias whose
  annulus touches or approaches an SMD pad are flagged for solder-wicking risk even when the
  drill does not overlap the pad; reports via id/net/location, gap and pad reference/pin/net.
- `board`: summary, outline bbox, outline/cutout/net area (mm²), copper layer count/names,
  thickness, netclass count, applied skills;
- `components`: footprint count, top/bottom counts, board-only, locked, SMD/THT pad counts,
  courtyard area (mm²) and courtyard utilization % of the net board area;
- `copper`: total tracks, track segments, total track length (mm), min/max track width, vias,
  copper/keepout zone counts, texts, and `by_layer` (`index`, `name`, `tracks`,
  `track_segments`, `track_length_mm` for every copper layer);
- `nets`: sorted per-net rows (`name`, pad count, tracks, track segments, `track_length_mm`,
  vias, zones, track layers, zone layers);
- `drc`: native DRC summary (`ok`, `errors`, `waived_count`, `warnings`, `total_checks`,
  `failed_checks` with detail + item count, `waived_checks`).

Lengths/areas are rounded to 3 decimals; the command is read-only (no save). Useful for
length-aware routing review (RF/clock/USB), layer balance checks and quick quality gates.

Non-plated through-hole pads (`plated: false` in library footprints) carry no copper layers,
are exported as NPTH drills and are checked as NPTH holes. Zones are written to
`.kicad_pcb` as unfilled KiCad zone/keepout outlines (refill in KiCad before manufacturing);
native DRC audits the **native** scanline pour (same fill as native Gerber: 0.25 mm grid,
solid connection for SMD pads/tracks/vias, thermal-relief cross spokes on same-net plated
through-hole pads), not a KiCad-refilled pour. A zone whose cell count exceeds
the fill engine's 4M sample limit or that cannot be filled is reported as a `zone_fill` issue.

## Manufacturing package (`seda package`)

`seda --project <dir> package [--out DIR] [--zone-step MM] [--allow-drc-errors]` builds into
`<project>/out/package` by default.

**DRC quality gate (build 74+):** native DRC (all checks, including `via_in_pad`, clearance,
connectivity, isolated copper, unrouted/dangling tracks and reference-plane checks) runs before
any package file is written. If DRC fails and `--allow-drc-errors` is not passed, the command
returns exit code 2 with JSON `{ok:false, error, drc:{ok, errors, total_checks, failed_checks}}`
and writes nothing. With `--allow-drc-errors` the package is built, failed check names/details
are recorded in `manifest.drc` and result fields `drc_ok`/`drc_errors`/`drc_failed_checks`, and
a warning is added. `manifest.json` always includes the `drc` summary.

Package contents:

- `gerbers/` — native Gerber RS-274X + Excellon drills (see next section).
- `bom.csv`, `bom.xlsx`, `bom_jlc.csv` (JLCPCB-style `Comment,Designator,Footprint,LCSC Part #`).
- `cpl.csv` (detailed pick-and-place), `cpl_jlc.csv` (JLCPCB 5-column CPL, SMD + non-DNP).
- `schematic.pdf`, `placement.pdf` (A4 landscape), `board_2d.png`, `board_3d.png` (1200×900).
- `gerbers.zip` (build 16+, deflated in build 38) — ZIP with the flat Gerber/Excellon file names
  (`F_Cu.gtl`, `B_Cu.gbl`, `Edge_Cuts.gm1`, `PTH.drl`, `NPTH.drl`, …) for direct fab upload.
- `manifest.json` (`seda-package/1`) — tool version, project/revision, board counts, BOM/gerber
  summaries, `model_check` coverage report (`ok/total/resolved/missing_file/no_model/board_only/problems`),
  `archives: {gerbers, package}` and `files: [{path, bytes, sha256}]` for every
  listed artifact including `gerbers.zip`.
- `package.zip` (build 16+, deflated in build 38) — ZIP containing every file from `manifest.files`
  (under relative paths such as `gerbers/F_Cu.gtl`, `bom.xlsx`, `board_3d.png`, `gerbers.zip`)
  plus `manifest.json`. `package.zip` is intentionally not listed inside `manifest.json` (no
  self-hash); the command output reports `gerbers_zip`/`package_zip` paths, entry counts and
  byte sizes. Archives are deflated ZIP (raw DEFLATE method 8 when smaller, otherwise stored;
  UTF-8 names, deterministic fixed timestamp 2026-01-01) and the writer emits ZIP64 records
  automatically when entry sizes/offsets or entry counts exceed 32-bit limits; XLSX workbooks
  remain stored-entry ZIP for compatibility. ZIP extraction tools and Python `zipfile` read them.

The `seda_package` MCP tool runs the same command and returns the CLI JSON (including the new
archive fields).

## Gerber / Excellon export

`seda gerber [--out DIR]` writes into `<project>/out/gerbers` by default:

- Copper: `F_Cu.gtl`, `In1_Cu.g1`…, `B_Cu.gbl` (RS-274X, `%FSLAX46Y46*%`, `%MOMM*%`, apertures
  for pads/vias/tracks, flashes `D03`, draws `D01`).
- `Edge_Cuts.gm1` (outline + cutouts), `F_Mask.gts`/`B_Mask.gbs` (0.05 mm expansion, vias tented),
  `F_Paste.gtp`/`B_Paste.gbp` (SMD pads), `F_Silkscreen.gto`/`B_Silkscreen.gbo` (reference +
  board text rendered as 5×7 dot-matrix flashes), `PTH.drl`/`NPTH.drl` (Excellon, `METRIC`
  decimal, `FMAT,2`).
- All layers share one coordinate frame shifted so every coordinate is non-negative
  (Y flipped to Gerber Y-up); the report records `coordinate_offset_mm`.
- All copper layers are written even when empty. **Copper zones are filled natively** (build 5+)
  using a scanline solid-connection approximation: the zone polygon is sampled at
  `--zone-step` mm (default 0.25, range 0.05..2.0; MCP `zone_step_mm`), rows are merged into
  rectangular-aperture strokes, and samples too close to the zone boundary, board
  outline/cutouts (edge clearance), keepout polygons, or other-net pads/tracks/vias (netclass /
  zone / design-rule clearance) are excluded. Same-net SMD pads, tracks and vias connect solid
  to the pour; **same-net plated through-hole pads get thermal relief** (build 23+): the pad is
  surrounded by a clearance gap (zone/netclass/rules clearance) except for a cross-shaped
  orthogonal spoke corridor (nominal spoke width 0.4 mm, margin-aware and grid-quantized) that
  bridges the gap on all four sides. This improves solderability of THT joints in the native
  Gerber output and in the DRC `zone_fill`/connectivity audit (which use the same fill and see
  the spokes); SMD pads and vias remain direct connections and NPTH holes stay fully cleared.
  Report fields `zones_filled`, `zone_features`, `zone_step_mm` and a warning describe
  the fill; a zone whose cell count exceeds 4M is skipped with a warning (use a coarser step).
  The fill engine lives in `seda-cad` (`zone_fill_runs`) and is shared with the native DRC
  `zone_fill` audit, so connectivity/coverage results match the default 0.25 mm Gerber fill.
  Zone/keepout outlines are also exported to `.kicad_pcb` as unfilled KiCad zones (refill in
  KiCad for final sign-off when exact KiCad pour shape is required). Pad rotations are handled
  for 0/90/180/270° footprints (width/height swap); arbitrary-angle pad apertures are not
  rotated.

## Drawings, images and Excel BOM (build 3+ / v0.1.3+)

All outputs below are generated natively in pure Rust (no KiCad/LibreOffice/ImageMagick required)
and are cross-platform.

- **Schematic PDF — `seda sch pdf --out file.pdf`** (also written on `save` as
  `out/schematic.pdf`): single-page A4 landscape vector PDF (MediaBox 841.89 × 595.28 pt) with
  frame, title block (project, revision, net/symbol counts) and fit-to-page schematic drawing
  (symbols, pins, wires, junctions, labels, no-connects, references/values). ASCII text
  uses built-in PDF Type1 Helvetica fonts. When any drawn string contains non-ASCII
  characters (Korean, `?`, etc.), the exporter discovers a system Unicode TrueType font
  (`SEDA_PDF_FONT` env override; Windows `malgun.ttf` / `NotoSansKR-VF.ttf` / `arial.ttf`,
  macOS Arial Unicode / AppleGothic, Linux NanumGothic / UnDotum / NotoSansKR / DejaVuSans),
  encodes the string with exact per-glyph advance widths and embeds the font into the PDF as
  a deflated Type0 / CIDFontType2 font with `Identity-H` encoding, per-glyph `/W` widths and
  a `ToUnicode` CMap (text extraction and copy work). The document title uses UTF-16BE when
  non-ASCII. If no suitable font is available, non-ASCII characters fall back to `?`.
- **Component placement drawing PDF — `seda board placement-pdf --out file.pdf`** (also
  `out/placement.pdf` on save): A4 landscape. Page 1 is the placement drawing (board outline
  and cutouts, top-side courtyards in solid red, bottom-side courtyards in dashed blue, pin-1
  marker dot, reference/value/package labels, board size and legend). Following pages contain
  the placement coordinate table (Reference, Value, Package, Side, X/Y mm, Rotation, Locked,
  MPN, schematic vs board-only) with 28 rows per page. Unicode text in values, net/board
  names or the project name uses the same embedded-font path as the schematic PDF.
- **3D STEP assembly - `seda board step --out file.step [--board-only]`**: ISO-10303-21
  AP214 ASCII STEP with `MANIFOLD_SOLID_BREP` solids built from planar `ADVANCED_FACE`s
  (`PLANE` surfaces, `FACE_OUTER_BOUND` / `FACE_BOUND` loops of `EDGE_CURVE` + `LINE` edges)
  and analytic cylinders (`CYLINDRICAL_SURFACE` + `CIRCLE` full-circle edges + seam line),
  `CLOSED_SHELL`s, an `ADVANCED_BREP_SHAPE_REPRESENTATION` in a 3D unit context
  (`SI_UNIT(.MILLI.,.METRE.)`) and per-solid `COLOUR_RGB` presentation styles. The file is a
  product assembly: a root product (`SHAPE_REPRESENTATION` with the origin axis) plus one
  child product per board (`PCB`, world coordinates) and per component footprint (solids in
  footprint-local coordinates, placed by `ITEM_DEFINED_TRANSFORMATION` with the footprint
  origin and `(cos rot, -sin rot)` local X axis, attached through
  `NEXT_ASSEMBLY_USAGE_OCCURRENCE` / `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`). Board top is
  z = 0, substrate spans z = -thickness..0, component bodies sit above it; vertices/edges are
  shared within each solid (closed and consistently oriented). Component geometry comes from
  an external STL/OBJ/STEP model (closed manifold meshes only), the library procedural body,
  or a pad-extent fallback box - the same shapes as the 3D PNG preview. Closed components of
  external models become solids; open/non-manifold components are written as an open surface
  product `<ref>_surf` (`OPEN_SHELL` + `SHELL_BASED_SURFACE_MODEL` in a
  `MANIFOLD_SURFACE_SHAPE_REPRESENTATION`). Non-ASCII names use `\X2\...\X0\` Part 21
  escapes. `--board-only` skips components; `--fuse-shapes` unions the sub-parts of each
  procedural body with a BSP-tree CSG boolean union in footprint-local coordinates
  (connected sub-meshes are translated by deterministic 4-10 micron offsets to break exact
  coplanar contacts; analytic cylinders are tessellated as 24-gon prisms so cylinder bodies
  fuse with their pin blocks; polygons are clipped, T-junction vertices inserted into split
  edges and ear-clipped; the fused mesh is validated as a closed manifold and the export
  falls back to separate solids with a warning on failure; external meshes are never fused);
  `--timestamp TS` sets a fixed `FILE_NAME` timestamp (default current UTC). `--copper` adds
  copper solids on every layer in a `Copper` product: pads on each layer of their `layers`
  list (planar prism or analytic cylinder; plated THT pads become annular rings with their
  drill hole - 16-gon tube for circles, prism with 16-gon hole for polygons - plus a plated
  barrel tube with 0.025 mm wall spanning the outer surfaces), track segments as capsule
  prisms on outer and inner layers, and vias as plated annular tubes (outer/inner 16-gon
  walls + annular rings with the drill hole). Layer Z spans come from
  `CopperLayer.thickness_mm` and dielectric gap thicknesses (even share of the remaining
  board thickness when no dielectrics are defined). `--silkscreen` adds a `Silkscreen`
  open-surface product with flat quads
  (run-merged 5x7 bitmap pixels) for footprint references at `(fp.x, fp.y - 0.3)` and board
  texts on `F.*` (z = 0.01) or mirrored `B.*` layers (z = -board_thickness - 0.01). The JSON
  `--drill-holes` cuts pad/via drills into the PCB substrate solid as 16-gon holes (through
  the board thickness, top/bottom inner loops + wall quads; same solid count). The JSON
  report includes `solids`, `surfaces`, `components`, `fuse_shapes`, `copper`, `silkscreen`,
  `drill_holes` and `warnings`. `--out` is required (`seda save` does not write `out/board.step`).
- **STEP import - `seda step-import file.step [--out mesh.stl|obj]`**: parses the Part 21 DATA
  section (multi-line entities, complex entities, strings/escapes), reads `ADVANCED_FACE`
  bounds (`FACE_OUTER_BOUND`/`FACE_BOUND`), `EDGE_LOOP`/`ORIENTED_EDGE`/`EDGE_CURVE` with
  `LINE`, `CIRCLE`, `ELLIPSE` and `B_SPLINE_CURVE_WITH_KNOTS` (non-rational, Cox-de Boor /
  de Boor evaluation, trimmed by nearest-parameter scan + golden-section refinement)
  geometry (`SURFACE_CURVE`, `SEAM_CURVE`, `INTERSECTION_CURVE`, `TRIMMED_CURVE` wrappers
  resolved to their 3D basis curve), `VERTEX_POINT`/`CARTESIAN_POINT`,
  `AXIS2_PLACEMENT_3D`. Planar faces are projected and triangulated with distance-ordered
  nearest-vertex hole bridging + bounding-box-rejected ear clipping; circular/elliptic edges
  are sampled with at most 10 degree chords; `CYLINDRICAL_SURFACE` walls are tessellated at 15 degree steps
  between their axial bounds (full circles from closed `CIRCLE` edges, partial arcs from the
  angular span of loop vertices). Prints `{ok, file, solids, faces, cylinders, skipped_faces,
  triangles, names, bbox, warnings, mesh}`; `--out` writes ASCII STL or Wavefront OBJ (`.obj`).
  Unsupported surface types (cones, spheres, tori, B-spline/NURBS) are skipped, counted and
  listed in `warnings`. `CONICAL_SURFACE` faces are tessellated too: axial span from the loop
  vertices, radius `r(t) = radius + t * tan(semi_angle)`, angular span from closed circle
  edges or the largest loop-vertex gap at 15-degree steps, triangles oriented outward using
  the cone gradient (degenerate apex triangles skipped); the summary reports `cones`.
  Remaining unsupported surfaces (spheres, tori, B-spline/NURBS) are skipped and reported.
  Assembly transforms are applied: `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`
  -> complex `REPRESENTATION_RELATIONSHIP` + `REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION`
  -> `ITEM_DEFINED_TRANSFORMATION(local_axis, world_axis)` chains are resolved up to the root
  representation and every face is transformed to world coordinates (flat files without
  assembly relations use the identity). `.step`/`.stp` footprint models use the same parser
  in the 3D preview and STEP export.
- **2D PCB image — `seda board image --view 2d --out board_2d.png [--width 1200 --height 900]`**:
  top-down RGB PNG with board outline/cutouts, copper tracks (layer colours), pads (SMD/THT),
  vias, courtyard outlines, 5×7 bitmap reference designators and board texts.
- **3D PCB preview image — `seda board image --view 3d [--engine native|kicad|auto] --out board_3d.png`** (build 4+, STEP/colour/KiCad renderer build 76):
  isometric RGB PNG rendered by an in-house z-buffer rasterizer (2× supersampling, flat-shaded
  faces). Board substrate is the actual board outline polygon extruded to board thickness
  (ear-clipping triangulation for convex/concave outlines; cutouts shown as dark overlays),
  top copper tracks/pads/vias, and
  procedural component 3D bodies: SMD chips/LEDs with metallic end caps and LED lens, ICs with
  raised lead/solder boxes and pin-1 dimple, pin headers with dark plastic base + gold posts,
  USB-C metal shell with dark opening slot, cylinders, and generic boxes; footprint `body`
  metadata supplies dimensions/offset/colour. If a footprint has an external `model` file
  (STL ASCII/binary, OBJ or STEP), its triangles are rendered in footprint-local coordinates
  (scale via `model_scale`) instead of the procedural body; `${KIPRJMOD}` and
  `${KICAD*_3DMODEL_DIR}` variables are expanded (environment value or the local KiCad
  3dmodels directory discovered under Program Files) and each unique model file is parsed
  once per render (P3 1.0.4 resolves 129 STEP models). Component meshes use footprint body
  colours or reference/package category colours (black ICs/resistors, brown ceramic caps,
  white JST connectors, metal USB/crystals, LEDs); board/track/pad/via colours approximate
  green solder mask with exposed gold finish. Fallback for footprints without metadata is
  a synthesised oriented body from pad extents/package heuristics. Top and bottom copper,
  top/bottom silkscreen texts and visible footprint references render on the native scene
  (bottom-side parts sit below the substrate). Engines: `native` (default) is the pure-Rust renderer;
  `kicad` writes a temporary `.kicad_pcb` mirror (including `(model ...)` blocks), refills
  zones with `kicad-cli pcb drc --refill-zones --save-board` and runs
  `kicad-cli pcb render --quality high --floor --perspective --zoom 0.65 --rotate -45,0,45`
  for STEP models, silkscreen, mask and shadows; `auto` uses KiCad when installed and falls
  back to native. The Web editor 3D Preview dialog has two modes: **Interactive 3D** (offline
  WebGL viewer fed by `GET /api/model3d` binary vertex-color triangles: drag to orbit,
  Shift/right-drag pan, wheel zoom, Iso/Top/Bottom/Front/Back/Fit presets, auto-rotate and
  triangle stats) and **Image preview** (`GET /api/render3d?w=&h=&engine=`, PNG response,
  engine selector, refresh, PNG download; dragging the image switches to Interactive 3D and
  rotates the view; model coverage line from `/api/modelcheck`; **Save view PNG** exports the
  current WebGL view; **Edit 3D model...** modal assigns/clears model path and transforms and
  uploads local model files into `libs/3dmodels`; floor grid toggle). Build 88 adds AI `set_model`
  apply action. Build 93 adds routing dialog controls + unrouted reasons; Build 92 adds DRC result
  Locate cross-probing. Build 91 completes Web Rules panel
  fields/check names. Build 89 adds package manifest `model_check`. Build 85 adds MCP
  `seda_board_set_model`/`seda_model_check` and `seda_render`
  `pcb_3d` engine/yaw/pitch. Build 84 adds `board set-model` / `set_model` model+transform assignment.
  Build 83 fixes bottom-side procedural bodies in STEP and adds native camera
  `--yaw/--pitch` CLI + `/api/render3d` angles. Build 81 adds visible footprint reference silk in native 3D/WebGL + aligned
  STEP reference pose, and procedural fallback bodies in STEP export. Build 80 adds window-level
  mouse orbit/pan/zoom/fit handling and hints.
  Build 79 adds bottom copper/silkscreen and procedurally
  shaped fallback bodies for footprints without external models. Build 78 fixes silkscreen text
  anchoring (horizontal center, baseline at the anchor, rotated around the text box center)
  across the native 3D/2D renderers, WebGL mesh and STEP silkscreen output. Build 77 additions: model offset/rotation/scale XYZ
  import/export/application in native PNG and STEP export; smooth per-vertex normals,
  two-light/specular shading, top silkscreen 5x7 bitmap text, projected floor shadow on a
  light background, bottom-side footprints rendered below the board, package/refdes fallback
  height/colour estimates, and project-local `libs/3dmodels/<basename>` overrides when a
  referenced model file is missing. `seda board model-check` reports resolved, missing-file,
  no-model and board-only footprint counts with a problems list (exit 2 on gaps).
- **Excel BOM — `seda bom --format xlsx [--out bom.xlsx]`** (also `out/bom.xlsx` on save):
  real `.xlsx` workbook (stored-entry ZIP + SpreadsheetML, no external dependency) with
  **BOM** sheet (Item, Quantity, References, Value, MPN, LCSC, Manufacturer, Package,
  Footprint, Description, Lifecycle, SourcingVerified, DNP, Alternates, SourcingNote; bold
  frozen header, auto-filter, column widths) and **Issues** sheet (Severity, Code, Message).
  Validated with openpyxl and Python zip/XML parsing. Detailed CSV (`--format csv`) and
  Markdown (`--format md`) also carry the LCSC column (first LCSC sourcing entry, e.g. imported
  `drone_toy_fc` / `drone-esp32-2e` parts).
- **JLCPCB-style BOM — `seda bom --format jlc --out bom_jlc.csv`**: columns
  `Comment,Designator,Footprint,LCSC Part #`; DNP references are omitted and rows with no
  remaining references are skipped. LCSC numbers come from library sourcing entries; unmatched
  rows have an empty LCSC column and still need manual part selection in JLCPCB.
- **Pick-and-place / CPL (POS) — `seda pos [--out cpl.csv] [--format detailed|jlc] [--smd-only]`**
  (also `out/cpl.csv` on save): footprint-origin coordinates in mm from the board origin,
  normalized rotation 0..360°, layer `Top`/`Bottom`; board-only footprints (mounting holes,
  debug pads) are excluded. `detailed` columns: Designator, Mid X, Mid Y, Layer, Rotation,
  Value, Package, Footprint, MPN, LCSC, DNP (DNP from the schematic symbol). `jlc` outputs the
  5 JLCPCB CPL columns (Designator, Mid X, Mid Y, Layer, Rotation), omits DNP parts and is
  intended to be paired with `--smd-only` for SMT assembly. Coordinates/rotation follow sEDA's
  footprint origin/rotation; verify first-article placement and CPL rotation conventions for the
  chosen assembly house.
- MCP: `seda_bom` accepts `format: "jlc"`; `seda_render` target `pos_csv` writes a CPL CSV with
  optional `format` (`detailed`/`jlc`) and `smd_only`.
- PNG files use stored (uncompressed) zlib/deflate blocks for dependency-free output, so they
  are larger on disk (~3 MB for 1200×900 RGB); ASCII-only PDFs are compact vector files (a few KB), while PDFs containing non-ASCII text
  embed the full TrueType font (~7 MB with Malgun Gothic; font subsetting is not implemented).

## Built-in AI assistant (`seda ai`, Web UI AI panel)

- **OpenAI-compatible chat**: POSTs `{model, messages, temperature, max_tokens?, stream}`
  to `<base_url><path>` (default path `/chat/completions`) with an optional
  `Authorization: Bearer <key>` header. Works with OpenAI, OpenRouter, Ollama
  (`http://localhost:11434/v1`), LM Studio, vLLM and similar gateways. Pure Rust `ureq`
  client, no external runtime. Non-streaming callers (CLI `ai ask`/`ai chat`, MCP
  `seda_ai_ask`) send `stream:false`; the Web UI sends `stream:true` and receives streamed
  content deltas (`choices[0].delta.content`, plus array-part and legacy text forms) as SSE.
  If an upstream ignores `stream:true` and returns plain JSON, the reply is delivered once.
- **Project tools (function calling)**: every chat/completion request (CLI `ai ask`/
  `ai chat`, MCP `seda_ai_ask`, Web UI) advertises ten `tools` with `tool_choice: "auto"`
  (nine read-only tools plus `seda_propose_edit`):
  `seda_erc` (full ERC violations), `seda_drc` (every DRC check + items), `seda_bom` (grouped
  rows, LCSC, DNP, sourcing flags, issues), `seda_netlist` (nets, pins, pin maps),
  `seda_board` (summary, footprints with placement/side/lock/value/MPN, tracks, vias, zones,
  design rules), `seda_board_stats` (net lengths, layer usage, density, DRC summary),
  `seda_schematic` (symbols + counts + applied skills), `seda_search_library`
  (`query`, optional `limit` 1..30) and `seda_get_part` (`id`; summary, symbol pins, footprints
  with pin maps and default flag). Tool calls are executed **locally** against the native
  project (never remote), results are JSON capped at 16,000 chars, and the conversation loops
  (max 6 rounds / 16 tool calls) until the model answers. Invalid tool arguments/unknown parts
  are returned to the model as `{"error": ...}` tool messages. Tool activity is reported as
  `{"tool": "<name>"}` SSE events in the Web UI; final responses include `tools_used`. If an
  endpoint rejects the `tools` field (HTTP error, e.g. 400 model not supporting tools), the
  request is retried once without tools and plain chat continues. Non-streaming CLI/MCP replies
  are single JSON; streaming loops emit content deltas as they arrive.
- **AI edit proposals and explicit apply (build 20+)**: `seda_propose_edit` accepts
  `{summary, actions:[1..20]}` and validates the actions sequentially on a **clone** of the
  project via the shared action executor (`actions.rs`); nothing is saved. Validation failure
  returns `{ok:false,error}` to the model (so it can fix the proposal). On success the tool
  returns `{ok:true, proposal_id:"p-<8hex>", validated:true, committed:false, action_count,
  note}` and the final response gains `proposals:[{id, summary, actions, action_count}]` (max 5
  proposals per reply; duplicate ids deduped). Whitelisted actions (33 types, each has `type`):
  `move_footprint` (`reference`, optional `x`,`y`,`rotation`,`side`,`locked`), `update_footprint`
  (same + `value`,`mpn`), `set_model` (`reference`, optional `model`,`offset`/`rotation`/`scale`,
  or `clear:true`), `add_footprint` (`part`, optional `reference`,`rotation`,`side`,`locked`,
  required `x`,`y`; board-only), `remove_footprint` (`reference`), `update_symbol` (`reference`,
  optional `value`,`x`,`y`,`rotation`,`dnp`,`locked`), `add_part` (`part`, optional `reference`,
  `value`,`footprint_id`,`x`,`y`,`rotation`), `add_wire` (`points`: `"x,y;..."` or `[[x,y],...]`),
  `add_label` (`name`, `x`,`y` or `at`/`at_pin`, optional `kind`: local|global|power),
  `add_junction` / `add_nc` (`x`,`y` or `at`), `add_track` (`net`,`layer`, optional `width`,
  `points`), `add_via` (`net`,`x`,`y`, optional `diameter`,`drill`), `remove_track`/`remove_via`
  (`id`), `add_zone` (`net`, `layers`: `"F.Cu,B.Cu"` or `layer`, `points`/`polygon`, optional
  `keepout`,`clearance_mm`, `add_zone` also honors `keepout: true` with an optional/empty net),
  `remove_wire`/`remove_label`/`remove_zone` (`id`), `update_label` (`id`,`name`),
  `remove_junction`/`remove_nc` (`x`,`y`), `remove_symbol` (`reference`), `move_footprints`
  (`moves`: `[{reference,x?,y?,rotation?,side?,locked?}]`; references pre-validated),
  `set_outline` (`x0`,`y0`,`x1`,`y1` or `outline`: `"x0,y0,x1,y1"`), `set_layers`
  (`layers`: 2|4|6|8), `set_netclass` (`name`, optional positive `width`, `clearance`,
  `via_diameter`, `via_drill`, `nets`: `"A,B"` or `[..]`, exclusive assignment, `patterns`:
  wildcard net patterns `"USB_*,CC[12]"` or `[..]`), `remove_netclass` (`name`; Default cannot be
  removed), `update_rules` (any of the 13 rule fields, finite >= 0), `add_board_text`
  (`text`,`x`,`y`, optional `layer`,`size`), `update_routing` (any of `grid_mm`,`via_cost`,
  `soft_penalty`,`microvia_diameter`,`microvia_drill`,`route_passes`,`attempts`,`seed`,
  `strategy`,`objective`,`via_pairs`,`auto_neck_down`,`auto_neck_down_all`,`fine_retry`,
  `microvias`,`soft_pad_escape`,`no_stitch_vias`,`no_avoid_plane_voids`,`skip_zone_nets`;
  `null` clears optional values), `add_waiver` (`check`,`contains`, optional `reason`),
  `remove_waiver` (`id`); `move_and_reroute`/`preview_move_reroute` also accept `moves` arrays in build 39. Application
  routes (all explicit, all use the same executor): Web UI proposal card
  **Apply** (confirm dialog, posts `/api/command` `apply_actions`, adds an assistant note,
  refreshes state; **Dismiss** drops it), CLI `seda --project <dir> apply-actions --file <json>`
  (accepts an actions array, `{"actions":[...]}`, or a proposal object; saves unless
  `--no-save`), and MCP `seda_apply_actions` (`{actions}`, saves). Batches are applied in memory
  and saved only if every action succeeds (max 20 actions; failed batch persists nothing).
- **Streaming & model discovery**: `POST /api/ai/chat` with `stream:true` returns chunked
  `text/event-stream` events (`{"tool":"..."}` while a project tool runs, `{"delta":"..."}` per
  content chunk, then `{"done":true,"reply","model","usage","tools_used","proposals"}` or
  `{"error":"..."}`); errors before the first delta (missing config, upstream HTTP error) are
  also delivered as SSE error events. `seda ai models` / `GET /api/ai/models` /
  MCP `seda_ai_models` call `<root>/models` (root = base URL without a trailing
  `/chat/completions`), handling OpenAI `{data:[{id}]}` and Ollama-style `{models:[{name}]}`,
  returning sorted unique ids. The Web UI **Load models** button fills a model suggestion list
  (datalist).
- **Configuration precedence**: environment variables `SEDA_AI_BASE_URL`, `SEDA_AI_MODEL`,
  `SEDA_AI_PATH`, `SEDA_AI_API_KEY`, `SEDA_AI_TEMPERATURE`, `SEDA_AI_MAX_TOKENS`,
  `SEDA_AI_TIMEOUT_SECS` override `<project>/.seda/ai.json`. Create/update the file with
  `seda ai setup ...`, the Web UI **AI Settings** form or MCP `seda_ai_setup`. Defaults:
  temperature 0.2, timeout 120 s, max_tokens unset.
- **Project context system prompt**: built on every request from the current native project —
  project name/revision/layers/outline bbox, applied skills, schematic/net/BOM counts, ERC
  errors/warnings, up to 60 footprints and 50 nets, BOM notes, and native PCB DRC status
  (failed checks with details). Optional extra `system_prompt` from config is appended.
  `seda ai prompt` prints the compiled prompt without calling the network.
- **Conversation history**: UI/CLI/MCP send up to the last 30 non-empty `user`/`assistant`
  messages (other roles ignored, 12,000 chars per message, non-string content arrays joined).
  Each message must contain at least one user message. Errors are returned as
  `{ok:false,error}` (CLI `ai ask` exit code 2) and never crash the server.
- **Key handling**: `ai status` / `/api/ai/config` / Web pill / `doctor` expose only
  `has_api_key`, `key_source` (`env:SEDA_AI_API_KEY`, `file:.seda/ai.json`, `none`) and
  `env_overrides` — the key itself is never returned. File storage in `.seda/ai.json` is
  plaintext (project-local); prefer `SEDA_AI_API_KEY` when sharing or committing projects.
- **Terminal usage**: `seda ai ask "..."` prints JSON (`--text` for plain reply); with no
  prompt arguments it reads the prompt from stdin. `seda ai chat` loops line-by-line (each
  line is a user turn; keeps history; `/status` prints redacted config, `/clear` resets
  history, `/exit` quits).

## Web editor (`seda serve`) and MCP (`seda mcp`)

- `seda serve` binds loopback `127.0.0.1:8765` by default, serves the embedded single-file
  editor and `/api/state`, `/api/command`, `/api/health`, `/api/library` (GET `?query=&board=1&limit=`
  board-part library search for the Add Footprint UI), `/api/render3d` (GET
  `?w=&h=&engine=auto|native|kicad` returns a 3D preview PNG), `/api/model3d` (GET binary
  `SEDA3D01` triangle mesh for the WebGL viewer), `/api/modelcheck` (GET JSON model coverage
  report shared with `seda board model-check`), `/api/command` `set_model` (assign/clear
  footprint model path + offset/rotation/scale), `/api/upload-model` (POST raw STEP/STP/STL/OBJ
  into project `libs/3dmodels`), `/api/blockdiagram` (GET
  non-mutating functional blocks + inter-block net connections), `/api/ai/config` (GET redacted summary /
  POST settings patch), `/api/ai/models` (GET upstream model ids), `/api/ai/chat` (POST
  `{messages}` or `{prompt}`; add `"stream": true` for chunked SSE deltas). Each HTTP
  connection runs on its own thread so a long AI call does not block editor refreshes; project
  commands still serialize through normal save ordering per request. There is no
  authentication: do not bind to a non-loopback host on an untrusted network. `/api/state`
  includes `board.design_rules`, `board.netclasses` and `drc_waivers`; `/api/command` handles
  `update_rules` (finite >= 0 rule values, saved), `set_netclass` / `remove_netclass` (same
  validation/exclusive net assignment as CLI `board netclass`, saved), `waiver_add` (`check`,
  `contains`, `reason`; deterministic `w-...` id, saved) and `waiver_remove` (`id`, saved) in
  addition to the CAD/schematic tools.
- **Studio layout (build 27+)**: the embedded single-file editor is organised like a desktop EDA
  application: a top bar (project name, revision, save state, PCB/Schematic/Blocks segmented switch,
  Undo/Redo, Sync, Route, Check, 3D, Save and AI toggle), a left vertical tool rail (PCB: Select,
  Track, Via, Zone, Delete; Schematic: Select, Wire, Label, Junction, NC), a centre document tab
  bar with PCB Layout / Schematic / Block Diagram tabs, project statistics and the canvas viewport,
  a resizable right dock with five tabs
  (Inspect, Layers, Library, Rules, Check), the resizable AI Assistant panel, and a status bar
  (message, active tool, live cursor mm, grid, zoom, last check badge, undo/redo depth). All
  controls use system fonts with monospace numeric fields and inline SVG icons; there are no
  external assets or network dependencies.
- **Canvas interaction**: wheel zooms around the cursor; Shift+drag, middle-drag or Space+drag
  pans; **Fit** (F / button) and zoom buttons are in the viewport. HUD chips show the active tool,
  live X/Y mm, grid, and zoom percentage. The grid selector (PCB 0.25/0.5/1/2.5/5 mm, schematic
  1/2.5/5/10 mm) and snap toggle (G cycles) live in Layers; hidden layers are skipped for SMD
  pads, tracks and zones (vias and footprints stay visible), click a layer name to set the active
  layer, and **Dim inactive copper layers** de-emphasises non-active layers. Drawing tools snap
  PCB coordinates to the grid, draw a crosshair with a snap marker, show live length/angle (or
  zone size) annotations while drawing, and finish with double-click, right-click or Enter; Esc
  cancels. Hovering footprints, pads (net, SMD/THT, hole size), tracks (net, layer, width), vias
  and schematic symbols shows a cursor tooltip with selection highlights. PCB rendering draws the
  board outline/cutouts, translucent zone fills, tracks, SMD/THT pads with drills, vias,
  courtyards and reference pills; selecting a footprint also draws its pad numbers. Schematic
  rendering draws wires, junctions, no-connects, symbol bodies with pin stubs, pin numbers and
  names, reference labels above and values below the body, net labels and DNP badges.
- **Command palette and shortcuts**: Ctrl+K opens a searchable command palette with keyboard
  navigation (save, undo/redo, fit, zoom, grid/snap, tab switch, DRC/ERC, sync, route, dock
  panels, layer visibility/dim, add component/footprint, remove selected footprint, AI toggle and
  settings, shortcut help). Shortcuts: Ctrl+S save, Ctrl+Z / Ctrl+Y undo/redo, F fit, G grid
  cycle, S/T/V/Z/D PCB tools, S/W/L/J/N schematic tools, +/- zoom, ? shortcut help modal, Esc
  cancel drawing / close dialogs. Typing in inputs keeps native text editing.
- **Docked panels**: Inspect holds contextual tool options (net/layer/width, label name/kind), the
  selection inspector and a collapsible project summary. Layers holds canvas grid/snap/dim
  controls plus the copper layer list (visibility checkbox, colour dot, role, track count;
  **Show all**). Library holds **Add Board Footprint** (PCB) and **Add Component** (schematic)
  with debounced search and the existing `/api/library` commands. Rules holds the eight design
  rule inputs with **Apply Rules**, a **Netclasses** manager (rows show width/clearance/via
  metrics and net tags; **Edit** loads a class into the form, **Save** posts `set_netclass`,
  **Remove** confirms via a modal and posts `remove_netclass`; `Default` cannot be removed) and
  the audited **DRC Waivers** list/form. Check renders the formatted DRC/ERC report, raw JSON and
  a **Run DRC / ERC** button; running a check auto-switches to this pane and updates the dock tab
  badge, status bar badge and summary line. Selecting an object auto-opens Inspect. Dock and AI
  panel widths are resizable by dragging their splitters, and the active dock tab/widths are
  remembered in `localStorage`.
- **Properties inspector (`Select/Move` click)**: clicking a footprint on the PCB (or a symbol on
  the schematic) highlights it and opens editable fields. PCB footprint: Value, MPN, X/Y,
  rotation, side (top/bottom), locked; **Apply** sends one `update_footprint` command
  (`move_footprint` + `set_footprint_fields`), plus **Rotate 90°**, **Flip**, and **Remove**
  (custom modal confirm; locked footprints must be unlocked first - `/api/command`
  `remove_footprint`). A pad chip list shows pad numbers and nets. Value edits mirror to the
  matching schematic symbol so BOM/ERC stay consistent; removing a synced footprint keeps the
  symbol (Sync Board can re-add it). Schematic symbol: Value, X/Y, rotation, DNP, locked;
  **Apply** sends `update_symbol` (`move_symbol` + `set_symbol_field`, value mirrored to an
  existing board footprint), plus **Rotate 90°** and **Toggle DNP**. Selection is drawn with a
  blue outline and cleared by clicking empty canvas or switching tabs.
- **Formatted Check Result view**: clicking **Check** / **Run DRC / ERC** renders a readable report
  in the Check pane: a summary badge (DRC/ERC PASS or FAIL) with failed-check and waived counts,
  one row per check (`PASS`/`FAIL` badge, check name, detail), and for failing checks an item list
  where every violation has a **Waive** button. Clicking **Waive** opens a custom modal asking
  for an audit reason and sends `/api/command` `waiver_add` with `check = check.name`,
  `contains = <full item text>`, `reason`; on success the editor refreshes state/waivers and
  re-runs DRC automatically so the item moves into the `waived` audit line. ERC results list
  `[code] message` rows with refs and warn/err badges. Raw JSON remains in `#check-result`.
- **AI Assistant panel** (resizable, toggled from the top bar or rail, open by default): shows a
  readiness pill (`ready - <model>` or `not configured`), a collapsible settings form (Base URL,
  Model with datalist + **Load models**, Path, API key password field, temperature, timeout,
  extra system prompt, Save / Clear Key / Clear Prompt), scrollable chat history, quick prompts
  (**Design review**, **ERC/BOM status**, **Next steps**, **Fix DRC**), input box (Enter sends,
  Shift+Enter newline), Send, **Stop** (aborts the fetch; partial streamed text is kept with
  `[stopped]`) and Clear. Assistant replies are rendered with a safe Markdown-lite renderer
  (headings, paragraphs, lists, bold, inline code and fenced code blocks built from DOM text
  nodes, never HTML injection) and expose a per-message **Copy** button. Replies stream
  token-by-token into the bubble; while a read-only project tool runs, the bubble shows
  `Using project tool: <name>...` and the status bar shows `AI is calling project tool: <name>`.
  If the stream fails or ends early the pending user message is restored to the input when no
  text arrived; a partial reply is kept and the error bubble is shown. "Not configured" errors
  auto-open the settings form. Chat history is persisted in browser `localStorage` per project
  (`seda.ai.chat.<name>`, last 40 messages) and restored on reload; **Clear** removes the stored
  conversation. If the model returns edit proposals, the panel renders a **Proposed edits** card
  per proposal (summary, action count, pretty-printed actions JSON, **Apply** and **Dismiss**
  buttons). **Apply** asks for confirmation in a custom modal, posts `apply_actions`, appends an
  assistant note `Applied proposal: ... (N action(s))` to chat history and refreshes the editor;
  **Dismiss** removes the card. Proposal cards live in page memory (not persisted to
  `localStorage`).
- **Modal dialogs & notifications**: custom modal dialogs replace browser `prompt`/`confirm` for
  confirmations, waiver reasons and shortcut help. Transient toasts show command successes and
  errors near the lower-right canvas corner; errors are also highlighted in the status bar.
- `seda_render` supports targets `pcb`/`schematic` (SVG), `pcb_2d`/`pcb_3d` (PNG, optional
  `width`/`height`), `schematic_pdf`, `placement_pdf`, `step` (AP214 3D board assembly STEP)
  and `pos_csv` (CPL CSV with optional `format`/`smd_only`); `seda_step_import` (`file`, optional
  `out`) tessellates a STEP file into a mesh summary and optional STL/OBJ without requiring a
  project; the `step` render target also accepts `board_only`, `fuse_shapes`, `timestamp`,
  `copper`, `silkscreen` and `drill_holes`; `seda_bom` accepts `format: "xlsx"` (defaults to `out/bom.xlsx`) and
  `"jlc"` (defaults to `out/bom_jlc.csv`) when `out` is omitted.
- `seda_package` MCP tool builds the complete manufacturing package (same as CLI `package`).
- AI MCP tools: `seda_ai_status` (redacted config summary), `seda_ai_setup` (same fields as
  `seda ai setup`, including `reset`/`clear_api_key`/`clear_system_prompt`), `seda_ai_ask`
  (`prompt` one-shot or `messages` history; returns `{ok, reply, model, usage, tools_used?,
  proposals?}` and can call the nine read-only tools and `seda_propose_edit`), `seda_ai_models`
  (upstream model ids via `GET <root>/models`).
- MCP tools (56): `seda_project_new`, `seda_project_info`, `seda_save`,
  `seda_kicad_import`, `seda_kicad_import_sch`,
  `seda_library_search`, `seda_library_get`, `seda_library_verify`, `seda_schematic_describe`,
  `seda_schematic_add_part`, `seda_schematic_connect`, `seda_schematic_wire`,
  `seda_schematic_label`, `seda_schematic_add_junction`, `seda_schematic_add_nc`, `seda_erc`,
  `seda_netlist`, `seda_bom`, `seda_board_sync`, `seda_board_describe`, `seda_board_setup`,
  `seda_board_move`, `seda_board_set`, `seda_board_rules`, `seda_board_netclass`, `seda_board_waivers`,
  `seda_board_stats`, `seda_apply_actions`, `seda_archive_export`, `seda_archive_import`,
  `seda_undo`, `seda_redo`, `seda_board_remove_footprint`,
  `seda_board_add_footprint`, `seda_board_add_track`, `seda_board_add_via`,
  `seda_board_add_zone`, `seda_board_add_text`, `seda_board_remove_track`,
  `seda_board_remove_via`, `seda_board_check`,
  `seda_render`, `seda_skill_list`, `seda_skill_show`, `seda_skill_apply`, `seda_skill_add`,
  `seda_skill_check`, `seda_route`, `seda_export_gerber`, `seda_package`, `seda_ai_status`,
  `seda_ai_setup`, `seda_ai_ask`, `seda_ai_models`, plus `seda_schematic_move` and
  `seda_schematic_set`. `seda_board_set` updates value/MPN (value mirrored to schematic);
  `seda_board_rules` reads or updates DRC design rules (values >= 0, saved when changed);
  `seda_board_waivers` lists/adds/removes audited DRC waivers (`action`, `id`, `check`,
  `contains`, `reason`); `seda_board_netclass` lists/sets/removes netclasses (`action`, `name`,
  `width`, `clearance`, `via_diameter`, `via_drill`, `nets`); `seda_board_stats` returns the read-only board statistics/DRC summary
  (`{ok, stats}`); `seda_apply_actions` applies an explicit 1..20 action batch (same whitelist
  as `seda_propose_edit`) and saves, intended for user/agent-confirmed proposal application;
  `seda_undo` / `seda_redo` restore the previous/undone project snapshot and regenerate
  mirrors/outputs while maintaining the opposite history stack; `seda_archive_export` /
  `seda_archive_import` pack/unpack portable project archives (sources + manifest, excluding
  out/, history and `.seda/ai.json`); `seda_kicad_import` (`pcb`, `dir`, optional `name`,
  `pro`, `force`) and `seda_kicad_import_sch` (`sch`, `dir`, optional `name`, `force`) create
  new board-only/schematic-only projects from KiCad files (same shared flow as CLI
  `import-kicad` / `import-kicad-sch`); `seda_board_remove_footprint` removes by reference
  with lock protection.
  Responses include `content` text and `structuredContent: {ok, output}`; tool errors set
  `isError: true` with structured `{ok:false, error}`.

## Build, test and cross-platform notes

```bash
cargo build --release        # target/release/seda(.exe) + seda-gui(.exe) (v0.1.103, build 103)
cargo test --workspace       # 150 tests
```

- **Release distribution (`scripts/make_dist.ps1`)**: run
  `powershell -ExecutionPolicy Bypass -File scripts\make_dist.ps1 [-SkipBuild] [-SkipInstaller]`
  to build the release binaries (unless `-SkipBuild`) and package `dist\seda-<version>-win64\`
  with `seda-gui.exe` (native window app), `seda.exe` (CLI), `README.md`, `RELEASE_NOTES.md`
  (version, commit, UTC build time, sizes, SHA-256, quick start), `LICENSE`, `docs\` and the
  `examples\blinky` sample project, plus a portable
  `dist\seda-<version>-win64.zip` (forward-slash entry names with the folder prefix),
  `dist\seda-<version>-setup.exe` (Inno Setup installer, unless `-SkipInstaller`),
  `dist\seda.exe` (latest standalone copy) and `dist\SHA256SUMS.txt` (every packaged file,
  the zip and the installer). `dist/` is gitignored.
- **Windows installer (`scripts/make_installer.ps1`, `scripts/seda.iss`, build 64+)**:
  Inno Setup 6.3+ script (`ISCC.exe`, auto-detected under
  `%LOCALAPPDATA%\Programs\Inno Setup 6`, `C:\Program Files (x86)\Inno Setup 6` or via
  `-Iscc`; install with `winget install --id JRSoftware.InnoSetup --scope user`). Output
  `dist\seda-<version>-setup.exe`, also hashed in `SHA256SUMS.txt`. `seda.iss` is UTF-8 with
  BOM (Korean/Spanish custom messages). `DefaultDirName={autopf}\SYUBEA\sEDA`:
  `C:\Program Files\SYUBEA\sEDA` for the default all-users install (admin approval),
  `%LOCALAPPDATA%\Programs\SYUBEA\sEDA` for `/CURRENTUSER` or the non-admin "Install for
  me only" wizard choice. Wizard languages: English (fallback), Korean, Spanish; modern
  style with a generated 138x140 small image (`scripts/make_wizard_image.py` ->
  `scripts/installer/wizard-small.bmp`). Payload is the `dist\seda-<version>-win64` folder.
  Tasks page options (all `checkedonce`, i.e. checked by default on a first install and
  remembered across upgrades): `startmenuicon` creates Start Menu shortcuts (`sEDA`,
  `sEDA CLI`, uninstall in group `sEDA`), `desktopicon` creates `{autodesktop}\sEDA`, and
  `addtopath` appends the install folder once to HKLM system PATH in admin mode or HKCU user
  PATH in per-user mode, broadcasts `WM_SETTINGCHANGE` so new terminals see `seda`, and
  removes the entry on uninstall. Deselecting a task creates no shortcut for it; uninstall
  removes the shortcuts Inno Setup created. Stable AppId `{8E5C7C2A-9B31-4F0B-9D7F-3E7A6C1B2D40}`; upgrades refresh
  `docs\` and `examples\` and keep user projects outside `{app}`. `x64compatible`,
  `MinVersion=10.0`, `SetupLogging=yes`. The installer is not code-signed.

- **Versioning rule:** workspace version is always `0.1.<build>`; increment the build number by
  1 for each improvement pass (build 103 = `0.1.103`). No `0.2.x`/`0.3.x` versions are used going
  forward; earlier commit messages labeled v0.2.0 / v0.3.0 map to builds 1 / 2.

- Pure Rust workspace, no platform-specific runtime dependencies in the normal path. Embedded
  HTML/JS editor assets; std-only HTTP server; atomic file writes; path handling via
  `PathBuf`/`Path`; no hardcoded user/machine paths. Windows static CRT via `.cargo/config.toml`.
- Targets: Windows x64, macOS arm64/x64, Linux x64. CI matrix
  (`.github/workflows/ci.yml`) runs `cargo test --workspace` and `cargo build --release` on
  `windows-latest`, `macos-latest`, `ubuntu-latest`.
- Environment overrides: `SEDA_HOME` (reported by `doctor`; also holds the launcher's
  default `demo` project), `SEDA_LAUNCH_PORT` (launcher/GUI base port, default 8765),
  `SEDA_LAUNCH_NO_OPEN` (CLI launcher does not open the browser),
  `SEDA_GUI_AUTO_CLOSE_MS` (native window auto-close delay for tests); editor URL query
  `?lang=ko|es|en` selects the UI language for that page load; `SEDA_ROUTING_BIN`, `KICAD_CLI`, `PATH`,
  and the AI assistant variables `SEDA_AI_BASE_URL`, `SEDA_AI_MODEL`, `SEDA_AI_PATH`,
  `SEDA_AI_API_KEY`, `SEDA_AI_TEMPERATURE`, `SEDA_AI_MAX_TOKENS`, `SEDA_AI_TIMEOUT_SECS`
  (key only reported as a boolean by `doctor`).
- **Verified locally on Windows (KiCad 10.0.9):** `examples/blinky` workflow (7 footprints,
  4 nets, 22 pads, 1 track via `sEDA-Routing plan --stage all` + 1 via) →
  `kicad-cli sch export netlist` nets match sEDA netlist (4 nets, same pins) →
  `kicad-cli pcb drc`: 0 errors, 0 unconnected items, 0 schematic parity items (only 2
  silkscreen-over-copper warnings + 7 footprint-library-not-found warnings) →
  `seda gerber` emits 11 files (2 copper, masks, paste, silk, outline, PTH/NPTH drills).
  Native DRC (including `hole_clearance`: 3 drill holes), ERC and BOM pass.
  `seda route --optimize --via-costs 12,30 --drc` also succeeds (candidate selection, native
  DRC pass, KiCad DRC 0 errors / 0 unconnected).
- **USB-C + LDO fixture (new library parts, KiCad 10.0.9):** `USB_C_16P` (9 symbol pins mapped
  to 16 pads, 12 SMD + 4 THT shield) + `AMS1117-3.3` + decoupling caps + pull-down resistors:
  ERC 0 errors/0 warnings after PWR_FLAG on GND; `board sync` creates 16-pad USB-C footprint with
  VBUS/GND nets on the mapped pads; `seda route --place --grid 0.15 --passes 12 --drc` routes
  3/3 nets (13 tracks, 0 vias), native DRC passes, KiCad DRC 0 errors / 0 unconnected / 0 parity
  (warnings only). `STM32F103C8T6` (48 pins, LQFP-48 48 pads) and USB-C pass library lint.
- **v0.1.3 (build 3) output validation:** `examples/blinky` copy `seda save` writes
  `out/schematic.pdf` (1 page), `out/placement.pdf` (2 pages), `out/bom.xlsx` (14.5 KB) natively
  plus native/KiCad files. PyMuPDF/PyPDF2 confirm A4 landscape MediaBox 841.89 × 595.28 pt and
  text extraction; rendered previews checked visually. openpyxl loads `bom.xlsx` with sheets
  `BOM` (7 rows incl. header) and `Issues`; all XML parts parse. `seda board image --view 2d`
  and `--view 3d` produce 1200×900 PNGs (0.04 s / 0.08 s); PNGs visually checked (2D board
  layout; 3D isometric board with top copper traces and component bodies).
- **v0.1.65 (build 65) schematic blocks follow-up validation:**
  `cargo test --workspace -j 2` 150 tests pass (32 binaries; new `seda-schematic` blocks
  tests x4: metadata/tags classification Sensors/Interface/Controller, custom-block
  preservation + `--reset`, wire-aware layout moving wire vertices and free texts, unsafe-wire
  fallback preserving the netlist and positions; extended CLI/HTTP integration checks
  `.kicad_sch` dashed block rectangles + titles, custom preserve/reset, HTTP `reset` flag and
  `custom` field). `python scripts/check_i18n.py`: OK (654 keys, no UI string changes).
  KiCad CLI 10.0.9 and 9.0 `sch export netlist` and `sch export svg` on the saved blinky
  `.kicad_sch` exit 0; 3 dashed colored rectangles and bold `Power`/`Controller`/`Indicators`
  titles appear in the KiCad SVG output; netlist unchanged. Release package
  `dist/seda-0.1.65-win64.zip` (16 entries) and `dist/seda-0.1.65-setup.exe`;
  `SHA256SUMS.txt` 18/18 verified; extracted-zip restricted-PATH GUI check (`/api/health`
  0.1.65, `sEDA - demo` window, exit 0); installer silent check (all tasks, `TASKS=""`,
  uninstall, default per-user folder).
- **v0.1.64 (build 64) Windows installer validation:**
  `cargo test --workspace -j 2` 146 tests pass (32 binaries); `scripts\check_i18n.py` OK.
  Inno Setup 6.7.3 build: `scripts\make_dist.ps1 -SkipBuild` emits the 16-entry portable zip
  `dist\seda-0.1.64-win64.zip` and `dist\seda-0.1.64-setup.exe`; `SHA256SUMS.txt` 18/18
  entries verified; setup VERSIONINFO 0.1.64.0 / sEDA / SYUBEA. Silent per-user install
  (`/CURRENTUSER /DIR=<temp>`, all tasks): payload files, docs and examples installed,
  Start Menu shortcuts `sEDA`, `sEDA CLI`, `Uninstall sEDA`, desktop shortcut `sEDA.lnk`,
  uninstall registry entry, installed `seda.exe --version` -> 0.1.64; install with
  `/TASKS=""` creates no Start Menu folder and no desktop icon; default per-user destination without `/DIR` is
  `%LOCALAPPDATA%\Programs\SYUBEA\sEDA` (all-users default `{autopf}\SYUBEA\sEDA` =
  `C:\Program Files\SYUBEA\sEDA`). PATH task validation (HKCU): appends the install folder
  exactly once, repeat install does not duplicate, uninstall restores the original PATH
  value; uninstaller removes the app folder, shortcuts and uninstall entry. Upgrade
  validation: 0.1.63 setup then 0.1.64 setup over the same folder updates the binaries to
  0.1.64. Extracted-zip release check under restricted `PATH=System32` serves `/api/health`
  0.1.64 and launches the native window `sEDA - demo`, exit 0.
- **v0.1.63 (build 63) schematic functional blocks validation:**
  `cargo test --workspace -j 2` 146 tests pass (new seda-schematic `blocks::tests::*` x4:
  blinky-like classification -> Power [#FLG1,#FLG2,C1,C2,J1,U1] / Controller [U2] /
  Indicators [D1,R1]; layout preserves the netlist, moves labels, keeps symbols inside
  non-overlapping blocks; `--no-layout` and wires-present keep positions; manual
  add/remove/clear validation. Integration `schematic_blocks_cli_render_and_serve`:
  `sch block auto` on the blinky project (netlist identical before/after, 3 blocks,
  saved, moved symbols + labels), SVG block titles + 3 dashed frames, PDF output, manual
  add/duplicate/remove/clear, `--no-layout`, HTTP `schematic_blocks_clear` /
  `schematic_blocks_auto` and `/api/state` `schematic.blocks`; MCP tool count 63).
  - `python scripts/check_i18n.py`: keys ko=654/es=654, rules 32/32, static uncovered 0,
    `node --check` ok.
  - Headless Chrome CDP (ko/es) on a blinky copy: palette `Organize schematic into
    functional blocks` -> 3 blocks (Power: #FLG1,#FLG2,C1,C2,J1,U1; Controller: U2;
    Indicators: D1,R1) drawn as tinted dashed frames with title tabs in the schematic
    view, view auto-fitted, status `회로도를 3개 기능 블록으로 정리했습니다`; palette clear
    removes them (Spanish status `Bloques del esquemático borrados`); 0 console errors;
    screenshot checked.
  - Release package `dist/seda-0.1.63-win64.zip` rebuilt and verified (17/17 hashes,
    restricted PATH GUI launch).
- **v0.1.61 (build 61) firmware / behavior logic design validation:**
  `cargo test --workspace -j 2`: 141 tests pass (new: seda-core
  `firmware_doc_defaults_and_roundtrip`; seda-cli firmware unit tests x7 (condition/action
  grammar, ATtiny85 pin/net/power-pin validation, rule error reporting, rise/fall/toggle/
  start/always simulation, stimulus validation, 3-language codegen + pin map + abort on
  validation errors, JSON aliases/defaults); integration `firmware_cli_workflow_and_validation`
  (ATtiny85 fixture: describe candidates, set-target, auto net fill, add signal/behavior/
  custom code, validate, simulate BTN=0,1,1,0,1 -> LED=0,1,1,1,0, generate .ino + pinmap,
  power-pin and input-write errors, generation abort, native project persistence) and
  `serve_firmware_state_update_generate_simulate` (state.firmware / firmware_validation /
  mcu_candidates, unsaved validate override, simulate over HTTP, bad stimulus error,
  generate to <project>/firmware, update_firmware save + validation)).
  - `python scripts/check_i18n.py`: keys ko=649 es=649, rules 32/32, 5 data-i18n-html blocks,
    static uncovered 0, `node --check` ok.
  - Headless Chrome CDP (ko/es) against `seda serve`: Logic dock tab shows Korean labels,
    auto-detected U2 target (6 signal pins), 2 signals + 2 behaviors; Validate/Simulate
    (5 steps: LED 0,1,1,1,0)/Generate (blinky_fw.ino 1299 B + pinmap.md 427 B) work; adding
    a `fall(BTN) -> LED = 0` behavior and Save persists 3 behaviors; Spanish re-render
    (`Lógica de firmware`, `Válido`, `Validación de firmware superada`); 0 console errors;
    screenshots checked.
  - Release package `dist/seda-0.1.61-win64.zip` rebuilt and verified (7/7 hashes, restricted
    PATH GUI launch, see `SHA256SUMS.txt`).
- **v0.1.60 (build 60) sEDA-Routing-first routing workflow validation:**
  `cargo test --workspace -j 2` 131 tests pass (new: seda-core
  `routing_options_old_json_loads_with_defaults` / `routing_options_extended_roundtrip` /
  `routing_options_empty_json_defaults`; seda-cli unit tests `route_opts::tests::*` (5) and
  `serve::routing_serve_tests::*` (4: route CLI arg mapping for all modes/options, legacy
  boolean mapping, option forwarding, `update_routing` set/validate/clear); integration
  `serve_update_routing_options_and_route_mode_validation` (HTTP `update_routing` persists to
  `rt.seda.json`, `/api/state.routing`, null clearing, validation errors, unknown route mode
  rejected before launching sEDA-Routing)).
  - `python scripts/check_i18n.py`: keys ko=607 es=607, rules 32/32, static uncovered 0,
    `node --check` ok (routing dialog/result strings translated).
  - Real sEDA-Routing E2E on `examples/blinky` through `seda serve` (`/api/command`): saved defaults
    `strategy=optimize, grid=0.2, passes=16, attempts=4, seed=2, objective=vias,
    auto_neck_down, skip_zone_nets` produced `plan --stage route ... --auto-neck-down
    --skip-zone-nets` and `optimize ... --objective vias --rescue --skip-zone-nets`; all
    modes succeeded: route-only plan (15 tracks / 3 vias / 68.25 mm), optimize (best
    `full_g0.200_s2`), place+route, joint (13 tracks / 1 via, best candidate 1), incremental
    `nets=GND,LED` and `footprint=U1`, optimize+place; CLI runs `route --fine-retry
    --skip-zone-nets --neck-down-width 0.2 --neck-down-all --grid 0.2` and `route --optimize
    --grids 0.2,0.25 --seeds 2,3 --objective width --skip-zone-nets` succeeded;
    `--neck-down-all` without width exits with a clear error.
  - Headless Chrome CDP (ko/es): Route button opens the translated dialog prefilled from
    saved defaults; incremental mode reveals the nets/footprint fields; Run with mode=route,
    grid 0.2 saves `routing` defaults, routes in ~0.5 s, shows the result dialog (13 tracks,
    1 via, 68.2 mm, 0 unrouted, native DRC passed); reopen prefilled; Spanish dialog/result
    translated; 0 console errors; screenshots checked.
  - Release package `dist/seda-0.1.60-win64.zip` rebuilt and verified (7/7 hashes, restricted
    PATH GUI launch, see `SHA256SUMS.txt`).
- **v0.1.59 (build 59) UI languages (한국어 / Español / English) validation:**
  `cargo test --workspace` 118 tests pass (new `editor_i18n_dictionary_covers_ko_es_en`:
  embedded i18n JSON parses, languages `[ko, es, en]`, 552 ko keys == 552 es keys with
  non-empty values, 32 rule patterns identical, every `data-i18n-html` key translated,
  language selector options 한국어 / Español / English present, `seda.lang` storage and
  `?lang=` hooks present). `python scripts/check_i18n.py`: keys ko=552 es=552, rules 32/32,
  embedded JSON == `assets/i18n.json`, static HTML uncovered strings 0, `node --check` ok.
  - Headless Chrome (CDP, 1440x900) against `seda serve`: `?lang=ko` renders Korean UI with
    0 console errors; live `setLanguage('es')` and `setLanguage('en')` re-translate the whole
    UI in place (dock tabs, tool hints, inspector, layers, library, rules, palette, shortcut
    dialog, AI settings, DRC results, status bar) and update `<html lang>` + selector;
    reload without query keeps the stored language (`seda.lang`). `--lang=ko-KR` /
    `--lang=es-ES` detected as ko / es; `--lang=fr-FR` falls back to en. Kitchen-sink states
    (footprint selected, DRC on blinky, palette search in Korean, shortcuts modal, AI
    settings, schematic tab) screenshotted in ko/es/en and visually checked.
  - Release package `dist/seda-0.1.59-win64.zip` (about 6.4 MB; zip SHA-256 in
    `SHA256SUMS.txt`): `seda.exe` 11,714,560 bytes SHA-256 `d618aa64...f2058a26` (console
    subsystem 3), `seda-gui.exe` 7,710,720 bytes SHA-256 `96fa384a...402d9551` (GUI
    subsystem 2); extracted zip 7/7 `SHA256SUMS.txt` entries match.
  - Packaged `seda-gui.exe` launched under `PATH=System32` with an empty cwd: `/api/health`
    -> `0.1.59`, `/api/state` -> `demo`, window `TITLE=sEDA - demo` with a non-zero HWND, 40
    `msedgewebview2` processes, auto-close exit 0 after 12 s, `demo.seda.json` created. A
    `PrintWindow` capture of the window shows the editor in Korean (Windows UI language
    ko-KR auto-detected) with the top-bar language selector, translated dock tabs, tool
    options and AI panel. Native message-box texts for Korean / Spanish / English are
    selected via `GetUserDefaultUILanguage` in `gui.rs` (compile-verified; the WebView2
    fallback path itself was not triggered on this machine because WebView2 is installed).
- **v0.1.58 (build 58) native Windows window (`seda-gui.exe`, WebView2) validation:**
  `cargo test --workspace` 115 tests pass (new Windows-only
  `gui_binary_creates_window_and_serves_editor`: spawns `seda-gui.exe` in an empty cwd with
  `SEDA_HOME` temp, free base port and `SEDA_GUI_AUTO_CLOSE_MS=2500` -> `/api/health`
  answers `sEDA`, `/api/state` is project `demo`, `SEDA_HOME/demo/demo.seda.json` is created,
  process exits 0 after auto-close).
  - Manual: debug `seda-gui.exe` created window `TITLE=sEDA - demo HWND=1709998` (non-zero
    window handle), 46 `msedgewebview2` child processes, served `/api/health` on 18765;
    desktop screenshot confirms the sEDA editor rendered inside the native window; process
    exited 0 after `SEDA_GUI_AUTO_CLOSE_MS=12000`. PE resources show
    `FileVersion 0.1.58`, `FileDescription "sEDA - AI-first schematic, BOM and PCB CAD editor"`.
  - Release package verified: `seda-gui.exe` (no console subsystem) and `seda.exe` both in
    `seda-0.1.58-win64.zip`, hashes in `SHA256SUMS.txt`, extracted `seda-gui.exe` launched
    under `PATH=System32` serves the demo project and exits 0 after auto-close.
- **v0.1.57 (build 57) double-click / no-argument launcher validation:**
  `cargo test --workspace` 114 tests pass (new `no_args_launcher_creates_demo_project_and_serves_editor`:
  spawning `seda` with no arguments, `SEDA_HOME=<tmp>`, `SEDA_LAUNCH_PORT=<free port>` and
  `SEDA_LAUNCH_NO_OPEN=1` creates `<SEDA_HOME>/demo/demo.seda.json` and serves `/api/health`
  (`sEDA`) and `/api/state` (project `demo`); a second spawn with cwd inside an existing
  `myproj` directory serves that project's state instead).
  - Manual: first no-arg launch created `SEDA_HOME/demo`, served on 8766 (8765 was occupied
    by another local service), `/api/state` returned the demo project; a second launch
    printed `sEDA editor is already running: http://127.0.0.1:8766/` and exited 0 with
    `{"existing": true}`; first launch stderr showed the launcher and editor URLs.
- **v0.1.56 (build 56) ellipse and B-spline edge curve import validation:**
  `cargo test --workspace` 113 tests pass (2 new tests built on a synthetic single-edge
  planar face helper):
  - `step_import_tessellates_ellipse_edge`: `ELLIPSE` (3 x 1.5 mm) closed edge -> 1 face,
    >= 30 triangles, area 14.1 within 0.2 of pi*3*1.5, bbox -3..3 / -1.5..1.5.
  - `step_import_tessellates_bspline_edge`: quadratic `B_SPLINE_CURVE_WITH_KNOTS` (5
    control points forming a closed loop, knots 0,0,0,1,2,3,3,3) -> 1 face, >= 20 triangles,
    area in 2..20, bbox within -1.2..1.2 / -2.1..2.1, curve passes through its clamped start
    control point (1, 0).
- **v0.1.55 (build 55) STEP import triangulation performance validation:**
  `cargo test --workspace` 111 tests pass (new unit test
  `step::tests::triangulate_with_many_holes_preserves_area`: 100x80 mm square with 40
  scattered 16-gon holes -> triangulated area matches polygon area within 1e-4 and triangle
  count is within 4 of n + 2h - 2).
  - Hole bridging now visits outer vertices in distance order and stops at the first
    visible one (`nearest_bridge`, same result as the exhaustive minimum-distance scan),
    and ear clipping rejects candidate vertices outside each ear's bounding box before the
    point-in-triangle test.
  - Manual: AF1400X `board step --drill-holes` STEP (5,930 faces, hundreds of hole loops)
    `step-import` 45.8 s -> 2.9 s (~16x faster), same 136 solids / 19,924 triangles / 0
    skipped / 0 warnings; AF1400X copper STEP import 8.1 s -> 7.6 s (187,092 triangles).
- **v0.1.54 (build 54) board substrate drill holes validation:**
  `cargo test --workspace` 110 tests pass (new `step_drill_holes_cut_through_board_substrate`:
  fixture with an added MountingHole_3.2mm (NPTH) and the fixture via -> default PCB solid
  6 faces / 12 edges / 8 verts; `drill_holes: true` -> PCB 38 faces / 108 edges / 72 verts,
  0 bad edges / 0 missing refs, re-import yields 32 full-thickness wall triangles at H1
  (16-gon) and 32 at the via, none without the option).
  - Manual: AF1400X `board step --drill-holes` -> 7.24 MB, 1.7 s, 136 solids, 0 warnings
    (every pad/via drill cut); `step-import` -> 5,930 faces / 19,924 triangles / 0 skipped
    (import takes ~46 s because the top/bottom faces contain hundreds of hole loops and
    hole bridging is O(n^2) - export is unaffected).
- **v0.1.53 (build 53) THT plated barrels and conical STEP import validation:**
  `cargo test --workspace` 109 tests pass.
  - `step_copper_export_includes_inner_layers_and_tht_pad_holes` extended: four plated THT
    pad barrels (34 faces / 64 verts, z -1.015..0.035) near J1, pin-1 barrel bbox
    29.475..30.525 / 3.665..4.715 (drill r 0.5 + 0.025 mm plating); all shells 0 bad edges.
  - New `step_import_tessellates_conical_surface`: synthetic `CONICAL_SURFACE` frustum
    (r0 1.0, semi-angle 0.5 rad, height 2.0, r1 2.0926) -> `cones: 1`, 1 face, 48 triangles
    (24 angular segments), lateral area matches pi*(r0+r1)*slant within 1.2, bbox x
    -2.09..2.09 / z 0..2, >= 40/48 triangles outward oriented, ASCII STL export works.
  - Manual: AF1400X `--copper` -> 2,942 solids (21 plated THT barrels added), 73.0 MB in
    3.1 s, 0 warnings; `step-import` -> 56,064 faces / 187,092 triangles / 0 skipped.
- **v0.1.52 (build 52) STEP inner-layer copper and THT pad drill holes validation:**
  `cargo test --workspace` 108 tests pass (new
  `step_copper_export_includes_inner_layers_and_tht_pad_holes`: 4-layer 0.98 mm board with
  0.28 mm FR4 gaps, Conn_01x04 THT footprint and an In1.Cu track -> In1.Cu track prism at
  z -0.35..-0.315, pin-1 square pad ring (22 faces) on all four layers at z 0..0.035,
  -0.35..-0.315, -0.665..-0.63, -1.015..-0.98, three circular pad tubes (34 faces) on each
  layer, 0 bad edges / 0 missing refs, re-import 0 skipped with min z -1.015; existing
  2-layer copper test still gives 14 solids).
  - Manual: AF1400X `board step --copper` -> 2,921 solids (inner tracks + THT rings added),
    72.0 MB in 3.1 s, 0 warnings; `step-import` -> 55,350 faces / 184,404 triangles / 0
    skipped in 8.0 s.
- **v0.1.51 (build 51) STEP silkscreen export validation:**
  `cargo test --workspace` 107 tests pass (new `step_silkscreen_exports_refs_and_texts`:
  default export has no `Silkscreen` product; with `silkscreen: true` -> `PRODUCT('Silkscreen'`,
  `SHELL_BASED_SURFACE_MODEL('Silkscreen',`, `OPEN_SHELL(`, solids unchanged 7, surfaces 1,
  0 missing refs / 0 bad edges; re-import adds flat silk faces: top ink triangles at z = 0.01
  (> 30, R1 reference label >= 6 above R1, "TOP" board text >= 6 near 5, 5) and bottom ink
  triangles at z = -1.61 (> 20)). CLI test extended (`board step --silkscreen` keeps solids,
  surfaces >= 1, re-import 0 skipped); MCP `seda_render target=step` accepts `silkscreen`.
- **v0.1.50 (build 50) STEP outer-layer copper export validation:**
  `cargo test --workspace` 106 tests pass (new
  `step_copper_export_emits_tracks_pads_and_via_tube`: default export has 7 solids and no
  `Copper` product; with `copper: true` -> 14 solids (7 + 4 top SMD pad prisms 0.9 x 0.95 mm
  at z 0..0.035 + top track capsule prism 10.675..24.325 mm + bottom track capsule prism at
  z -1.635..-1.6 + via tube 34 faces/96 edges/64 verts at 17.5, 10 spanning z -1.635..0.035),
  all shells 0 bad edges, 0 missing refs; re-import 14 solids / 0 skipped / mesh min z -1.635).
  CLI test extended: `board step --copper` adds solids with a `PRODUCT('Copper'` group,
  re-imports with 0 skipped (MCP `seda_render target=step` accepts `copper`).
  - Manual: AF1400X board `board step --copper` -> 2,306 solids (136 parts + 2,170 copper
    pad/track/via solids), 56.7 MB in 1.3 s; `step-import` -> 44,046 faces / 146,232
    triangles / 0 skipped in 5.9 s.
- **v0.1.49 (build 49) STEP open-surface models and cylinder shape fusion validation:**
  `cargo test --workspace` 105 tests pass.
  - `step_export_open_stl_becomes_surface_model_and_roundtrips` (replaces the old
    skip-with-warning test): closed OBJ tetrahedron -> R1 solid (4 faces, 0 bad edges);
    open 2-triangle STL -> `SHELL_BASED_SURFACE_MODEL('C1_surf',...)` / `OPEN_SHELL(` /
    `MANIFOLD_SURFACE_SHAPE_REPRESENTATION(` with 0 warnings, solids 2, surfaces 1,
    components 1; re-import yields 18 triangles / 12 faces (12 board + 4 tetra + 2 open
    surface), with tetra triangles at R1 (10, 10) and open-surface triangles at C1 (25, 10).
  - `step_fuse_shapes_merges_cylinder_body_with_pin_block`: cylinder body (3 solids plain:
    PCB + analytic `CYLINDRICAL_SURFACE` cylinder + pin block) -> 2 solids with
    `--fuse-shapes` (PCB + fused U1), no `CYLINDRICAL_SURFACE`, 0 bad edges, 0 warnings;
    re-import volume 3854.03 (board 3840 + 24-gon cylinder 13.99 + block 0.044) within 0.25.
  - Existing chip fusion, hierarchy, import, surface, PDF, preview tests still pass.
- **v0.1.48 (build 48) STEP shape fusion (CSG union) and fixed timestamp validation:**
  `cargo test --workspace` 104 tests pass (2 new `seda-export` CSG unit tests:
  `csg_union_merges_overlapping_boxes` - 2 mm cubes overlapping 1 mm -> single component,
  volume 15.0 within 0.05, every undirected edge paired; `csg_union_disjoint_boxes_stays_two_components`
  - volume 2.0, 2 components; 2 new export tests:
  `step_fuse_shapes_merges_chip_subparts_into_single_solid` - R1/C1 chips export 7 solids
  normally (volume 3842.198) and 3 solids with `--fuse-shapes` (PCB + 2 fused chips, 0 bad
  edges, local chip bbox -0.825..0.825 / -0.416..0.416 / 0..0.45, fused volume 3841.670
  within 0.1, double-counted overlap removed 0.528 within 0.03; rotated R1 90 deg still
  closed with the same volume); `step_timestamp_option_is_fixed_in_header` -
  `FILE_NAME('exportfix.step','2026-01-02T03:04:05',`). CLI/MCP tests extended: `board step
  --fuse-shapes --timestamp ...` on the blinky workflow reduces solids with 0 warnings and
  re-imports, and MCP `seda_render target=step` honors `timestamp` (25 MCP requests).
  - Manual: LED_0603 (body + 2 caps + lens) 4 solids -> 1 fused solid, 276 faces, 0 warnings;
    Conn_01x04 header (plastic + 4 pins) 5 solids -> 1 fused solid, 400 KB STEP, 0 warnings.
- **v0.1.47 (build 47) STEP assembly hierarchy and import transforms validation:**
  `cargo test --workspace` 100 tests pass (new
  `step_assembly_occurrence_transform_applies_rotation`: R1 rotated 90 degrees exports as a
  child product whose local chip solid stays centred at the origin while the imported mesh
  lands at world x 9.584..10.416, y 9.175..10.825, z 0..0.45; the flat-assembly test now
  asserts 4 `PRODUCT(` entities, 4 `SHAPE_DEFINITION_REPRESENTATION`, 3
  `NEXT_ASSEMBLY_USAGE_OCCURRENCE`, `ITEM_DEFINED_TRANSFORMATION` /
  `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` presence, local R1 bbox -0.8..0.8 / -0.4..0.4,
  and re-import placing 36 R1 and 36 C1 triangles at their world positions (10, 10) / (25, 10)).
  - Manual: AF1400X assembly STEP (136 solids, 1,459,661 bytes) re-imported -> 1626 faces,
    1632 triangles, 0 warnings, world bbox 100..140 / 100..140 / -1..1.2 identical to the flat
    export (rotation sign verified against `rotate_ccw`).
- **v0.1.46 (build 46) STEP import, analytic cylinder surfaces and Unicode STEP identifiers validation:**
  `cargo test --workspace` 99 tests pass (5 new `seda-export/tests/export.rs` tests:
  `step_roundtrip_board_with_cutout_area_and_hole_triangulation` - board with 10x10 cutout
  exported and re-imported: 1 solid, 10 faces, surface area 4984 mm2 (2*(2400-100) +
  2*(60+40)*1.6 + 4*10*1.6) within 0.05, bbox 60x40x1.6; `step_import_parses_kicad_occt_board_file`
  - 17 KB `kicad-cli pcb export step` (OCCT 7.9) fixture with `SURFACE_CURVE`/`PCURVE` edges
  -> 1 solid, 6 faces, 12 triangles, bbox 0..40 / -30..0 / 0..1.51, area matches 40x30x1.51
  box; `step_cylinder_body_is_analytic_solid_and_roundtrips` - custom cylinder body exports
  `CYLINDRICAL_SURFACE` (1) + `CIRCLE` edges, closed-shell validator passes (3 faces, 3 edges,
  2 seam vertices), re-import reports 1 cylinder, 3 solids, total area 5154.9 mm2 (board +
  analytic cylinder + pin block) within 0.6; `step_non_ascii_project_name_uses_part21_unicode_escape`
  - `\X2\B4DCB860\X0\FC.step` in `FILE_NAME` and `PRODUCT`, file still parses;
  `step_model_is_used_by_3d_preview_and_step_export` - `.step` model rendered in 3D PNG and
  emitted as closed 12-face R1 solid at the footprint position). CLI test extended:
  `step-import` on exported assembly -> STL and OBJ outputs, solids/triangles match; MCP test
  extended: `seda_step_import` tool (57 tools) writes STL from rendered step.step (1 solid,
  12 triangles). Existing STEP export tests still pass with closed-circle validator support.
  - Manual: AF1400X STEP (136 solids, 1.3 MB) -> `step-import`: 1626 faces, 1632 triangles,
    0 skipped, 0.14 s; KiCad 17 KB board STEP -> 12 triangles; own 4-solid roundtrip -> 42
    faces / 48 triangles / 4 names.
- **v0.1.45 (build 45) STEP 3D assembly export validation:**
  `cargo test --workspace` 94 tests pass (3 new `seda-export/tests/export.rs` tests with an
  independent STEP DATA parser/validator that resolves every `#id` reference and checks each
  `CLOSED_SHELL` uses every undirected edge exactly twice in opposite directions:
  `step_export_board_and_components_is_closed_brep_with_colors` - 60x40 mm fixture board
  spans z -1.6..0 with 6 faces/12 edges/8 vertices, R1/C1 chip bodies at their moved positions
  (7 solids, 7 `STYLED_ITEM`/`COLOUR_RGB`, 0 missing refs, 0 bad edges);
  `step_export_board_only_cutouts_and_concave_or_clockwise_outline` - a cutout adds 2
  `FACE_BOUND` inner loops and 10 faces, a concave L outline given CCW or CW yields 8 faces /
  12 vertices with 0 bad edges; `step_export_external_obj_solid_and_open_stl_warning` - a
  closed OBJ tetrahedron becomes a 4-face solid at the footprint position while an open STL
  is skipped with a warning). CLI/MCP tests extended: `board step` report + file
  (`--board-only` gives 1 solid, 0 components) and `seda_render` target `step`.
  - Manual: AF1400X P3 1.0.2 merged import (139 footprints, 135 matched) -> `board step`:
    136 solids (1 PCB + 135 fallback component boxes), 31,217 STEP entities, 1,626 faces,
    1,313,287 bytes in 0.13 s, all references resolved and 0 bad edges across all 136 closed
    shells (independent Python validator); entity structure follows the `kicad-cli pcb export
    step` (OCCT 7.9) output.
- **v0.1.44 (build 44) Unicode PDF font embedding validation:**
  `cargo test --workspace` 91 tests pass (new `unicode_pdf_embeds_truetype_font_and_maps_text`
  in `seda-export/tests/export.rs`: with a Korean project name and `10k?` value the schematic
  PDF contains `/Subtype /Type0`, `/Encoding /Identity-H`, `/FontFile2`, `/ToUnicode`,
  deflated font stream and UTF-16BE `/Title <FEFF...>`; an ASCII-only schematic PDF contains
  no `/FontFile2`/`/Type0` and keeps `/Size 8`; the placement PDF with two pages also embeds;
  env-gated on `unicode_font_available()`; unit test in `font.rs` parses the system font and
  verifies ASCII/Korean glyph IDs and advances; `node --check` unaffected).
  - Manual: a project named `??FC` with a part value `10k?` exported via `save`; PyMuPDF
    extracts `Project: ??FC`, `10k?`, `sEDA schematic drawing - A4 landscape` from
    `out/schematic.pdf` and `Project: ??FC` / placement table from `out/placement.pdf`;
    rendered pages visually confirmed (Korean glyphs and ? drawn correctly).
- **v0.1.43 (build 43) group rotation + polygon zone drawing validation:**
  `cargo test --workspace` 89 tests pass (serve HTTP test extended: 5-point polygon keepout
  zone stored with 5 polygon points, multi `move_and_reroute` with `rotation` 90/270 updates
  footprint rotations in state; editor markers add `rotateSelection`, `finishZonePolygon`,
  `zone-poly`, `pendingZone`, `Rotate -90`, `Polygon zone`; `node --check` passes).
- **v0.1.42 (build 42) stackup dielectric model + controlled-impedance DRC validation:**
  `cargo test --workspace` 89 tests pass (new CAD test
  `drc_impedance_check_uses_stackup_dielectrics_and_netclass_target` checks microstrip /
  stripline formula sanity, 4-layer 0.28 mm / Er 4.5 stackup + In1 plane: target equal to
  estimated Z0 passes with `1 impedance-controlled net`, target 20 ohm fails with
  `estimated Z0 ... target 20.0`, missing dielectrics reports `no dielectric stackup`, and
  no targets reports `no impedance_ohm limits configured`; KiCad import test extended with a
  4-layer stackup asserting 3 dielectric gaps, thickness/Er/material and `(stackup ...)`
  writer output).
  - AF1400X P3 1.0.2 `.kicad_pcb` import now reads its stackup: 3 dielectric gaps
    `after_layer 0/1/2`, thickness 0.28 mm, Er 4.5, FR4.
- **v0.1.41 (build 41) AI proposal diff preview, partial apply and persistence validation:**
  `cargo test --workspace` 88 tests pass (editor marker assertions extended with
  `aiProposalsKey`, `loadStoredProposals`, `saveAiProposals`, `setAiProposals`, `actionLabel`,
  `updateApplySelectionLabel`, `ai-action-cb`, `Apply selected (`, `ai-proposal-btns`,
  `JSON details (diff preview)`; `node --check` on the extracted editor script passes).
  Existing AI mock-server CLI/Web tests (`ai_assistant_cli_and_web_chat_with_mock_server`,
  `ai_tool_calling_cli_web_and_no_tools_fallback`, `ai_edit_proposal_validated_then_applied`)
  remain green; partial apply uses the same `apply_actions` subset path covered by existing
  command tests.
- **v0.1.40 (build 40) supplier sourcing verification validation:**
  `cargo test --workspace` 88 tests pass (2 new `sourcing` unit tests: record file parsing
  variants + MPN mismatch/unsafe URL/unknown part rejection and verified override persistence;
  new CLI test `lib_verify_cli_records_sourcing_and_clears_bom_warning`: built-in R_0603 starts
  `verified:false`, wrong MPN fails without writing, JSON record file verification writes
  `library/sourcing_verified.json`, `lib show` origin becomes the override and sourcing entry
  has `verified:true, stock:5000, unit_price:0.1`, BOM row `sourcing_verified:true` and no
  unverified-sourcing issue; MCP tool count assertion updated to 56).
- **v0.1.39 (build 39) marquee box select + multi-footprint live preview/reroute validation:**
  `cargo test --workspace` 85 tests pass (serve HTTP test extended: multi `preview_move_reroute`
  with two moves returns `preview:true, routed:false, moves:2` on a trackless board and leaves
  state unchanged; multi `move_and_reroute` with two moves applies both (`moved:2,
  routed:false`) when no rotated nets exist; editor markers add `tool-box`, `applyMoves`,
  `kind: 'box'`, multi-preview payload marker; `node --check` passes).
  - Manual serve test on a joint-routed blinky copy: multi preview moving D1/R1 returned
    `routed:false` with `incremental routing incomplete (1 unrouted net(s): VCC); existing
    copper kept` and `blinky.seda.json` SHA-256 was unchanged (safe failure path); a second
    attempt moving C1/C2 likewise reported 2 unrouted nets with no file change.
- **v0.1.38 (build 38) deflated ZIP + ZIP64 packaging validation:**
  `cargo test --workspace` 85 tests pass (new `seda-export` unit tests:
  `deflated_zip_compresses_roundtrips_and_rejects_corruption` verifies deflate method 8,
  smaller archive, deterministic bytes, stored fallback for tiny entries and corrupt-stream
  rejection; `zip64_forced_archive_roundtrips` verifies ZIP64 EOCD/locator + saturated EOCD +
  ZIP64 local extra round-trip; existing stored ZIP tests unchanged).
  - `flate2` 1.1.11/miniz_oxide resolved offline from the local cargo cache; `deflated_zip`
    is now used for `archive export`, `gerbers.zip` and `package.zip` (XLSX stays stored).
- **v0.1.37 (build 37) live drag routing preview validation:**
  `cargo test --workspace` 83 tests pass (serve test extended: `preview_move_reroute` on a
  project without routed nets returns `preview:true, routed:false, skipped` and leaves
  footprint state unchanged; editor markers add `preview_move_reroute`, `requestDragPreview`,
  `dragRouteTimer`, `dragPv`; `node --check` passes).
  - Manual HTTP verification on a joint-routed blinky copy (`seda serve`): POST
    `{"cmd":"preview_move_reroute","reference":"D1","x":38.6,"y":22.0}` returned
    `ok:true, routed:true, nets: GND,LED, 15 tracks, 3 vias`; `blinky.seda.json` SHA-256 was
    unchanged and `/api/state` kept D1 at its original (37.896, 9.702) and the same revision.
    The preview response fills `drag.preview` so the canvas draws preview tracks/vias until
    drop.
- **v0.1.36 (build 36) Web editor editing completeness validation:**
  `cargo test --workspace` 83 tests pass (new HTTP serve test
  `serve_http_schematic_delete_keepout_zone_and_multimove`: add/remove wire, label
  add/rename/remove, junction/NC add/remove, copper zone rejected without net while keepout
  zone succeeds with empty net and can be removed, `move_footprints` batch R1/R2 moves, and
  `remove_symbol`). Editor HTML marker assertions extended with `schtool-delete`,
  `zone-keepout`, `hitWire`, `hitLabel`, `move_footprints`, `remove_zone`, `drcRefs`,
  `mentionRef`; `node --check` on the extracted inline script passes.
- **v0.1.35 (build 35) starved-thermal + reference-plane DRC validation:**
  `cargo test --workspace` 82 tests pass (new CAD tests
  `drc_starved_thermal_flags_pad_with_three_blocked_spokes` and
  `drc_reference_plane_flags_outer_track_over_inner_plane_void`).
  - `starved_thermal`: AF1400X P3 1.0.2 board-only re-import passes with 4 plated THT pad
    thermal connections having >= 2 spokes; the fixture with 3 blocked spokes fails for
    `J1.1`.
  - `reference_plane`: a 4-layer fixture with an In1 GND plane and an F.Cu track passes
    when covered; adding a wide In1 keepout under the track fails with
    `reference-plane void on In1.Cu`. On the AF1400X hybrid-routed board this check reports
    **511 of 1494 outer-layer track segments** crossing reference-plane voids on In1/In2
    (first 40 shown), reflecting inner-layer signal routing cutting the GND/+3V3 planes; the
    other failing board-only checks remain the 6 intended connector/switch courtyard
    overhangs and the isolated `+3V3` In2.Cu island (~1.25 mm?).
- **v0.1.34 (build 34) pad shape accuracy + isolated-copper DRC validation:**
  `cargo test --workspace` 80 tests pass (new core `pad_shape_polygon_models_oval_and_roundrect_corners`
  test; new CAD `drc_detects_isolated_zone_copper_island` test).
  - `BoardPad.roundrect_ratio` is parsed from KiCad `(roundrect_rratio ...)` (default 0.25) and
    written back for roundrect pads; `pad_shape_polygon` builds 14-vertex stadium ovals and
    24-vertex rounded rectangles (ratio 0.5 capsule, ratio 0 degenerate rect) for
    `BoardFootprint::pad_world_polygon` / `collect_pads`, affecting native clearance, hole
    clearance, zone fill and dangling-track checks.
  - AF1400X P3 1.0.2 board-only re-import native DRC (`board check`): previous baseline had 3
    failed checks (40 clearance + 9 hole-clearance findings from rounded pads treated as
    rects). After the shape fix both `clearance` and `hole_clearance` pass; remaining failed
    checks are `footprints_inside_outline` (6 intended edge connector/switch overhangs) and
    the new `isolated_copper` finding a real-looking `+3V3` In2.Cu island (~1.25 mm?) near
    (108.53, 113.53); 56 tiny scanline pockets (<1.0 mm?) are reported as ignored.
- **v0.1.33 (build 33) merged KiCad board+schematic import validation:**
  `cargo test --workspace` 78 tests pass (new CLI test `kicad_pcb_and_schematic_merge_cli_preserves_board_geometry_on_sync`:
  one U1 footprint linked to one Device:R symbol with footprint `Lib:Test`, 2 nets,
  library overlay written, `board sync` keeps the 2 imported 0.8 mm pads and pad net `SIG`).
  - AF1400X P3 1.0.2 merged temp import (`import-kicad board.kicad_pcb --sch board.kicad_sch`):
    139 footprints, 135 matched to schematic symbols, 4 board-only (`H1`-`H4`), 0 symbols
    without board, 145 schematic symbols (incl. 10 PWR_FLAG drivers), 27 imported library
    parts, 84 nets, 22 `unconnected-(...)` pad nets cleared; ERC 2 source errors / 2 warnings;
    native DRC errors identical to board-only import baseline (3 checks: intended connector
    courtyard overhangs + native DRC round-rect/hole approximation); `board sync` preserved
    J1 22 pads and U1 57 pads/geometry.
  - `Schematic` and `PCB` reports are both returned; board geometry remains the PCB-import
    source while schematic nets take precedence over PCB fallback pad nets.
- **v0.1.32 (build 32) joint placement+routing + live move-and-reroute validation:**
  `cargo test --workspace` 77 tests pass (new `incremental_route_import_replaces_only_selected_nets`
  CAD test covering selective copper replacement, via merge, kept-net preservation and unique
  ids; editor marker assertions for Auto-route/move-and-reroute).
  - `seda route --joint --seed 1 --grid 0.25 --passes 10 --place-candidates 2 --refine 6` on
    an `examples/blinky` copy: ok true in ~3 s; candidate 0 score 70.20 (0 unrouted, 1 via,
    65.20 mm) beat candidate 1 score 80.55 (0 unrouted, 3 vias, 65.55 mm); 6 refinement
    evaluations, 0 accepted (no improving move), final native DRC ok, final metrics 13 tracks /
    1 via / 65.20 mm.
  - `seda route --incremental --footprint D1 --grid 0.25 --passes 10`: affected nets `GND,LED`
    rerouted (8 tracks, 2 vias, 0 unrouted), native DRC ok, non-affected `VCC/VIN` tracks
    preserved.
  - HTTP serve test via `POST /api/command {cmd:'move_and_reroute', reference:'D1', x:38.5, y:22.0}`
    on a joint-routed blinky copy: ok true, routed true, `GND,LED` rerouted (8 tracks, 2 vias),
    native DRC 0 errors, D1 persisted at 38.5, 22.0; an earlier far move that caused
    unrouted nets was automatically reverted (existing copper kept). `node --check` on the
    extracted editor script passed.
  - Note: on this Windows session rustc incremental cache corruption caused intermittent
    `STATUS_STACK_BUFFER_OVERRUN` crashes; builds/tests/release were run with
    `CARGO_INCREMENTAL=0` after `cargo clean` (no project setting changed).
- **v0.1.31 (build 31) sEDA-Routing netclass/diff-pair forwarding + MCP KiCad import tools:**
  `cargo test --workspace` 76 tests pass (new `route_req` unit test resolving wildcard
  netclass patterns into sEDA-Routing overrides, length groups and explicit diff pairs; MCP tool count
  updated to 55).
  - Real sEDA-Routing run on an `examples/blinky` copy: `seda route --place --seed 1 --grid 0.25
    --passes 10` exited `ok: true`, `routing_exit_code: 0`, 4 explicit net overrides, 0 unrouted,
    native DRC ok; generated `blinky.requirements.json` was accepted via `--requirements`.
  - `seda_kicad_import` / `seda_kicad_import_sch` MCP tools call the same shared
    `kicad_import` module as the CLI commands.
- **v0.1.30 (build 30) KiCad `.kicad_sch` flat schematic import validation:**
  `cargo test --workspace` 75 tests pass (new KiCad schematic import unit test + CLI
  `import-kicad-sch` round-trip test).
  - AF1400X P3 1.0.2 `.kicad_sch` temp import: 29 lib symbols -> 27 imported parts (26
    component lib symbols + `power:PWR_FLAG` driver), 145 symbols (135 components + 10
    `PWR_FLAG`), 2 power symbols (`GND`, `+3V3`) -> 2 power labels, 394 global labels,
    3 wires, 32 no-connects, 84 nets (KiCad netlist has 116 incl. 32 single-pin unconnected
    nets). Netlist partition vs `kicad-cli sch export netlist`: 0 multi-pin sEDA nets spanning
    multiple KiCad nets, 0 KiCad multi-pin nets split/missing.
  - Source ERC from imported pin types: 2 errors (`output_conflict` on `+3V3` and `VDD_SPI`
    with two `power_out` pins each) and 2 warnings (`single_pin_net` `UART0_RX`/`UART0_TX`).
  - Round-trip: re-exported `.kicad_sch` exported through `kicad-cli sch export netlist`
    yields 82 multi-pin net groups identical to the imported sEDA partition and 0 net-name
    mismatches across 414 common pins (Global/Power labels now write as KiCad `global_label`).
- **v0.1.29 (build 29) DRC parity checks (net length, diff-pair skew, solder-mask web):**
  `cargo test --workspace` 73 tests pass (2 new CAD tests: `drc_net_length_and_diff_pair_skew_limits`,
  `drc_solder_mask_web_check_is_opt_in`; CLI test extended with `--max-length`, `--max-skew`,
  `board rules --solder-mask-web`). New checks are opt-in (disabled by default) so existing
  projects keep their DRC result: `net_length` (netclass `max_length_mm`), `diff_pair`
  (netclass `max_skew_mm` for `_P/_N`, `_DP/_DM`, `+/-` pairs) and `solder_mask_web`
  (`design_rules.solder_mask_web_mm`). `update_rules` edit actions/HTTP accept
  `solder_mask_web_mm`, `min_text_height`, `min_text_thickness`.
- **v0.1.28 (build 28) KiCad PCB import + wildcard netclass patterns validation:**
  `cargo test --workspace` 71 tests pass (new `wildcard_match` + netclass resolution core test,
  two KiCad import tests, CLI `import-kicad` + netclass-pattern test).
  - Real board: AF1400X P3 1.0.2 (`kicad_pcb` version 20260206) imported from a temp copy:
    4 copper layers, 1.0 mm, 139 footprints, 423 copper pads (10 paste/mask-only apertures
    skipped), 2067 tracks, 240 vias, 2 zone outlines, 69 texts, 106 nets, 4-point outline.
    Re-exported native board ran `kicad-cli pcb drc --refill-zones --save-board`: **0 errors,
    0 unconnected, 0 parity**; remaining warnings are 133 footprint-library cache mismatches
    (simplified imported footprints), 5 silk-over-copper, 2 silk-overlap and 4 non-mirrored
    back text. Imported `.kicad_pro`: 5 netclasses (`Default`, `Battery`, `Motor`, `Power`,
    `USB`) with 19 `netclass_patterns` and KiCad rules (`min_track_width` 0.1,
    `min_clearance` 0.1, `min_text_height` 0.35, `min_hole_to_hole` 0.2).
  - Round-trip fixture: export -> `parse_kicad_pcb` preserves footprints, pad nets, track,
    zone outline, 4-point outline; rotated footprint pad angle exported absolute (90) and
    re-imported relative (0).
- **v0.1.27 (build 27) Professional studio UI validation:** `cargo test` 67 tests pass. The HTTP
  serve test asserts 41 new editor markers (studio shell: `topbar`, `rail-pcb`, `rail-sch`,
  `dock-tabs`, panes, `palette-input`, `statusbar`; helpers: `showDock`, `openPalette`,
  `renderMarkdownInto`, `renderNetclasses`, `saveNetclass`, `removeNetclass`, `zoomBy`,
  `cycleGrid`, `updateHover`, `openModal`, `uiConfirm`, `initResizer`, ...). Interactive browser
  validation (headless Chrome CDP against `seda serve` on an `examples/blinky` copy):
  real canvas click selects R1 and opens Inspect with 2 pad chips; schematic tab click selects J1
  and shows symbol properties; layer name click sets B.Cu active and visibility checkbox hides and
  restores a layer; library search `mounting` returns 3 board parts; UI netclass save creates
  `POWER` (0.5 mm, GND/+5V) and modal-confirmed remove restores `Default`; Check runs 15 DRC
  checks (PASS), switches to the Check pane and updates badges; command palette filters and runs
  "dim inactive layers"; shortcuts modal shows 21 rows and closes on Esc; Markdown renderer
  produces h2/ul/strong/code/pre nodes; zero uncaught exceptions or console errors.
- **v0.1.26 (build 26) netclass management validation:** `cargo test` 67 tests pass. New
  `netclass` unit test (exclusive net assignment, comma-string dedupe, invalid dimensions and
  reserved `Default` removal rejected); action test covers `set_netclass`/`remove_netclass`;
  CLI workflow checks `board netclass list/set/remove`; HTTP test checks `set_netclass`/
  `remove_netclass` commands and `/api/state` `board.netclasses`; MCP test adds
  `seda_board_netclass` (57 tools) list/set/remove and checks saved revision.
- **v0.1.25 (build 25) project archive export/import validation:** `cargo test` 66 tests pass.
  New `seda-export` zip unit test round-trips `stored_zip`/`read_stored_zip` and rejects
  truncated/corrupted (CRC) archives. New CLI test `project_archive_export_import_roundtrip`:
  default export writes `out/arch.seda.zip`; explicit export archive contains `archive.json`,
  native `arch.seda.json`, KiCad mirrors, and excludes `.seda/ai.json` + secret key, `.seda/history`,
  `out/`; import into new dir restores R1 (10k), rule 0.5, mirrors and regenerated
  `out/netlist.json`/`schematic.pdf`; import into non-empty dir fails; tampered archive fails
  checksum validation without creating target dir; path-traversal entry (`../evil.txt`) is
  rejected without writing outside. MCP test adds export/import tool calls (52 tools) and
  verifies imported project files. Editor JS unaffected; all other suites pass.
- **v0.1.24 (build 24) component library expansion + resistor MPN fix validation:** `cargo test`
  64 tests pass. Built-in library grows from 209 to **267 parts** (catalog 90 -> 148 + 11
  hand-authored core + 46 `drone_toy_fc` + 62 `drone-esp32-2e`). `seda-library` test asserts
  >= 267 parts, fixed resistor MPNs (`R_0603_10K` -> `RC0603FR-0710KL`, `R_0402_10R` ->
  `RC0402FR-0710RL`, single L suffix) and presence of new parts (`R_1206_470K`,
  `C_0603_100n_50V`, `C_0603_22p_50V`, `C_0402_10n_50V`, `L_0805_FB`, `Transistor_AO3401A`,
  `Transistor_MMBT3904`, `Transistor_MMBT3906`, `LM393DR`, `Conn_01x12`, `Conn_01x16`);
  built-in library still loads with no lint errors/warnings beyond sourcing notes.
- **v0.1.23 (build 23) thermal-relief zone fill validation:** `cargo test` 64 tests pass. New
  `seda-cad` test `zone_fill_thermal_relief_on_same_net_plated_tht_pad` builds a full-board
  N1 F.Cu zone (clearance 0.3) with two connectors and checks 0.25 mm runs: diagonal point
  0.15 mm outside the 1.7 mm J1.1 THT pad is empty (thermal gap), points 1.0 mm out along the
  horizontal and vertical spoke axes are filled, and far pour remains solid. Existing DRC
  zone-connectivity/empty-fill tests and all `seda-gerber` zone tests still pass with the
  thermal obstacles (spokes keep zone-only nets connected). `examples/blinky board check` still
  passes all 15 checks.
- **v0.1.22 (build 22) schematic/zone edit actions + Web Add Component validation:** `cargo test`
  63 tests pass. New `actions.rs` unit test applies a batch of add_part (R_0603 R1 10k),
  add_wire, add_label (power VCC), add_junction, add_nc, set_outline (80x50), set_layers (4)
  and add_zone (F.Cu VCC clearance 0.25) and verifies schematic/board state; label by `at_pin`
  (R1.1) and keepout zone with `layers: "F.Cu,In1.Cu"` + `polygon` string; invalid add_part
  reports `action[0] ... unknown library part`. Serve test checks Add Component HTML markers
  (`addpart-select`, `searchSymbolParts`, `addSchematicPart`, `add_part`), `/api/library`
  without board filter returning R_0603, and `/api/command add_part` adding R2 (value 4.7k,
  part R_0603) and saving. Editor JS `node --check` passes.
- **v0.1.21 (build 21) project undo/redo history validation:** `cargo test` 62 tests pass.
  New CLI flow test `undo_redo_history_cli` verifies: fresh project `undo` fails; after
  add-part + rule change, undo reverts rule to 0.3 keeping R1, second undo removes R1
  (`history {undo:0, redo:2}` regenerates `out/netlist.json` + `.kicad_sch`), third undo fails;
  redo restores R1 then rule 0.5, extra redo fails; undo + new mutation clears redo (`redo`
  fails); no-op `save` adds no history (next undo reverts the rule change, min_clearance back to
  0.15). HTTP serve test: HTML markers `btn-undo`, `btn-redo`, `historyAction`; `/api/state`
  `history` counts; `POST /api/command` undo restores a removed DRC waiver (state shows 1
  waiver, redo >= 1) and redo removes it again. MCP test: 50 tools; `seda_undo` reverts the
  previously applied rule change (0.35 -> 0.3) and `seda_redo` re-applies it (0.35). Editor JS
  `node --check` passes.
- **v0.1.20 (build 20) AI edit proposals + explicit apply validation:** `cargo test` 61 tests
  pass. Mock server extended with `PROPOSE_TRIGGER` tool-call rounds (JSON + SSE) and a
  validator follow-up. New CLI flow test `ai_edit_proposal_validated_then_applied` verifies:
  `ai ask` advertises `seda_propose_edit` (10 tools), tool result is
  `{ok:true, committed:false, proposal_id}`; response `proposals[0]` has `p-...` id, summary,
  2 actions (`update_symbol R1 -> 22k`, `update_rules hole_to_board_edge -> 0.4`); project on
  disk stays unchanged (R1 10k, rule 0.3); `apply-actions --file proposal.json` (proposal
  object accepted) applies 2 actions, saves, R1 becomes 22k and rule 0.4; an invalid second
  action fails the whole batch with no partial persistence (R1 stays 22k); web streaming
  `done` event includes `proposals` and `tool: seda_propose_edit`, still leaving project
  unchanged. Unit test checks 10 tool specs; MCP test checks 48 tools, `seda_apply_actions`
  updating `hole_to_board_edge` to 0.35 and `seda_board_rules` reading it back; serve HTML
  markers include `ai-proposal`, `applyAiProposal`, `dismissAiProposal`, `apply_actions`.
  Editor JS `node --check` passes.
- **v0.1.19 (build 19) Web UI formatted DRC/ERC result + click-to-waive validation:** `cargo
  test` 60 tests pass. HTTP serve test asserts new editor HTML markers (`check-view`,
  `renderDrcCheckView`, `renderErcCheckView`, `waiveDrcItem`, `waive-btn`); editor JS
  `node --check` passes. The view uses existing `/api/command` `check` and `waiver_add`
  commands (covered by the same HTTP test), then refreshes state and re-runs DRC; UI rendering
  itself is verified statically (no headless browser in tests).
- **v0.1.18 (build 18) board statistics / design-quality metrics validation:** `cargo test` 60
  tests pass. `seda-cad` test `board_stats_reports_net_lengths_and_layers` builds a 60×40 mm
  board with two connectors, a 20 mm F.Cu N1 track and a through via and checks: board layers 2,
  outline/net area 2400 mm², 2 footprints top, 4 THT pads, positive courtyard area/utilization,
  copper tracks 1 / segments 1 / vias 1 / min width 0.25 / length 20.0 mm, per-layer F.Cu 1
  track + 20.0 mm vs B.Cu 0, net N1 pads 2 / track 1 / length 20.0 / via 1 / layer F.Cu, and
  DRC ok with errors 0 and >= 14 checks. CLI flow checks `board stats` on an R1 project
  (footprints 1, outline area 2400, tracks 0, drc ok). AI unit test covers the 9th tool
  (`seda_board_stats`, `total_checks >= 14`), tool-loop test expects 9 tools, MCP test asserts
  47 tools and `seda_board_stats` output (`components.footprints 0`, layers 2, DRC summary
  arrays).
- **v0.1.17 (build 17) Web UI design rules / waivers validation:** `cargo test` 59 tests pass.
  HTTP serve test checks editor HTML markers for the new panel (`rules-box`, `applyRules`,
  `addWaiver`, `removeWaiver`, `update_rules`, `waiver_add`, `waiver_remove`,
  `rule-hole-to-board-edge`, `waiver-check-list`), `/api/state` initial `design_rules` and
  empty `drc_waivers`, `update_rules` updating `hole_to_board_edge` 0.45 / `min_annular_ring`
  0.18 and persisting in state, negative rule rejection, `waiver_add` (`check: dangling_tracks`,
  `contains: track`, `reason: web test`) returning a `w-...` id and appearing in state,
  empty `contains` rejection, `waiver_remove` success + missing-id error, and empty list after
  removal. Editor JS `node --check` passes.
- **v0.1.16 (build 16) package archives validation:** `cargo test` 59 tests pass. New
  `seda-export` unit test verifies deterministic stored ZIP output, local/central/EOCD
  signatures and entry names. CLI flow `package` test checks `gerbers.zip` and `package.zip`
  exist with `PK\x03\x04` signatures, `gerbers.zip` contains `F_Cu.gtl` + `Edge_Cuts.gm1`,
  `package.zip` contains `manifest.json`, `bom.xlsx`, `schematic.pdf`, `board_3d.png`,
  `gerbers.zip`, `gerbers/F_Cu.gtl`, `gerbers/Edge_Cuts.gm1`; manifest `archives` fields,
  `gerbers.zip` entry hash matches `sha256` on disk, `package.zip` is not self-listed, and
  `package_zip_entries == manifest files + 1`. Validated generated archives with Python
  `zipfile` (testzip + namelist) on a copy of `examples/blinky`.
- **v0.1.15 (build 15) audited DRC waivers validation:** `cargo test` 58 tests pass.
  `seda-cad` test extends the dangling-track stub case: with a waiver
  (`check: dangling_tracks`, `contains: "is dangling"`, reason) the dangling check passes, items
  are empty, detail contains `waived`, `waived_count` equals the suppressed count and each
  `waived[]` entry carries `check` / `waiver_id` / `reason`; a non-matching `contains` leaves
  the check failing with `waived_count = 0`. CLI flow test `drc_waiver_cli_workflow` creates a
  net-X track with 2 dangling endpoints (`board check` exit 2), adds a waiver via
  `board waiver add` (id `w-...`, list count 1), verifies `board check` exit 0 with
  `waived_count: 2`, `waived[]` audit entries, empty check items and `waived` in detail,
  rejects an empty `--contains`, removes the waiver (check fails again, exit 2), and errors
  when removing a missing id. MCP test asserts 46 tools and `seda_board_waivers` list returns
  `count: 0`.
- **v0.1.14 (build 14) dangling track endpoint DRC validation:** `cargo test` 57 tests pass.
  `seda-cad` test `drc_dangling_track_endpoints_detected` verifies: no tracks passes; a
  pad-to-pad N1 track passes `dangling_tracks`; a stub starting on the main track with a free
  end fails with an `is dangling` item; a branch whose both ends lie on the main track passes
  (T-junction overlap). `examples/blinky board check` (release) passes all 15 checks
  (`dangling_tracks: 13 track(s) have no dangling endpoints`).
- **v0.1.13 (build 13) DFM edge/hole/annular-ring DRC validation:** `cargo test` 56 tests pass.
  New design rule `DesignRules.hole_to_board_edge` (0.3 mm) loads with its default from older
  project JSON (`seda-core` test). `seda-cad` test `drc_board_edge_pad_hole_and_annular_ring_checks`
  verifies: R_0603 SMD pad placed 0.25 mm from the edge fails `board_edge_clearance` with
  `pad R1.2 copper-to-edge ... < required 0.300 mm`, moving it inside passes; a track fully
  inside a cutout is reported as `inside a cutout`; a `MountingHole_3.2mm` NPTH at x=1.5 mm
  fails `hole_to_board_edge` with `hole H1: hole-to-edge ...`, moving it to x=15 passes;
  reducing a `Conn_01x02` pad to 0.9×0.9 mm with 0.8 mm drill (ring 0.05 mm) fails
  `pad_annular_ring` with `J1.1 ... annular ring`. CLI flow test checks `board rules` defaults,
  updates `--hole-to-board-edge 0.5 --min-annular-ring 0.2` and persistence, rejects negative
  values; MCP test asserts 45 tools and `seda_board_rules` returns default rules. Release
  `examples/blinky board check` passes all 14 checks (22 copper pads, 13 tracks, 1 via respect
  0.30 mm copper-to-edge; 3 drill holes respect 0.30 mm hole-to-edge; 2 THT pads meet 0.130 mm
  annular ring).
- **v0.1.12 (build 12) PCB design-quality DRC validation:** `cargo test` 53 tests pass.
  `seda-cad` unit test checks pour-region grouping (vertically overlapping runs join; same-row
  runs separated by a blocked gap stay separate; far rows do not connect). `seda-cad` tests
  verify: no-zone project fails `connectivity` for a label-only net and `zone_fill` reports
  `no copper zones`; adding a full-board F.Cu zone for the net makes `zone_fill` report pour
  regions and `connectivity` pass with `zone fill layer(s)` (whole DRC passes; old "does not
  audit zone" warning gone); a copper zone fully covered by a keepout fails `zone_fill` with
  `no copper fill possible`. Second test verifies `schematic_parity` (missing footprint before
  sync, pass after sync, stale value mismatch, extra non-board-only footprint, board-only
  mounting hole ignored) and outline geometry (bow-tie self-intersection reported, cutout
  extending outside outline reported). `seda-gerber` zone tests still pass with the shared
  `seda_cad::zone_fill_runs` engine. `examples/blinky board check` passes with the new checks
  (7 schematic symbols match board footprints, all 12 checks ok).
- **v0.1.11 (build 11) AI read-only project tools validation:** `cargo test` 51 tests pass.
  Unit tests: tool specs advertise all 8 tools; `execute_tool` covers `seda_erc` / `seda_drc` /
  `seda_bom` / `seda_netlist` / `seda_board` / `seda_schematic` / `seda_search_library` /
  `seda_get_part` (including R_0603 pins/footprints, limit clamping, unknown part/tool errors);
  tool-call normalization (id/name/argument fragments, object arguments, empty name skipped),
  assistant tool_calls message shape and 16k result truncation. Integration test with mock
  server (supports tool-call SSE/JSON rounds and a `no-tools-model` returning HTTP 400 when
  `tools` is present) verifies: CLI `ai ask --text` and JSON `tools_used: ["seda_erc"]`;
  request bodies advertise 8 tools + `tool_choice:auto`; round 2 echoes assistant
  `tool_calls` and a `tool` message carrying the real ERC JSON (`ok=true, errors=0`); web
  streaming emits `{"tool":"seda_erc"}` then deltas and done with `tools_used`; fallback for
  CLI and web stream retries without `tools` after HTTP 400 and returns the normal reply.
- **v0.1.10 (build 10) Web editor inspector / layers / library-add validation:** `cargo test`
  48 tests pass. New `seda-cad` test checks `set_footprint_fields` (value trim/mirror to
  schematic symbol, MPN update/clear, empty value and missing ref errors) and `remove_footprint`
  (lock protection, schematic symbol survives, fresh `sync_board` restores the footprint with
  mirrored value). New CLI test runs `board set R1 --value 4.7k --mpn TEST-MPN-1` (board +
  schematic describe), rejects option-less `board set`, adds a locked mounting hole, verifies
  removal fails while locked, unlocks and removes it. New HTTP test starts `seda serve` and
  verifies editor HTML markers (inspector/layers/library controls and commands),
  `/api/library?board=1&query=mounting`, `add_footprint` (board-only H1), `update_footprint`
  (value/MPN/x/y/rotation/side/lock + schematic mirror), `update_symbol` (value/x/y/rotation/
  DNP/lock + board mirror), locked remove rejection, unlock+remove of R1 and H1, unknown command
  error and URL-encoded query (`tactile%20switch`). MCP test asserts 44 tools including
  `seda_board_set` and `seda_board_remove_footprint`. Editor JS checked with `node --check`.
- **v0.1.9 (build 9) AI streaming / models / UI persistence validation:** `cargo test` 45
  tests pass. New unit test checks SSE delta extraction (delta content, null, array parts,
  legacy text, empty choices) and model URL derivation (`/v1/` -> `/v1/models`, trailing
  `/chat/completions` stripped, custom chat path leaves models at base root). Integration mock
  server now serves `GET /v1/models` (3 ids) and chunked `text/event-stream` replies; test
  verifies `seda ai models` (sorted ids, Bearer auth, GET request), `GET /api/ai/models`, and
  streaming `POST /api/ai/chat` (`stream:true`): server chunked SSE body decoded, deltas
  concatenated to `MOCK STREAM: Stream please`, done event carries full reply, `mock-model-2`
  and usage tokens. MCP test asserts 42 tools, `seda_ai_models` error without config. Editor
  HTML markers (Load models, Stop, localStorage, `stream: true`) checked.
- **v0.1.8 (build 8) built-in AI assistant validation:** `cargo test` 44 tests pass. Unit tests
  cover endpoint normalization, message sanitization (role/empty filtering, last-30 window,
  user-required error), response/error JSON parsing, and config save/redaction/validation
  (secret never in summary, clear key/prompt, reset, invalid URL/temperature/timeout/tokens).
  Integration test starts an in-process mock OpenAI-compatible HTTP server and verifies:
  unconfigured `ai status` + `ai ask` exit 2 JSON error; `ai setup` redaction; `ai status`
  shows endpoint/temperature without the key; `ai prompt` prints project + ERC + native DRC
  context; `ai ask` and `--text`; `ai chat` stdin REPL (`/status`, `/clear`, `/exit`); mock
  request path `/v1/chat/completions`, Bearer header, model, temperature, system prompt with
  project name + custom instruction + ERC/DRC; web `/` HTML contains the AI panel;
  `/api/ai/config` GET redacts key, POST updates model while keeping the key, rejects bad
  base_url; `/api/ai/chat` multi-turn returns the model reply; `/api/health` still responds.
  `doctor` reports `capabilities.ai_assistant` and redacted `ai`. MCP test asserts 41 tools
  and `seda_ai_status` works without a key. Editor JS checked with `node --check`.
- **v0.1.7 (build 7) package / 3D outline / editor validation:** `cargo test` 39 tests pass.
  CLI flow builds `seda package --out ...` and verifies `manifest.json` (`seda-package/1`,
  >=15 files with 64-char SHA-256), `bom.csv`/`bom.xlsx`/`bom_jlc.csv`, `cpl.csv`/`cpl_jlc.csv`,
  `schematic.pdf`/`placement.pdf`, `board_2d.png`/`board_3d.png`, and `gerbers/F_Cu.gtl` +
  `Edge_Cuts.gm1`. Export tests add a concave L-shaped outline + cutout 3D render. Editor JS
  syntax checked with `node --check`; new Delete tool calls `/api/command` `remove_track` /
  `remove_via`.
- **v0.1.6 (build 6) manufacturing output validation:** `cargo test` 38 tests pass. New BOM
  tests check LCSC extraction (`DFC_0402WGF1003TCE` -> `C25741`), detailed CSV/Markdown LCSC
  column, JLC BOM header/row and DNP omission. Export tests check detailed POS header/rows,
  JLC 5-column CPL, DNP omission and SMD-only filter. CLI flow test checks `out/cpl.csv` on
  save, `seda pos` (detailed + JLC) and `seda bom --format jlc`. `seda save` writes BOM/XLSX/
  CPL/PDF artifacts; `seda_render pos_csv` and `seda_bom jlc` exposed via MCP.
- **v0.1.5 (build 5) Gerber zone-fill validation:** `seda-gerber` unit tests cover 4-layer zone
  fills (F.Cu + B.Cu: 2 fills, >20 scanline strokes, `%ADD` aperture emitted), step sensitivity
  (0.5 mm produces fewer strokes than 0.25 mm), full-zone keepout suppression (fill drops to 0)
  and validation rejecting a 0.01 mm step. `cargo test`: 36 tests pass. CLI `seda gerber
  --zone-step` and MCP `seda_export_gerber zone_step_mm` added.
- **v0.1.4 (build 4) library + 3D validation:** built-in library count **209 parts** (11 core
  + 90 basic catalog + 46 drone_toy_fc + 62 drone-esp32-2e P3); `seda lib lint` reports 0
  errors. Both project sets were imported from their real KiCad schematic/PCB/BOM with 0
  pin/pad or footprint problems (GD32F303CCT6 48 pins/48 pads, TPS63031DSKR 11 pins, Si24R1
  21 pins, PicoBlade 2P 2 pins/4 pads, ESP32-S3FH4R2 QFN-56, USB-C 16-pad trimmed, etc.).
  Procedural 3D bodies render chips with end caps, LEDs with lens, ICs with leads/pin-1 dimple,
  headers with gold pins and metal USB-C shells; 3D PNG visually verified on `blinky`.
  External ASCII STL + OBJ models are loaded relative to the project directory and tested in
  `external_stl_and_obj_models_render_in_3d_preview`. `cargo test`: 35 tests pass.
- **v0.3.0 zone / mounting-hole / optimize+place validation (KiCad 10.0.9):** copy of routed
  `blinky` + `MountingHole_3.2mm` (H1, NPTH 3.2 mm) + GND copper zone on B.Cu + two-layer
  keepout: `board check` passes all checks; saved `.kicad_pcb` contains `(zone`, `(keepout`,
  `np_thru_hole`; KiCad DRC 0 errors / 0 unconnected / 0 parity; `seda-routing inspect` reads
  8 footprints, 23 pads, 4 nets, 3 zone blocks, 1 via. `seda route --optimize --place --grid
  0.25 --passes 10 --drc` on a fresh blinky copy: placement step applied 2 moves, optimizer
  routed 4/4 nets (13 tracks, 1 via), native DRC passes, KiCad DRC ok.
- **BOM grouping polish:** missing-MPN / unverified-sourcing issues are reported once per
  grouped BOM row (references aggregated) instead of once per symbol.

## OpenCode bridge (`opencode-bridge.exe`)

sEDA 0.1.103 bundles `opencode-bridge.exe`, a local OpenAI-compatible HTTP adapter
(`/health`, `/v1/models`, `/v1/chat/completions`) that delegates prompts to OpenCode
(`opencode run --format json --agent <agent>`). Configure sEDA AI Settings with Base URL
`http://127.0.0.1:8790/v1`, Model `opencode/seda`, Path `/chat/completions`. The bundled
`skills/seda-cli/SKILL.md` plus a dedicated OpenCode `seda` agent let OpenCode drive sEDA
through its CLI (native saves are picked up by the open editor's `/api/revision` poll).

## Current limitations (honest scope)

- **Windows installer (build 64+):** `seda-<version>-setup.exe` is not code-signed, so
  Windows SmartScreen/User Account Control may warn; the default all-users install needs
  administrator approval (`{autopf}\SYUBEA\sEDA` = `C:\Program Files\SYUBEA\sEDA`), while
  `/CURRENTUSER` installs under `%LOCALAPPDATA%\Programs\SYUBEA\sEDA`. Inno Setup 6.3+
  (`ISCC.exe`) is needed only to rebuild the installer, not to run it.
- **Schematic functional blocks (build 63+, expanded build 65):** automatic classification
  remains a heuristic (library category/tags/name/description, reference prefixes and netlist
  connectivity); project-specific parts can be grouped manually with `sch block add` and are
  preserved by `sch block auto` until `--reset` is passed. Wire-aware layout moves symbols,
  pin-attached labels/no-connects, junctions, wire vertices on moved pins and free texts
  within 40 mm of a moved symbol, but is reverted to frame-only (warning) when the move would
  change the netlist (for example branch wires touching an unmarked wire interior, or labels
  on a moving wire segment). Blocks are written to `.kicad_sch` as plain dashed rectangles and
  bold text: KiCad renders them, but re-importing the mirror does not reconstruct sEDA block
  membership. Free-standing texts farther than 40 mm from every symbol stay in place.
- **Firmware logic (build 61+):** behaviors are a small reactive rule language (level/edge
  conditions, constant/toggle actions) for logic design, validation and simulation - not a
  full programming language or RTOS. Generated Arduino/C/MicroPython files are skeletons
  whose pin macros use schematic pin numbers (verify the board core numbering) and whose
  HAL stubs (C) must be wired to the MCU SDK. Simulation is logical (no timing, ADC/PWM or
  peripherals); `custom_code` is appended verbatim and is not parsed/simulated. The
  controller is assumed to be a schematic symbol with input/output/bidirectional pins.
- **sEDA-Routing routing workflow (build 60+, bundled build 66+):** routing uses `seda-routing` (bundled
  `seda-routing.exe` next to `seda.exe` in sEDA 0.1.66+; overrides via `--routing-bin`/`SEDA_ROUTING_BIN`/PATH/sibling
  workspace); the route dialog stores defaults in
  the native project (`routing`), and boolean project defaults are OR-combined with CLI flags
  (turn them off in the dialog / `update_routing`). `--neck-down-all` requires an explicit
  `--neck-down-width`. `route`/`optimize` keep the existing placement; sEDA-Routing placement runs in
  `place`/`joint` modes; `joint` refinement reports the unrouted count and per-net `unrouted_details` from the best routed candidate plan.
- **UI languages (build 59+):** the editor UI supports Korean, Spanish and English. Raw
  diagnostic strings generated by the engine/API (DRC failure item texts, ERC violation
  messages, CLI/JSON errors), AI replies, CLI output and README/log remain English; DRC
  check names and passing summaries are translated. Quick-ask AI prompts are sent in English.
  Adding another language means adding one column/rows to `scripts/i18n_table.py`, running
  `scripts/build_i18n.py`, and extending the selector options in `editor.html`.
- Single-sheet schematic (hierarchical sheets, buses and multi-unit symbol UI are future work).
- KiCad `.kicad_sch` import is a **flat single-sheet subset** (schematic-only project, or
  merged into a board project with `import-kicad ... --sch`); hierarchical sheets, buses and
  multi-unit symbols are still unsupported. Supported: lib symbols (unit 1 pins, body rectangle from graphics),
  symbol rotation and `mirror x|y`, local/global labels, wires, junctions, no-connects, text,
  power symbols -> power labels, `PWR_FLAG`-style power-output drivers as non-BOM symbols,
  and placeholder footprints for KiCad `Footprint` assignments (pads mirror symbol pins; real
  geometry comes from the PCB import). Not supported: hierarchical sheets, buses, multi-unit
  symbols (unit 1 only; other units skipped), embedded lib symbol graphics beyond bounding-box
  body rects, instance property overrides beyond Reference/Value/Footprint/DNP/in_bom, and
  power-symbol exact graphics. AF1400X import notes: 2 source ERC power-output conflicts
  (`+3V3`, `VDD_SPI`) and 2 single-pin UART nets are reported from the source pin types.
- KiCad `.kicad_pcb` + `.kicad_pro` import creates a **board-only** project (pads carry
  explicit fallback nets). The importer reads copper stackup, outline,
  footprints/pads (roundrect/circle/oval/rect; custom pads approximated by primitive bounding
  boxes), tracks/arcs (arcs as polylines), vias, zone/keepout outlines (unfilled; refill in
  KiCad), silkscreen text, netclasses (explicit + wildcard patterns) and design rules. Not
  imported: schematic, footprint silk/fab graphics, paste/mask-only pad apertures, oval drill
  slots (imported as round), exact custom-pad polygons, filled zone copper, mirrored back-side
  text. `.kicad_sch` remains write-only. KiCad stores absolute pad angles; sEDA stores relative
  pad rotation and writes the absolute angle on export. Bottom-side footprints are exported
  with B.Cu pads/layers and were spot-checked against KiCad pad layers/positions, but arbitrary
  bottom rotations/silk mirroring are not exhaustively validated.
- Native DRC `zone_fill`/`connectivity` audit the **native** scanline zone fill (0.25 mm grid,
  solid connection, no thermal-relief spokes; max 4M samples per zone/layer) — the same engine
  as native Gerber export. Separate pour islands are tracked as distinct regions, but grid
  quantization means sub-step slivers/clearances are approximated; KiCad-refilled pours are not
  read back. Native fill uses a cross-spoke thermal-relief approximation on same-net plated
  through-hole pads (0.4 mm nominal spokes, no spoke-angle/width configuration, no thermal
  relief on SMD pads or vias), so refill in KiCad and compare when exact pour geometry or
  thermal shapes are required for manufacturing sign-off. Zone and keepout outlines are
  exported to `.kicad_pcb` unfilled and keepouts are checked natively. `schematic_parity` compares part id, resolved footprint
  id and value only (not pad geometry/rotation of stale board snapshots); run `board sync`
  after library footprint changes. Edge-clearance checks use polygon/segment distances to the
  outline and cutouts; `pad_annular_ring` uses the minimum pad dimension for non-circular
  through-hole pads and skips NPTH/SMD pads; pad clearance/zone geometry now models oval (stadium) and roundrect (corner radius ratio, stored from KiCad `roundrect_rratio` and written back) polygons instead of treating them as plain rectangles, while custom pads remain bounding-box approximations and scanline zone fill still does not remove sub-cell copper islands (see `isolated_copper` threshold); `reference_plane` is a geometric midpoint/probe check (no current/return-path modeling); `impedance` is an analytical IPC-2141 microstrip/stripline approximation using uniform dielectric heights and nearest plane layers (no 2D field solver, solder-mask/coating effects, differential impedance or plane-void geometry), and `starved_thermal` samples the four cardinal spoke corridors of the native cross-spoke fill; `hole_to_board_edge` checks hole center distance to
  the nearest outline/cutout edge minus drill radius (no plated-slot support). `dangling_tracks`
  is endpoint-only (mid-track gaps are caught by clearance/connectivity); intentional stubs
  can be suppressed with audited DRC waivers (recorded in the report `waived` list), but
  waiver matching is substring-based rather than structured item ids (the Web UI Rules pane can
  edit rules, manage netclasses and add/remove waivers, and waive individual DRC result items
  from the formatted Check Result view via a reason modal; bulk waivers are still done via the
  add form, CLI or MCP). Tracks with an empty net are treated as graphic copper and skipped.
- KiCad footprint library entries are not installed, so `kicad-cli drc` reports
  `lib_footprint_issues` warnings (no errors).
- Built-in library sourcing entries are unverified placeholders until DigiKey validation is
  performed.
- Web editor is a professional-style secondary client (top bar, tool rail, docked Inspect /
  Layers / Library / Rules / Check panes, status bar, command palette, modal dialogs, Markdown
  AI chat, hover tooltips): select/move (Shift+click multi-select + group drag), wire/label/
  junction/NC, schematic delete tool (wire/label/junction/NC/symbol), track/via/rectangular
  copper or keepout zone (rectangle or polygon draw, keepout)/delete (track/via/zone), group rotate ?90?, Route (joint) button, DRC canvas markers,
  property inspector for footprints (with pad/net chips) and symbols
  (value/MPN/position/rotation/side/lock/DNP), layer visibility/active layer/dimming, grid/snap
  controls, add library component or board-only footprint, remove footprint, design rules,
  netclass editor and DRC waiver tools. View/selection state (zoom, pan, selection, hidden
  layers, active layer) is page-memory only; dock tab and panel widths persist in
  `localStorage`. Advanced schematic editing (wire vertex/shape editing, reference rename,
  symbol property edits beyond the inspector), interactive push-and-shove routing, Web-UI
  KiCad import (available via CLI/MCP only) and 3D WebGL preview remain future work. Live
  drag preview now covers single- and multi-footprint (Shift+click / box select) drags and
  relies on sEDA-Routing incremental routing (unavailable/failed previews are silently skipped and
  group reroute never leaves an incomplete route committed; pads of dragged footprints stay
  drawn at the original position until drop). Removing a synced footprint does not remove its schematic symbol; Sync
  Board re-adds it.
- Built-in AI assistant can call nine **read-only** project tools and `seda_propose_edit`, which
  validates a proposed edit batch on a project copy and returns it as a proposal. The assistant
  never writes project files by itself: a proposal is applied only by an explicit user/agent
  action (Web UI **Apply**, CLI `apply-actions`, HTTP `apply_actions`, MCP `seda_apply_actions`).
  Proposal validation checks schema/references/rules, not design intent — review the actions
  JSON before applying. Applied actions can be rolled back with the last-20-snapshot undo/redo
  history (`.seda/history`, Web UI Undo/Redo, `seda undo`, MCP `seda_undo`), though history is
  a simple linear stack (no named branches; snapshots are plaintext project JSON and larger
  projects duplicate up to 20 native files). Web UI pending proposals are now persisted in
  browser `localStorage` per project (plaintext, last 10, including checkbox exclusions) and
  can be partially applied; there is no server-side proposal store or audit log, and
  proposals are still not applied automatically. The edit-action whitelist covers footprints, symbols/parts,
  wires/labels/junctions/NC, tracks/vias, zones, outline, layer count, netclasses, rules,
  waivers, board text and routing defaults, but not skills or file/library management; schematic symbol
  deletion and wire/label editing remain manual/CLI-only in the Web UI unless applied through edit actions.
  Tools depend on model function-calling support; if the endpoint rejects `tools` it falls back
  to plain chat (and no tool data is fetched beyond the compiled system prompt). Tool loops are
  capped at 6 rounds / 16 calls, 16k chars per result, 20 actions per batch and 5 proposals per
  reply; large BOM/board/netlist results may be truncated. The Web UI streams replies (SSE) with
  Stop and tool events; CLI/MCP calls are non-streaming. It requires an external
  OpenAI-compatible endpoint; no model is bundled. Model discovery assumes the endpoint exposes
  `<root>/models` (custom non-standard paths may not be listable). File API keys are stored in
  plaintext in `.seda/ai.json`; Web UI chat history is kept in browser `localStorage` (plaintext,
  last 40 messages per project) and conversations
  are sent to the configured endpoint, so do not send secrets in prompts. System prompts
  truncate long footprint/net lists (60 footprints, 50 nets, first 6 BOM/DRC items). Upstream
  reasoning fields (`reasoning_content`) are not displayed.
- PDF drawings use built-in Helvetica Type1 fonts for ASCII text and embed a full system
  Unicode TrueType (`.ttf` outlines only: no OTF/CFF, `.ttc` collections or variable-font
  instancing; bold/italic are not synthesized, all non-ASCII text uses the single embedded
  font; no subsetting so each PDF grows by the compressed font size, ~7 MB with Malgun Gothic;
  if no font with both Latin and Korean coverage is found, non-ASCII text becomes `?`).
  Complex schematics are fit to one A4 landscape page (no auto page split).
  3D preview is an approximate z-buffer render: board substrate uses the triangulated outline
  polygon (cutouts shown as dark overlays rather than true holes), procedural bodies are
  simplified, silkscreen text is not rendered, and external models support STL, OBJ and STEP
  (planar + cylindrical faces) in footprint-local mm coordinates. PNG output uses uncompressed stored blocks (larger file
  size); XLSX stays stored for zip-compatibility, while `gerbers.zip`/`package.zip`/project
  archives are compressed with deflate (stored when smaller) and transparently use ZIP64 for
  large/64K+ entry archives (in-memory build, so >4 GB archives still need memory); stored
  ZIP and deflate (method 0/8, no data descriptors) are accepted on import; `package.zip` is
  not listed inside `manifest.json` to avoid a self-hash. Project archive import is
  unencrypted (manifest hashes provide integrity, not secrecy) and cannot merge into an
  existing non-empty directory; symlinks, `out/`, `.seda/history` and `.seda/ai.json` are
  excluded from exports.
- STEP export uses planar B-rep solids plus analytic `CYLINDRICAL_SURFACE` cylinders (the
  only curved shapes the procedural bodies need), arranged in a root assembly with one child
  product per board/component (two-level hierarchy; nested sub-assemblies are not created):
  there are no cone/sphere/torus/B-spline surfaces; overlapping sub-parts stay separate solids
  unless `--fuse-shapes` is given, and that CSG union covers procedural bodies only (box
  sub-parts plus 24-gon tessellated cylinders - fused cylinders lose their analytic
  `CYLINDRICAL_SURFACE`; external STL/OBJ/STEP meshes are never fused; the fusion result has
  more triangular faces, adds 4-10 micron separation offsets and is not a minimal-face
  B-rep); outer-layer copper (pads, track segments, via barrels) is exported only with
  `--copper` (zones, solder mask and keepout cutouts are not exported; NPTH pads contribute
  no copper; plated THT pads have drill holes, stackup-positioned inner rings and a 0.025 mm
  plated barrel tube, but pad barrels overlap the rings only by sharing the barrel outer
  surface and are not fused; copper creates one solid per pad/track segment/via/layer plus
  one per plated THT pad so large boards produce large files - AF1400X: 2,942 solids, 73.0
  MB). Silkscreen (`--silkscreen`) and board texts are flat zero-thickness
  open-surface quads from the 5x7 bitmap font (run-merged pixels, no stroke widths, non-ASCII
  characters skipped; footprint labels are always horizontal and placed at `(fp.x, fp.y -
  0.3)`, not KiCad footprint-text positions); external STL/OBJ/STEP models with
  open/non-manifold/non-orientable components
  are exported as an uncolored one-sided `SHELL_BASED_SURFACE_MODEL` open shell (no
  solidification/capping, no thickness, not a watertight solid; closed components of the
  same model remain solids), the header timestamp is the current UTC time unless
  `--timestamp` is given; the board substrate has no drill holes unless `--drill-holes` is
  given (then pad/via drills are cut as 16-gon cylinders; cutout walls stay straight polygons
  without plating). STEP import tessellates `PLANE`, `CYLINDRICAL_SURFACE` and
  `CONICAL_SURFACE` faces with `LINE`/`CIRCLE` edge curves and applies assembly occurrence
  transforms (edge curves: `LINE`, `CIRCLE`, `ELLIPSE`, non-rational
  `B_SPLINE_CURVE_WITH_KNOTS`; rational/complex B-splines, polylines and composite curves
  are not supported), while faces on spheres, tori and B-spline/NURBS surfaces are skipped
  and reported (`skipped_faces`, `warnings`); hole triangulation
  assumes simple non-overlapping planar loops (hole bridging still O(V^2) worst case per
  hole for pathological polygons, though common boards with hundreds of holes now import in
  seconds), circle/cylinder tessellation is fixed-angle (10-15 degrees, no chord tolerance
  control), `TRIMMED_CURVE` bounds come from the edge vertices, and imported STEP geometry
  is converted to a triangle mesh only (B-rep topology and colors are not preserved).
- Built-in `STM32F103C8T6` and `USB_C_16P` footprints are simplified library placeholders
  (pin/pad mapping, courtyard and basic geometry); verify the exact land pattern against the
  manufacturer datasheet before manufacturing.
