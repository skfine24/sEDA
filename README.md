<div align="center">
  <img src="docs/logo.png" width="120" alt="sEDA logo">
  <h1>sEDA</h1>
  <p><strong>AI-first electronic design automation — schematic, BOM, PCB, routing, firmware logic and manufacturing outputs in one self-contained Rust toolkit.</strong></p>
  <p>
    <img alt="Version" src="https://img.shields.io/badge/version-0.1.109-4c9aff">
    <img alt="License" src="https://img.shields.io/badge/license-MIT-3fb950">
    <img alt="Rust" src="https://img.shields.io/badge/Rust-2021-black?logo=rust">
    <img alt="Platforms" src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-0078d4">
    <img alt="Tests" src="https://img.shields.io/badge/tests-150%20passing-3fb950">
    <img alt="MCP tools" src="https://img.shields.io/badge/MCP%20tools-63-blueviolet">
    <img alt="UI languages" src="https://img.shields.io/badge/UI-3%20languages%20(ko%2Fes%2Fen)-d29922">
  </p>
</div>

---

sEDA is a pure-Rust EDA workspace that takes a board from **schematic to firmware to fab
files** in one project folder. Every operation is available headlessly through a typed CLI
and an MCP stdio server for AI agents, while humans get a modern Web editor (and a native
Windows window) with an embedded AI design assistant.

No Python, Node or KiCad installation is required for schematic capture, ERC, BOM, PCB CAD,
native DRC, Gerber/Excellon export, STEP export/import, firmware simulation or code
generation. KiCad is optional for cross-validation (`kicad-cli pcb drc`) and bidirectional
import.

## ✨ Highlights

| | |
|---|---|
| 🧠 **Agents first** | 62 MCP tools + the same typed command API used by the Web editor. AI edit proposals are validated on a project copy and applied only after explicit human approval, with undo/redo history. |
| 🖥️ **Native Windows window** | `seda-gui.exe` hosts the Web editor in a WebView2 window with icon, VERSIONINFO and manifest — double-click to open the current folder's project or a demo project.; `seda-gui.exe --project <dir|file>` opens a specific project. |
| 🌐 **3 UI languages** | Korean, Spanish and English — switch live in the top bar (`한국어 / Español / English`), persisted per browser; `?lang=ko|es|en` override. |
| 📐 **Schematic → PCB → fab** | Schematic capture + ERC, BOM (CSV/MD/XLSX/JLCPCB), placement/CPL, native PCB CAD with DRC, A4 PDF/PNG drawings, Gerber/Excellon, 3D isometric PNG and AP214 STEP export/import. |
| 🧭 **sEDA-Routing built in** | `seda route` drives the [sEDA‑Routing](../sEDA-Routing) engine (plan, multi-strategy optimize, joint placement+routing, incremental rerouting), with project-level routing defaults and a full routing dialog in the editor. |
| ⚙️ **Firmware / behavior logic** | Design the board's operating logic in the same project: signal map against the schematic MCU, reactive behavior rules (level/edge), deterministic tick simulation, and Arduino / C / MicroPython skeleton generation with pin map. |
| 🔁 **KiCad interoperability** | Every save writes KiCad-compatible mirrors (`.kicad_sch`, `.kicad_pcb`, `.kicad_pro`); import existing KiCad boards and flat schematics into editable sEDA projects. |
| 📦 **One executable** | Static-CRT Windows x64 release (`seda.exe` + `seda-gui.exe`); also builds on macOS and Linux as a single CLI binary. |

## 📸 Screenshots

| PCB layout — routed project (한국어 UI) | Firmware logic designer |
|---|---|
| ![PCB layout](docs/screenshots/editor-pcb-ko.png) | ![Firmware logic](docs/screenshots/editor-logic-ko.png) |

| Native DRC results | sEDA-Routing routing dialog |
|---|---|
| ![DRC results](docs/screenshots/editor-check-ko.png) | ![Routing dialog](docs/screenshots/editor-route-dialog-ko.png) |

<p align="center"><img src="docs/screenshots/editor-via-in-pad-en.jpg" width="960" alt="Native via-in-pad DRC findings and Console CLI output (English UI)"></p>
<p align="center"><sub>Native <code>via_in_pad</code> DRC findings (Check panel) and streamed CLI output in the Console tab (English UI)</sub></p>

| Schematic editor | Spanish UI (Español) |
|---|---|
| ![Schematic editor](docs/screenshots/editor-schematic-ko.png) | ![Spanish UI](docs/screenshots/editor-pcb-es.png) |

<p align="center"><img src="docs/screenshots/board-3d.jpg" width="640" alt="3D isometric board render"></p>

## 🚀 Quick start

### Windows release (recommended)

**Installer (recommended)** — run `seda-0.1.103-setup.exe`:

- Default install folder: `C:\Program Files\SYUBEA\sEDA` (all users; Windows asks for
  administrator approval). Non-administrator accounts can choose *Install for me only*
  (`%LOCALAPPDATA%\Programs\SYUBEA\sEDA`), or run setup with `/CURRENTUSER`.
- Options page (all three checked by default on first install): create Start Menu shortcuts
  (`sEDA`, `sEDA CLI`, uninstall), create a desktop icon, and add the install folder to `PATH`
  so `seda` works in new terminals (uninstall removes the `PATH` entry again).
- Wizard languages: English, 한국어, Español. Uninstall from Settings → Apps → sEDA.
- The installer is not code-signed, so Windows SmartScreen may ask for confirmation.

**Portable zip** — download / unpack `seda-0.1.103-win64.zip`:

1. Double-click **`seda-gui.exe`** — a native window opens the project in the current folder,
   or creates a demo project at `%SEDA_HOME%\demo` (default `%USERPROFILE%\sEDA\demo`).
   Pass `--project <dir|file>` (or a positional path) to open a specific project;
   `--help` and `--version` are also supported.
   Microsoft Edge WebView2 Runtime is preinstalled on Windows 10/11; if it is missing, the
   editor opens in your default browser instead.
2. Prefer the terminal? `seda.exe` is the full CLI (`seda.exe --help`, `seda.exe doctor`).

### Update check and self-update

sEDA checks the SYUBEA release directory (`http://192.168.0.25:9000/seda`) by default:

```powershell
seda update --check                 # compare running version with the release server
seda update --list                  # list published releases from the server
seda update                         # download portable ZIP, verify SHA-256, extract to %USERPROFILE%\sEDA\updates
seda update --release 0.1.70        # download/reinstall/rollback a specific published release
seda update --installer --apply     # download the Windows setup EXE, verify and run it silently
```

Use `--server <url>` or `SEDA_UPDATE_URL` to point at another `seda-release/1` server.
In the Web/native editor, the update check runs once at startup in the background; when
a newer release is available, the top-bar **Update** button is highlighted and a status-bar
`Update available: vX` link appears. Open the dialog (button/palette/status link) to see
release notes, pick any published release from the **Release** selector and download the
verified portable update or installer. The server-side publisher is `seda/publish.php`
in the SYUBEA web tree.

### Build from source

```bash
git clone https://github.com/skfine24/sEDA.git seda && cd seda
cargo build --release        # target/release/seda(.exe) + seda-gui(.exe)
cargo test --workspace       # 150 tests
```

> The native window (`seda-gui.exe`) is Windows-only; macOS/Linux build the `seda` CLI and
> use the Web editor via `seda serve`.

### 60-second CLI tour

```bash
# 1. New project
seda new ./blinky --name blinky --layers 2 --width 60 --height 40

# 2. Schematic: regulator, MCU, resistor, LED + nets
seda --project ./blinky sch add-part --part AMS1117-3.3   --ref U1 --value 3.3V --x 60 --y 40
seda --project ./blinky sch add-part --part ATtiny85-20SU --ref U2 --value ATtiny85 --x 115 --y 45
seda --project ./blinky sch add-part --part R_0603        --ref R1 --value 1k --x 40 --y 40
seda --project ./blinky sch add-part --part LED_0603      --ref D1 --value Green --x 30 --y 40
seda --project ./blinky sch add-label --name VCC --at-pin U1.2 --kind power
seda --project ./blinky sch add-label --name VCC --at-pin U2.8 --kind power
seda --project ./blinky sch add-label --name LED --at-pin U2.5 --kind local
seda --project ./blinky sch block auto        # functional blocks: frame + arrange by function
seda --project ./blinky erc && seda --project ./blinky netlist

# 3. PCB + routing (sEDA-Routing)
seda --project ./blinky board sync
seda --project ./blinky route --optimize --objective completion
seda --project ./blinky board check

# 4. Firmware logic: signals, behaviors, simulation, code generation
seda --project ./blinky firmware set-target --ref U2 --language arduino --name blinky_fw
seda --project ./blinky firmware add-signal --name LED --pin 5 --direction output
seda --project ./blinky firmware add-signal --name BTN --pin 6 --direction input_pullup
seda --project ./blinky firmware add-behavior --name toggle --when "rise(BTN)" --do "LED = toggle"
seda --project ./blinky firmware validate
seda --project ./blinky firmware simulate --input "BTN=0,1,1,0,1"
seda --project ./blinky firmware generate      # firmware/blinky_fw.ino + pinmap.md

# 5. Manufacturing outputs
seda --project ./blinky gerber --out ./blinky/out/gerbers
seda --project ./blinky package                # gerbers, BOM/CPL, PDFs, PNGs, manifest, zips
# also: board image --view 3d, board step, sch pdf, board placement-pdf, bom --format xlsx|jlc

# 6. Human UI + AI assistant + MCP
seda --project ./blinky serve --port 8765      # Web editor (includes the AI panel)
seda mcp                                       # MCP stdio server for AI agents
seda --project ./blinky ai setup --base-url http://localhost:11434/v1 --model llama3.1
```

Every mutating command autosaves (use `--no-save` to batch edits, then `seda save`). Output
is JSON on stdout; exit codes: `0` success, `2` design/check failure (ERC/DRC/incomplete
routing/invalid firmware), `1` usage or runtime error.

## 🧩 Feature tour

### Schematic, ERC and BOM
- Place library parts (embedded library + project/external JSON overlays), connect pins with
  wires or labels, add junctions and no-connects; render SVG/PDF.
- **Functional blocks**: `seda sch block auto [--no-layout] [--reset]` classifies symbols
  into Power / Controller / Interface / Sensors / Indicators / Connectors / Other using
  library metadata (category, tags, name, description), reference prefixes and the netlist,
  frames them with titled color tabs and arranges symbols with their pin labels, wire
  vertices and nearby free texts into a tidy block layout (netlist verified; falls back to
  framing with a warning if existing wires would change connectivity). User-defined blocks
  (`sch block add --name N --refs "U1,C1"`, `remove`, `clear`) are preserved by later `auto`
  runs unless `--reset` is passed. Frames render in SVG, PDF, the Web editor (palette:
  organize / clear) and are written to `.kicad_sch` as dashed rectangles with bold titles;
  `sch describe` / `/api/state` expose `blocks`. The editor's **Block Diagram** tab shows
  an SVG block diagram with inter-block net connections (click a block to highlight edges,
  toggle net labels, refresh or organize blocks into the schematic).
- ERC (pin conflicts, power nets, single-pin nets, schematic parity), netlist extraction.
- BOM as JSON/CSV/Markdown/XLSX/JLCPCB format with sourcing verification
  (`lib verify`), DNP handling and BOM rules from design skills.

### PCB CAD and native DRC
- Board outline, stackups (2/4/6/8 layers), footprint placement with rotation/side/lock,
  tracks, arcs, vias (through/blind/buried/micro), zones and keepouts, silkscreen text.
- **Realistic 3D preview**: `seda board image --view 3d [--engine native|kicad|auto] [--yaw deg --pitch deg]`
  (native camera angles; `/api/render3d?yaw=&pitch=` in degrees; auto uses native when angles are given) loads
  footprint STEP/STL/OBJ models (`${KICAD*_3DMODEL_DIR}` / `${KIPRJMOD}` / project
  `libs/3dmodels` resolved, then the embedded built-in STEP model store in
  `library/builtin/3dmodels` keyed by file name; built-in catalog footprints carry their model
  path so new placements reuse it without downloading, and `builtin:3dmodels/<file>` forces the
  embedded model) with full model offset/rotation/scale transforms, smooth shading,
  component colours, top and bottom copper/silkscreen, floor shadow and bottom-side parts;
  footprints without a model get oriented procedural fallback bodies (USB-C shell/slot,
  pin headers, ICs with leads, fuses, switches) derived from pads/package/refdes in both the
  native 3D renderer and STEP export; visible footprint reference labels (`silk_ref`) render on
  their KiCad-compatible top/bottom positions; bottom-side procedural bodies in STEP export mirror
  below the substrate; the `kicad` engine renders through `kicad-cli pcb render` for STEP models,
  silkscreen, solder mask and shadows.
  The editor **3D** top-bar button opens a 3D Preview dialog with an interactive offline WebGL
  mode (left-drag orbit, Shift/right/middle-drag pan, wheel zoom, double-click fit,
  Iso/Top/Bottom/Front/Back/Fit presets, auto-rotate, floor grid toggle, `/api/model3d`) plus Image preview
  (engine selector, refresh, PNG download, `/api/render3d`; dragging the image also rotates
  the view by switching to Interactive 3D). The dialog reports 3D model coverage from
  `/api/modelcheck` (resolved/total plus fallback footprint references with details on hover),
  has **Edit 3D model...** to assign/clear a footprint model path + offset/rotation/scale from
  the UI (including uploading a local STEP/STP/STL/OBJ file into `libs/3dmodels`), and the WebGL
  toolbar has **Save view PNG** to export the current interactive view.
  `seda board model-check [--verbose]` reports missing/no-model footprints (verbose adds each
  footprint's local/builtin resolved source); `seda board set-model <REF>
  --model <path> [--offset x,y,z] [--rotate x,y,z] [--scale x,y,z] [--auto-align]` assigns/clears a footprint
  3D model and transform (`--auto-align` centers the model XY bbox on the pad bbox and picks
  the best 90-degree Z rotation by aspect ratio; also Web command `set_model`, MCP
  `seda_board_set_model` and `seda_model_check`; MCP `seda_render` `pcb_3d` accepts `engine`,
  `yaw` and `pitch`). `board sync` preserves an existing board model/transform when the
  library footprint has no model and copies the full transform when it does. PNG exports are
  zlib-compressed. KiCad `.kicad_pcb` export writes footprint `(model (offset)(scale)(rotate))` blocks.
- Native DRC: outline, footprint fit, schematic parity, courtyard overlap, track width, via
  size, via-in-pad (drill hole overlapping SMD pad copper), annular ring, zone fill, clearance,
  connectivity, isolated copper, thermal relief, reference planes, controlled impedance,
  dangling tracks, keepout, hole/edge clearances, net length/skew, solder-mask web with
  audited waivers. — with audited waivers.

- Extra checks/automation: optional `tht_opposite_side_clearance_mm` DRC (THT lead holes vs
  opposite-side footprint courtyards, 0 disables); `seda board repair-islands --net GND`
  automatically repairs isolated zone islands with DRC-validated stitching vias and short
  tracks; `seda lib gen-connector --pitch 1.25 --rows 1 --pins 6 --kind header` generates
  parametric 1xN/2xN THT connector library parts (embedded 1.25 mm 3D models are selected
  automatically for 1x6 and 2x3 header/socket); `seda route --summary --progress` prints a
  compact report with live progress and auto-retries alternate seeds/grid when 1-2 nets stay
  unrouted (`--no-auto-retry` disables); `--optimize` enables progress automatically.

### sEDA-Routing routing (primary router)
- Modes: `route` (sEDA-Routing plan routing stage), `optimize` (multi-strategy sweep), `place`
  (sEDA-Routing placement + routing), `joint` (routed placement candidates + incremental refinement),
  `incremental` (re-route selected nets or a footprint's nets, other copper preserved).
- Project routing defaults (`project.routing`): grid, passes, attempts, seed, objective, via
  cost, soft penalty, auto/fine neck-down, microvias + diameter/drill, blind/buried via pairs,
  soft pad escape, no-stitch-vias, no-avoid-plane-voids, skip-zone-nets.
- In the editor, the **Route** button opens a translated routing dialog with all options and
  a result summary (tracks, vias, routed length, unrouted nets, native DRC, elapsed time).

### Firmware / behavior logic
- `project.firmware`: target MCU, language (`arduino` / `c` / `micropython`), signals
  (logical name → MCU pin/net, direction, active-low), behaviors and custom code.
- Behaviors: `when` conditions (`start`, `always`, `BTN == 1`, `!BTN`, `rise(BTN)`,
  `fall(BTN)`, `A && !B`) → actions (`LED = 0|1|toggle`).
- Validation against the schematic netlist (pin exists, not a power pin, unique signal per
  pin, net match); deterministic tick simulation with input stimulus; skeleton code
  generation (`<name>.ino` / `.c` / `.py` + `pinmap.md`).
- Editor **Logic** tab: target/language/signals/behaviors/custom code, Validate, Simulate
  and Generate with inline results.

### Manufacturing outputs
- Native **Gerber RS-274X + Excellon** export with scanline-filled zones.
- `seda package`: Gerbers, BOM (CSV/XLSX/JLC), CPL (detailed/JLC), A4 schematic and placement
  PDFs, 2D/3D PNGs, `manifest.json` (SHA-256) and upload-ready `gerbers.zip` / `package.zip`.
  Runs the native DRC (including `via_in_pad`, clearance and connectivity) first and refuses
  to build a package from a failing board unless `--allow-drc-errors` is passed; DRC status and
  failed check names are recorded in the manifest/output (`--allow-drc-errors` keeps the
  failures as warnings and audit data).
- A4 landscape vector PDFs with embedded TrueType Unicode font, XLSX BOM, pick-and-place CPL.
- **AP214 STEP** export: board, components, fused shapes, copper layers, silkscreen, drill
  holes, assembly hierarchy — and STEP import/tessellation (planes, cylinders, cones,
  circles/ellipses/B-splines).

### KiCad interoperability
- Every save writes `.kicad_sch`, `.kicad_pcb`, `.kicad_pro` mirrors.
- `seda import-kicad <pcb> <dir> [--sch <sch>]` imports boards (stackup, pads, tracks, vias,
  zones, netclasses, rules) and flat schematics (pins, labels, wires, power symbols,
  `PWR_FLAG` drivers) into editable sEDA projects.

### AI assistant and agents
- Built-in chat with any OpenAI-compatible `/chat/completions` endpoint (OpenAI, OpenRouter,
  Ollama, LM Studio, vLLM), project context attached automatically (layers, footprints, nets,
  ERC, DRC, BOM, firmware logic).
- Read-only project tools via function calling + `seda_propose_edit` (validated edit
  proposals, never auto-applied; review cards with Apply/Dismiss in the Web UI, `seda
  apply-actions` in the CLI). Streaming replies, model discovery, persisted chat history.
- MCP stdio server (`seda mcp`, **63 tools**):

| Group | Tools |
|---|---|
| Project | `seda_project_new`, `seda_project_info`, `seda_save`, `seda_undo`, `seda_redo`, `seda_archive_export`, `seda_archive_import` |
| Library | `seda_library_search`, `seda_library_get`, `seda_library_verify` |
| Schematic / checks | `seda_schematic_describe`, `seda_schematic_add_part`, `seda_schematic_connect`, `seda_schematic_wire`, `seda_schematic_label`, `seda_schematic_add_junction`, `seda_schematic_add_nc`, `seda_schematic_move`, `seda_schematic_set`, `seda_schematic_blocks`, `seda_erc`, `seda_netlist`, `seda_bom` |
| PCB | `seda_board_sync`, `seda_board_describe`, `seda_board_setup`, `seda_board_move`, `seda_board_netclass`, `seda_board_waivers`, `seda_board_stats`, `seda_board_rules`, `seda_board_set`, `seda_board_add_footprint`, `seda_board_remove_footprint`, `seda_board_add_track`, `seda_board_add_via`, `seda_board_add_zone`, `seda_board_add_text`, `seda_board_remove_track`, `seda_board_remove_via`, `seda_board_check`, `seda_render` |
| Routing / firmware | `seda_route`, `seda_firmware_describe`, `seda_firmware_set`, `seda_firmware_validate`, `seda_firmware_generate`, `seda_firmware_simulate` |
| Import / export | `seda_kicad_import`, `seda_kicad_import_sch`, `seda_step_import`, `seda_export_gerber`, `seda_package` |
| Skills / AI | `seda_skill_list`, `seda_skill_show`, `seda_skill_apply`, `seda_skill_add`, `seda_skill_check`, `seda_apply_actions`, `seda_ai_status`, `seda_ai_setup`, `seda_ai_ask`, `seda_ai_models` |

Example MCP client entry:

```json
{
  "mcpServers": {
    "seda": { "command": "C:\\\\path\\\\to\\\\seda.exe", "args": ["mcp"] }
  }
}
```

### Web editor and desktop window
- Embedded, offline, single-file editor served by `seda serve` (std-only HTTP server) and
  hosted natively by `seda-gui.exe` (tao + wry + WebView2).
- **Windows installer** (Inno Setup 6): `seda-<version>-setup.exe` installs `seda-gui.exe`,
  `seda.exe`, docs and examples to `C:\Program Files\SYUBEA\sEDA` with selectable Start Menu
  and desktop shortcut options, an optional `PATH` entry and an uninstaller
  (English/Korean/Spanish wizard).
- PCB/schematic views with drag-to-move, group multi-select, track/wire/via/zone tools,
  inspector, layers, library search, design rules/netclasses/waivers, DRC/ERC panel,
  firmware Logic tab, command palette (`Ctrl+K`), keyboard shortcuts (`?`), AI chat panel
  and live incremental rerouting when footprints are dragged (**Auto-route** toggle).
- UI languages: **한국어 / Español / English** (654 translated strings per non-English
  language), light/dark theme, DPI-aware native manifest.

### Project hygiene
- Undo/redo history (last 20 content-changing saves), portable project archives (ZIP with
  SHA-256 manifest), design skills (`skill apply/check`), JSON schema (`seda/1`).

## 🗂️ Project layout

```
crates/
  seda-core/         Data model (schematic, board, netclasses, firmware, routing options)
  seda-library/      Built-in component library + JSON overlays + sourcing checks
  seda-schematic/    ERC, netlist extraction, schematic SVG rendering
  seda-bom/          BOM aggregation, variants, CSV/Markdown/JLCPCB output
  seda-cad/          PCB CAD operations, scanline zone fill, native DRC
  seda-kicad/        KiCad .kicad_pcb / .kicad_sch / .kicad_pro import & export
  seda-gerber/       Native Gerber RS-274X and Excellon drill export
  seda-skills/       Design skill packs (requirements, checks, placement hints)
  seda-export/       PDF/XLSX/PNG/CPL/STEP export & import, project archives
  seda-cli/          `seda` CLI, `seda-gui` native window, HTTP server, MCP server,
                     AI assistant, embedded editor HTML/CSS/JS (10 crates total)
docs/                Reference manual, screenshots
examples/blinky/     Sample ATtiny85 LED board project
scripts/             Release packaging (portable zip + Inno Setup installer), icon/wizard
                     image generators, i18n build/check scripts
skills/, library/     Design skill packs and component library data
```

A project folder holds the native `<name>.seda.json` (source of truth), KiCad mirrors,
optional `.seda/` settings/history/skills, `out/` artifacts, `firmware/` generated files.

## 🛠️ Build, test and release

```bash
cargo build --release            # target/release/seda(.exe) + seda-gui(.exe)
cargo test --workspace           # 189 tests
python scripts/check_i18n.py     # dictionary parity + static coverage + node --check
powershell -ExecutionPolicy Bypass -File scripts/make_dist.ps1 [-SkipBuild] [-SkipInstaller]
```

`make_dist.ps1` builds the embedded `sEDA-Routing/` and `opencode-bridge/` subprojects and
packages `dist/seda-<version>-win64/` (sEDA binaries + bundled `seda-routing.exe` +
`opencode-bridge.exe` + `skills/seda-cli/SKILL.md`, README, docs, LICENSE, example project),
a portable zip, the Inno Setup installer `dist/seda-<version>-setup.exe` (when Inno Setup 6
is installed; `-SkipInstaller` skips it) and `SHA256SUMS.txt`. The embedded subprojects are
sEDA-only and versioned in lockstep with the sEDA release. sEDA-Routing was formerly named
sPCB-Routing (`spcb`); the old binary, environment variable, CLI flag and config directory are
still accepted as legacy fallbacks.

## 📚 Documentation

- **[docs/REFERENCE.md](docs/REFERENCE.md)** — full CLI reference, output formats, file
  layouts, validation history and detailed limitations.
- **[log.md](log.md)** — engineering change log (every build with root causes and validation).
- **[examples/blinky](examples/blinky)** — sample project (schematic, board, skills).
- `seda --help`, `seda <command> --help` — built-in CLI reference.

## ⚠️ Scope and limitations (summary)

- Single-sheet schematic; KiCad schematic import is a flat single-sheet subset.
- Native DRC is cross-checked against KiCad; KiCad remains the authority for sign-off.
- Routing uses the bundled sEDA-only `seda-routing.exe` (source subproject `sEDA-Routing/`, embedded version 0.1.103; placed next to `seda.exe` in the release package).
- Optional OpenCode integration uses the bundled `opencode-bridge.exe` (subproject `opencode-bridge/`, OpenAI-compatible localhost endpoint) plus the `seda-cli` OpenCode skill; OpenCode itself is installed separately.
- Firmware behaviors are a small reactive rule language (level/edge conditions,
  constant/toggle actions) for logic design, validation and simulation — not a full RTOS or
  timing/ADC/PWM simulator; generated Arduino/C/MicroPython files are skeletons and pin
  numbers must be checked against the board core.
- UI is Korean/Spanish/English; raw engine diagnostics and AI replies remain English.
- See [docs/REFERENCE.md](docs/REFERENCE.md#current-limitations-honest-scope) for the
  complete list.

## 📄 License

[MIT](LICENSE) © sEDA contributors.

sEDA is an independent project; [sEDA‑Routing](../sEDA-Routing) is the bundled placement and
routing engine, developed and released together with sEDA.
