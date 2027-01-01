//! Dedicated MCP stdio server for sEDA (`seda mcp`).
//!
//! Newline-delimited JSON-RPC 2.0 exposing the same typed CAD/schematic/BOM/
//! routing/skill operations that the CLI and Web API use.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use crate::ai;
use crate::ops;
use crate::project::{load_library, load_project, safe_stem, save_project, ProjectCtx};
use seda_bom::{bom_to_csv, bom_to_jlc_csv, build_bom, BomOptions};
use seda_cad::{
    add_board_footprint, add_board_text, add_track, add_via, add_zone, board_stats, move_footprint,
    remove_footprint, render_board_svg, remove_track, remove_via, run_drc, set_copper_layers,
    set_footprint_fields, set_footprint_model, set_outline_rect, sync_board,
};
use seda_core::Project;
use seda_export::{
    board_png_2d, board_png_3d_with_base_view, board_step_with_options, bom_to_xlsx,
    load_step_mesh, mesh_to_ascii_stl, mesh_to_obj, placement_pdf, pos_to_csv, schematic_pdf,
    StepOptions,
};
use seda_gerber::{export_gerber_with_options, GerberOptions};
use seda_library::Library;
use seda_schematic::{extract_netlist, render_schematic_svg, run_erc};
use seda_skills::{
    add_skill_file, apply_skill, builtin_skills, check_skills, load_enabled_skills, load_index,
    load_skill_file, merged_pcb,
};

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
    })
}

fn tools() -> Value {
    let project = json!({"type": "string", "description": "Project directory or .seda.json path (default: current directory)"});
    json!([
        {
            "name": "seda_project_new",
            "description": "Create a new sEDA project directory with native .seda.json and KiCad-compatible mirrors.",
            "inputSchema": schema(json!({
                "dir": {"type": "string"},
                "name": {"type": "string"},
                "layers": {"type": "integer", "enum": [2, 4, 6, 8]},
                "width": {"type": "number"},
                "height": {"type": "number"}
            }), &["dir"])
        },
        {
            "name": "seda_project_info",
            "description": "Project summary: native/KiCad files, layers, footprints, nets, ERC/BOM counts, applied skills.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_save",
            "description": "Save native project + KiCad-compatible .kicad_sch/.kicad_pcb/.kicad_pro + out/netlist.json, erc.json, bom.csv.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_library_search",
            "description": "Search the independent sEDA component library (built-in + project library overlays).",
            "inputSchema": schema(json!({"project": project, "query": {"type": "string"}}), &["query"])
        },
        {
            "name": "seda_library_get",
            "description": "Show a library part: symbol pins, footprints/pads, MPN, sourcing status and lint issues.",
            "inputSchema": schema(json!({"project": project, "id": {"type": "string"}}), &["id"])
        },
        {
            "name": "seda_library_verify",
            "description": "Record supplier sourcing evidence (distributor, SKU, optional MPN which must match the library MPN, stock, unit_price, currency, URL) for library parts and write verified PartDef overrides to <project>/library/sourcing_verified.json so BOM sourcing warnings clear. Rejects MPN mismatches, non-http(s) URLs, negative prices and unknown parts before writing.",
            "inputSchema": schema(json!({
                "project": project,
                "records": {
                    "type": "array",
                    "minItems": 1,
                    "items": {
                        "type": "object",
                        "properties": {
                            "part": {"type": "string", "description": "Library part id, e.g. R_0603"},
                            "distributor": {"type": "string", "description": "DigiKey, LCSC, ..."},
                            "sku": {"type": "string"},
                            "mpn": {"type": "string"},
                            "stock": {"type": "integer"},
                            "unit_price": {"type": "number"},
                            "currency": {"type": "string", "description": "3-letter code, default USD"},
                            "url": {"type": "string"},
                            "note": {"type": "string"}
                        },
                        "required": ["part", "distributor", "sku"]
                    }
                }
            }), &["records"])
        },
        {
            "name": "seda_library_fetch_model",
            "description": "Fetch EasyEDA/LCSC 3D STEP models (public EasyEDA API) for library parts/footprints and assign them to board footprints as libs/3dmodels/lcsc_<code>.step. Resolves the LCSC code from part sourcing (or explicit lcsc for a single part). Footprints that already have a model are skipped unless force=true; dry_run only reports the plan. Saves the project when assignments change.",
            "inputSchema": schema(json!({
                "project": project,
                "parts": {"type": "array", "items": {"type": "string"}, "description": "Library part ids (default: all board footprints)"},
                "references": {"type": "array", "items": {"type": "string"}, "description": "Footprint references (overrides parts)"},
                "lcsc": {"type": "string", "description": "Explicit LCSC code, e.g. C14663 (single selected part only)"},
                "force": {"type": "boolean", "description": "Re-download and replace existing model assignments"},
                "dry_run": {"type": "boolean", "description": "Plan only, no network or writes"}
            }), &[])
        },
        {
            "name": "seda_library_stock_check",
            "description": "Live LCSC stock/price/MPN check for project parts via the public JLCPCB parts search API. Parts without an LCSC sourcing code are skipped. update=true writes live stock/price to library/sourcing_verified.json via the sourcing verifier (marks entries verified); strict=true reports ok=false when any part is out of stock or its MPN does not match.",
            "inputSchema": schema(json!({
                "project": project,
                "parts": {"type": "array", "items": {"type": "string"}, "description": "Library part ids (default: every part referenced by the project)"},
                "update": {"type": "boolean"},
                "strict": {"type": "boolean"}
            }), &[])
        },
        {
            "name": "seda_schematic_describe",
            "description": "Describe the schematic: symbols, pin world coordinates, wires, labels, netlist, ERC.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_schematic_add_part",
            "description": "Place a library part on the schematic (auto reference if omitted). Returns absolute pin coordinates for wiring.",
            "inputSchema": schema(json!({
                "project": project,
                "part": {"type": "string"},
                "reference": {"type": "string"},
                "value": {"type": "string"},
                "footprint": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "rotation": {"type": "number"}
            }), &["part"])
        },
        {
            "name": "seda_schematic_connect",
            "description": "Draw a wire between two pin coordinates (`REF.PIN`).",
            "inputSchema": schema(json!({"project": project, "from": {"type": "string"}, "to": {"type": "string"}}), &["from", "to"])
        },
        {
            "name": "seda_schematic_wire",
            "description": "Add a wire polyline. Points: \"x,y;x,y;...\".",
            "inputSchema": schema(json!({"project": project, "points": {"type": "string"}}), &["points"])
        },
        {
            "name": "seda_schematic_label",
            "description": "Attach a net label at `at-pin` (REF.PIN) or `at` (x,y). kind: local|global|power.",
            "inputSchema": schema(json!({
                "project": project,
                "name": {"type": "string"},
                "at": {"type": "string"},
                "at_pin": {"type": "string"},
                "kind": {"type": "string", "enum": ["local", "global", "power"]}
            }), &["name"])
        },
        {
            "name": "seda_schematic_add_junction",
            "description": "Add a junction at x,y or REF.PIN.",
            "inputSchema": schema(json!({"project": project, "at": {"type": "string"}}), &["at"])
        },
        {
            "name": "seda_schematic_add_nc",
            "description": "Add a no-connect flag at x,y or REF.PIN.",
            "inputSchema": schema(json!({"project": project, "at": {"type": "string"}}), &["at"])
        },
        {
            "name": "seda_schematic_move",
            "description": "Move/rotate a schematic symbol (reference).",
            "inputSchema": schema(json!({
                "project": project,
                "reference": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "rotation": {"type": "number"}
            }), &["reference"])
        },
        {
            "name": "seda_schematic_set",
            "description": "Update symbol value, footprint variant, DNP or locked state.",
            "inputSchema": schema(json!({
                "project": project,
                "reference": {"type": "string"},
                "value": {"type": "string"},
                "footprint": {"type": "string"},
                "dnp": {"type": "boolean"},
                "locked": {"type": "boolean"}
            }), &["reference"])
        },
        {
            "name": "seda_erc",
            "description": "Run electrical rule checks (unconnected pins, power drive, output conflicts, floating labels, missing footprint/pin-pad mismatch).",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_netlist",
            "description": "Return the extracted schematic netlist.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_bom",
            "description": "Generate a BOM from the schematic and library. Optional out path writes CSV/JSON/Markdown; returns rows and sourcing verification issues.",
            "inputSchema": schema(json!({
                "project": project,
                "format": {"type": "string", "enum": ["json", "csv", "md", "xlsx", "jlc"]},
                "out": {"type": "string", "description": "Output path (for xlsx/jlc defaults to out/bom.xlsx / out/bom_jlc.csv)"},
                "require_verified": {"type": "boolean"}
            }), &[])
        },
        {
            "name": "seda_board_sync",
            "description": "Rebuild board footprint snapshots from the schematic (adds/removes/updates footprints, keeps existing placement).",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_board_describe",
            "description": "Describe the PCB CAD board: layers, outline, footprints/pads/nets, tracks, vias, zones, text.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_board_setup",
            "description": "Set board outline rectangle (`x0,y0,x1,y1`), copper layer count (2/4/6/8) and/or thickness.",
            "inputSchema": schema(json!({
                "project": project,
                "outline": {"type": "string"},
                "layers": {"type": "integer", "enum": [2, 4, 6, 8]},
                "thickness_mm": {"type": "number"}
            }), &[])
        },
        {
            "name": "seda_board_move",
            "description": "Move/rotate/lock a footprint on the PCB layout.",
            "inputSchema": schema(json!({
                "project": project,
                "reference": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "rotation": {"type": "number"},
                "side": {"type": "string", "enum": ["top", "bottom"]},
                "locked": {"type": "boolean"}
            }), &["reference"])
        },
        {
            "name": "seda_board_netclass",
            "description": "Manage netclasses. action 'list' (default) returns project.netclasses; 'set' creates/updates a netclass (name required; optional positive width, clearance, via_diameter, via_drill, max_length_mm, max_skew_mm, impedance_ohm, impedance_tolerance_pct, max_current_a; optional nets array or comma string that replaces the class nets and removes those nets from other classes; saved); 'remove' deletes a non-Default netclass by name (nets fall back to Default).",
            "inputSchema": schema(json!({
                "project": project,
                "action": {"type": "string", "enum": ["list", "set", "remove"], "description": "Default: list"},
                "name": {"type": "string", "description": "Netclass name (for set/remove)"},
                "width": {"type": "number", "description": "Track width (mm, > 0)"},
                "clearance": {"type": "number", "description": "Clearance (mm, > 0)"},
                "via_diameter": {"type": "number"},
                "via_drill": {"type": "number"},
                "max_current_a": {"type": "number", "description": "Maximum continuous track current (A, > 0); DRC checks IPC-2221 at 10 C rise"},
                "nets": {"description": "Array of net names or comma-separated string"}
            }), &[])
        },
        {
            "name": "seda_board_waivers",
            "description": "Manage audited DRC waivers: action 'list' (default) returns project.drc_waivers with counts, 'add' creates/updates a waiver (check name or '*', non-empty item substring 'contains', optional 'reason') and returns its id, 'remove' deletes by 'id'. Waived items still appear in DRC reports under `waived` with waiver id and reason.",
            "inputSchema": schema(json!({
                "project": project,
                "action": {"type": "string", "enum": ["list", "add", "remove"], "description": "Default: list"},
                "id": {"type": "string", "description": "Waiver id for remove"},
                "check": {"type": "string", "description": "DRC check name or '*' for add"},
                "contains": {"type": "string", "description": "Substring of the violation item text for add"},
                "reason": {"type": "string", "description": "Audit reason for add"}
            }), &[])
        },
        {
            "name": "seda_archive_export",
            "description": "Export the editable project sources into a portable stored-ZIP archive: native .seda.json, KiCad mirrors, .seda/skills, project library/ and other project files plus archive.json manifest (SHA-256 per file). Excludes out/, target/, .git/, .seda/history and .seda/ai.json (API keys).",
            "inputSchema": schema(json!({
                "project": project,
                "out": {"type": "string", "description": "Archive output path (default: <project>/out/<name>.seda.zip)"}
            }), &[])
        },
        {
            "name": "seda_archive_import",
            "description": "Import a sEDA project archive (stored ZIP created by seda_archive_export / `seda archive export`) into a new or empty directory, verify archive.json SHA-256 hashes, reject unsafe paths, and regenerate KiCad mirrors and out/ artifacts.",
            "inputSchema": schema(json!({
                "file": {"type": "string", "description": "Archive .zip path"},
                "dir": {"type": "string", "description": "New or empty target project directory"}
            }), &["file", "dir"])
        },
        {
            "name": "seda_kicad_import",
            "description": "Import a KiCad .kicad_pcb (+ optional/sibling .kicad_pro) as a new board-only sEDA project directory: copper stackup, outline/cutouts, footprints/pads (explicit fallback nets), tracks/arcs, vias, zone outlines, silkscreen text, netclasses/patterns and design rules. Refuses to overwrite the source board; existing project in dir requires force.",
            "inputSchema": schema(json!({
                "pcb": {"type": "string", "description": "Source KiCad .kicad_pcb path"},
                "dir": {"type": "string", "description": "New target project directory"},
                "name": {"type": "string", "description": "Project name (default: PCB file stem)"},
                "pro": {"type": "string", "description": "Optional .kicad_pro path (default: sibling of PCB)"},
                "sch": {"type": "string", "description": "Optional flat .kicad_sch to merge into the same project (board+schematic import)"},
                "force": {"type": "boolean", "description": "Replace an existing sEDA project in dir"}
            }), &["pcb", "dir"])
        },
        {
            "name": "seda_kicad_import_sch",
            "description": "Import a flat single-sheet KiCad .kicad_sch as a new schematic-only sEDA project: lib_symbols as project library overlay (library/kicad_imported_<name>.json), rotated/mirrored instances, wires, labels, junctions, no-connects, text, power labels and PWR_FLAG drivers, placeholder footprints, then save and report netlist count and ERC summary.",
            "inputSchema": schema(json!({
                "sch": {"type": "string", "description": "Source KiCad .kicad_sch path (flat single sheet)"},
                "dir": {"type": "string", "description": "New target project directory"},
                "name": {"type": "string", "description": "Project name (default: schematic file stem)"},
                "force": {"type": "boolean", "description": "Replace an existing sEDA project in dir"}
            }), &["sch", "dir"])
        },
        {
            "name": "seda_undo",
            "description": "Undo the most recent content-changing save for the project: restore the previous native project snapshot, push the current state to the redo stack, regenerate KiCad mirrors/outputs, and return {ok, action:'undo', save, history:{undo,redo}}.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_redo",
            "description": "Redo the most recently undone project change: restore the redo snapshot, push the current state to the undo stack, regenerate KiCad mirrors/outputs, and return {ok, action:'redo', save, history:{undo,redo}}.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_apply_actions",
            "description": "Apply an explicit list of 1..20 edit actions and save the project. Intended for user/agent-confirmed application of AI edit proposals (seda_ai_ask proposals[].actions) or automation. Action types (33): move_footprint, update_footprint, set_model, add_footprint, remove_footprint, update_symbol, add_part, add_wire, add_label, add_junction, add_nc, add_track, add_via, remove_track, remove_via, add_zone, remove_wire, remove_label, update_label, remove_junction, remove_nc, remove_symbol, remove_zone, move_footprints, set_outline, set_layers, set_netclass, remove_netclass, update_rules, add_board_text, update_routing, add_waiver, remove_waiver (same shapes as the AI seda_propose_edit tool).",
            "inputSchema": schema(json!({
                "project": project,
                "actions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 20,
                    "items": {
                        "type": "object",
                        "properties": {"type": {"type": "string"}},
                        "required": ["type"]
                    }
                }
            }), &["actions"])
        },
        {
            "name": "seda_board_stats",
            "description": "Board statistics and design-quality metrics: outline/net area, layer stack, copper totals and per-layer track length, component/pad counts, courtyard utilization, per-net track length/segments/vias/zones/layers, and native DRC summary (ok/errors/waived/failed checks).",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_board_rules",
            "description": "Show or update native DRC design rules (min track width, min clearance, via diameter/drill, hole clearance, copper-to-edge clearance, min annular ring, hole-to-board-edge, solder_mask_web, via_smd_clearance, silk_pad_clearance, allow_via_in_pad). Omit all rule values to read the current rules; provided values must be finite and >= 0 and are saved.",
            "inputSchema": schema(json!({
                "project": project,
                "min_track_width": {"type": "number"},
                "min_clearance": {"type": "number"},
                "min_via_diameter": {"type": "number"},
                "min_via_drill": {"type": "number"},
                "hole_clearance": {"type": "number"},
                "copper_edge_clearance": {"type": "number"},
                "min_annular_ring": {"type": "number"},
                "hole_to_board_edge": {"type": "number"},
                "solder_mask_web": {"type": "number"},
                "via_smd_clearance": {"type": "number"},
                "silk_pad_clearance": {"type": "number"},
                "allow_via_in_pad": {"type": "boolean", "description": "Accept via-in-pad drill holes (filled/capped via process)"}
            }), &[])
        },
        {
            "name": "seda_board_set",
            "description": "Update a board footprint's value and/or MPN. A new value is mirrored to the matching schematic symbol so BOM/ERC stay consistent.",
            "inputSchema": schema(json!({
                "project": project,
                "reference": {"type": "string"},
                "value": {"type": "string"},
                "mpn": {"type": "string"}
            }), &["reference"])
        },
        {
            "name": "seda_board_set_model",
            "description": "Assign or clear a footprint's external 3D model path and local offset/rotation/scale (STEP/STL/OBJ; model paths may use ${KIPRJMOD}/${KICAD*_3DMODEL_DIR}). Validates finite transforms and positive scale; clear resets model and transforms.",
            "inputSchema": schema(json!({
                "project": project,
                "reference": {"type": "string"},
                "model": {"type": "string"},
                "offset": {"description": "Footprint-local model offset [x,y,z] or \"x,y,z\" (mm)"},
                "rotation": {"description": "Footprint-local model rotation [x,y,z] or \"x,y,z\" (degrees)"},
                "scale": {"description": "Model scale [x,y,z] or \"x,y,z\" (positive)"},
                "clear": {"type": "boolean"}
            }), &["reference"])
        },
        {
            "name": "seda_model_check",
            "description": "Report 3D model coverage for board footprints: total/resolved/missing_file/no_model/board_only counts and a problems list (missing_file/no_model) with reference, package and model path.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_board_remove_footprint",
            "description": "Remove a footprint from the board by reference. Locked footprints must be unlocked first; schematic symbols are kept (board sync can re-add the footprint).",
            "inputSchema": schema(json!({
                "project": project,
                "reference": {"type": "string"}
            }), &["reference"])
        },
        {
            "name": "seda_board_add_footprint",
            "description": "Add a board-only library footprint without a schematic symbol (e.g. MountingHole_3.2mm NPTH).",
            "inputSchema": schema(json!({
                "project": project,
                "part": {"type": "string"},
                "reference": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "rotation": {"type": "number"},
                "side": {"type": "string", "enum": ["top", "bottom"]},
                "locked": {"type": "boolean"}
            }), &["part", "x", "y"])
        },
        {
            "name": "seda_board_add_track",
            "description": "Add a manual track/polyline on a copper layer. Points: \"x,y;x,y;...\".",
            "inputSchema": schema(json!({
                "project": project,
                "net": {"type": "string"},
                "layer": {"type": "string"},
                "width": {"type": "number"},
                "points": {"type": "string"}
            }), &["net", "layer", "points"])
        },
        {
            "name": "seda_board_add_via",
            "description": "Add a through via at x,y.",
            "inputSchema": schema(json!({
                "project": project,
                "net": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "diameter": {"type": "number"},
                "drill": {"type": "number"}
            }), &["net", "x", "y"])
        },
        {
            "name": "seda_board_add_zone",
            "description": "Add a copper zone/keepout polygon (points \"x,y;x,y;...\", layers comma list e.g. \"F.Cu,B.Cu\").",
            "inputSchema": schema(json!({
                "project": project,
                "net": {"type": "string"},
                "layers": {"type": "string"},
                "polygon": {"type": "string"},
                "keepout": {"type": "boolean"},
                "clearance_mm": {"type": "number"}
            }), &["net", "layers", "polygon"])
        },
        {
            "name": "seda_board_add_text",
            "description": "Add a board/silkscreen text item.",
            "inputSchema": schema(json!({
                "project": project,
                "text": {"type": "string"},
                "x": {"type": "number"},
                "y": {"type": "number"},
                "layer": {"type": "string"},
                "size_mm": {"type": "number"}
            }), &["text", "x", "y"])
        },
        {
            "name": "seda_board_remove_track",
            "description": "Remove a track by id.",
            "inputSchema": schema(json!({"project": project, "id": {"type": "string"}}), &["id"])
        },
        {
            "name": "seda_board_remove_via",
            "description": "Remove a via by id.",
            "inputSchema": schema(json!({"project": project, "id": {"type": "string"}}), &["id"])
        },
        {
            "name": "seda_board_check",
            "description": "Run native cross-platform PCB DRC (outline, courtyard, clearance, width, via size, keepout, hole clearance, connectivity, board edge).",
            "inputSchema": schema(json!({"project": project, "strict": {"type": "boolean"}}), &[])
        },
        {
            "name": "seda_render",
            "description": "Render/export drawings, images, placement and 3D: pcb (SVG), schematic (SVG), pcb_2d (top-view PNG), pcb_3d (isometric 3D PNG), schematic_pdf (A4 landscape PDF), placement_pdf (A4 landscape component placement drawing + coordinate table PDF), pos_csv (pick-and-place/CPL CSV; format detailed|jlc, smd_only), step (AP214 3D board assembly STEP with closed B-rep solids for the board substrate and component bodies).",
            "inputSchema": schema(json!({
                "project": project,
                "target": {"type": "string", "enum": ["pcb", "schematic", "pcb_2d", "pcb_3d", "schematic_pdf", "placement_pdf", "pos_csv", "step"]},
                "out": {"type": "string"},
                "width": {"type": "integer", "description": "PNG width for pcb_2d/pcb_3d (default 1200)"},
                "height": {"type": "integer", "description": "PNG height for pcb_2d/pcb_3d (default 900)"},
                "engine": {"type": "string", "enum": ["native", "kicad", "auto"], "description": "pcb_3d render engine (default native)"},
                "yaw": {"type": "number", "description": "pcb_3d native camera yaw in degrees (default 35.52; implies native for auto)"},
                "pitch": {"type": "number", "description": "pcb_3d native camera pitch in degrees (default 52.71, clamped +-83)"},
                "format": {"type": "string", "enum": ["detailed", "jlc"], "description": "POS CSV format for pos_csv target (default detailed)"},
                "smd_only": {"type": "boolean", "description": "POS CSV: only footprints with SMD pads"},
                "board_only": {"type": "boolean", "description": "STEP: only the board substrate (skip components)"},
                "fuse_shapes": {"type": "boolean", "description": "STEP: fuse overlapping component sub-parts with CSG boolean union"},
                "timestamp": {"type": "string", "description": "STEP: fixed header timestamp (e.g. 2026-01-02T03:04:05); default current UTC"},
                "copper": {"type": "boolean", "description": "STEP: export outer-layer copper (pads, tracks, via barrels) as a Copper product"},
                "silkscreen": {"type": "boolean", "description": "STEP: export silkscreen references and board texts as a Silkscreen surface product"},
                "drill_holes": {"type": "boolean", "description": "STEP: cut pad/via drill holes (16-gon) through the board substrate"}
            }), &[])
        },
        {
            "name": "seda_step_import",
            "description": "Tessellate a STEP file (ISO-10303-21; planar PLANE faces and CYLINDRICAL_SURFACE walls with LINE/CIRCLE edges) into a triangle mesh; returns solids/faces/triangles/bbox/warnings and optionally writes ASCII STL or OBJ via out (project not required).",
            "inputSchema": schema(json!({
                "file": {"type": "string", "description": "STEP file path"},
                "out": {"type": "string", "description": "Optional .stl (ASCII STL) or .obj output path"}
            }), &["file"])
        },
        {
            "name": "seda_skill_list",
            "description": "List built-in design skills, project skill index and applied skills.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_skill_show",
            "description": "Show a built-in or project design skill pack.",
            "inputSchema": schema(json!({"project": project, "id": {"type": "string"}}), &["id"])
        },
        {
            "name": "seda_skill_apply",
            "description": "Apply a built-in or project design skill by id (records hash and enables its checks/PCB constraints).",
            "inputSchema": schema(json!({"project": project, "id": {"type": "string"}}), &["id"])
        },
        {
            "name": "seda_skill_add",
            "description": "Add and enable a skill pack JSON file into the project.",
            "inputSchema": schema(json!({"project": project, "file": {"type": "string"}}), &["file"])
        },
        {
            "name": "seda_skill_check",
            "description": "Evaluate enabled design skills against the project (required parts, nets, BOM rules).",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_route",
            "description": "Route via sEDA-Routing: exports a clean work .kicad_pcb, runs `seda-routing plan` (or optimize), imports placement/route plans into the native board, saves and reports native DRC. Never modifies files outside the project.",
            "inputSchema": schema(json!({
                "project": project,
                "mode": {"type": "string", "enum": ["route", "optimize", "place", "joint", "incremental"], "description": "route = sEDA-Routing plan routing stage only (keep placement); optimize = multi-strategy routing (add place:true for a placement step first); place = plan --stage all; joint = placement candidates + routing + refinement; incremental = re-route nets/footprint nets"},
                "optimize": {"type": "boolean"},
                "place": {"type": "boolean"},
                "seed": {"type": "integer"},
                "grid": {"type": "number"},
                "grids": {"type": "string", "description": "Comma list of grids swept by seda-routing optimize"},
                "seeds": {"type": "string", "description": "Additional seeds tried by seda-routing optimize, e.g. \"2,3\""},
                "passes": {"type": "integer"},
                "attempts": {"type": "integer"},
                "via_cost": {"type": "number"},
                "via_costs": {"type": "string"},
                "soft_penalty": {"type": "number"},
                "neck_down_all": {"type": "boolean", "description": "Apply the neck-down width to every net from the start"},
                "fine_retry": {"type": "boolean", "description": "Retry still-unrouted nets on a half-size grid around kept copper"},
                "skip_zone_nets": {"type": "boolean", "description": "Leave nets with copper zones to the pour"},
                "no_skip_existing": {"type": "boolean", "description": "Re-route nets that already have tracks/vias"},
                "grid_offset_cells": {"type": "string", "description": "Grid lattice offset in grid-cell fractions, e.g. \"0.5,0\""},
                "direction_penalty": {"type": "number", "description": "Extra cost for moves perpendicular to a layer's preferred direction"},
                "pth_transitions": {"type": "boolean", "description": "Allow free layer changes inside own through-hole pads (experimental)"},
                "include_nets": {"type": "string", "description": "Comma-separated nets/globs to (re-)route; other copper is preserved"},
                "exclude_nets": {"type": "string", "description": "Comma-separated nets/globs to exclude from routing"},
                "net_weights": {"type": "array", "items": {"type": "string"}},
                "neck_down_width": {"type": "number"},
                "auto_neck_down": {"type": "boolean"},
                "auto_neck_down_all": {"type": "boolean", "description": "Retry remaining unrouted nets with a full-board global neck-down width cap"},
                "microvias": {"type": "boolean", "description": "Allow adjacent-layer microvia transitions (laser microvias)"},
                "microvia_diameter": {"type": "number"},
                "microvia_drill": {"type": "number"},
                "via_pairs": {"type": "string", "description": "Additional blind/buried via layer pairs, comma-separated LAYER:LAYER"},
                "soft_pad_escape": {"type": "boolean"},
                "no_stitch_vias": {"type": "boolean"},
                "no_avoid_plane_voids": {"type": "boolean"},
                "objective": {"type": "string", "enum": ["completion", "width", "vias"]},
                "neck_caps": {"type": "string"},
                "routing_bin": {"type": "string", "description": "Optional explicit path to the seda-routing executable"},
                "spcb": {"type": "string", "description": "Legacy alias for routing_bin"},
                "drc": {"type": "boolean"},
                "joint": {"type": "boolean", "description": "Joint placement+routing: score routed placement candidates and refine movable footprints via incremental rerouting"},
                "place_candidates": {"type": "integer", "description": "Placement candidates evaluated by joint mode (default 2)"},
                "refine": {"type": "integer", "description": "Max incremental reroute evaluations for joint refinement (default 6; 0 disables)"},
                "place_iterations": {"type": "integer", "description": "sEDA-Routing placement iterations per joint candidate"},
                "incremental": {"type": "boolean", "description": "Incremental routing: reroute only nets/footprint nets, preserving other copper"},
                "nets": {"type": "string", "description": "Comma-separated nets for incremental routing"},
                "footprint": {"type": "string", "description": "Footprint reference whose routed nets should be incrementally rerouted"}
            }), &[])
        },
        {
            "name": "seda_schematic_blocks",
            "description": "Organize the schematic into functional blocks (Power, Controller, Interface, Sensors, Indicators, Connectors, Other): action=auto classifies symbols by library metadata, tags, reference prefix and netlist, preserves user-defined custom blocks (unless reset=true), frames them and (unless layout=false) arranges symbols with their pin labels, wire vertices and nearby free texts into a tidy block layout (netlist verified, falls back to framing when wires make the move unsafe); action=add/remove/clear manage manual blocks. Blocks are drawn in SVG/PDF/Web and written to .kicad_sch.",
            "inputSchema": schema(json!({
                "project": project,
                "action": {"type": "string", "enum": ["auto", "add", "remove", "clear"], "description": "Default auto"},
                "layout": {"type": "boolean", "description": "auto: arrange symbols into the block layout (default true)"},
                "reset": {"type": "boolean", "description": "auto: discard existing custom blocks and rebuild automatically"},
                "name": {"type": "string", "description": "Block name for add/remove"},
                "refs": {"type": "array", "items": {"type": "string"}, "description": "Symbol references for add"},
                "color": {"type": "string", "description": "Optional #rrggbb accent color for add"}
            }), &[])
        },
        {
            "name": "seda_firmware_describe",
            "description": "Describe the board firmware/behavior logic design: signal map (logical name -> MCU pin/net), behaviors, validation findings, target MCU pin map and controller candidates detected in the schematic.",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_firmware_set",
            "description": "Replace the project's firmware/behavior logic document (target MCU reference, language arduino|c|micropython, name, signals [{name,pin,net,direction,active_low,initial,comment}], behaviors [{name,when,actions,comment}], custom_code) and validate it against the schematic.",
            "inputSchema": schema(json!({
                "project": project,
                "firmware": {"type": "object", "description": "Firmware document; may also be passed as top-level fields"},
                "target": {"type": "string"},
                "language": {"type": "string", "enum": ["arduino", "c", "micropython"]},
                "name": {"type": "string"},
                "signals": {"type": "array", "items": {"type": "object"}},
                "behaviors": {"type": "array", "items": {"type": "object"}},
                "custom_code": {"type": "string"}
            }), &[])
        },
        {
            "name": "seda_firmware_validate",
            "description": "Validate firmware signals against the target MCU pins/nets in the schematic and check behavior conditions/actions (optionally validating a supplied firmware document without saving).",
            "inputSchema": schema(json!({"project": project, "firmware": {"type": "object"}}), &[])
        },
        {
            "name": "seda_firmware_generate",
            "description": "Generate firmware skeleton (Arduino .ino / C .c / MicroPython .py) plus pinmap.md into <project>/firmware (or out), translating signals and behaviors into code. Validation errors abort generation.",
            "inputSchema": schema(json!({"project": project, "out": {"type": "string"}, "firmware": {"type": "object"}}), &[])
        },
        {
            "name": "seda_firmware_simulate",
            "description": "Simulate firmware behaviors deterministically per tick: inputs map input signal names to level arrays [0,1,...] (optional steps); returns per-step inputs/outputs/fired behaviors.",
            "inputSchema": schema(json!({
                "project": project,
                "steps": {"type": "integer"},
                "inputs": {"type": "object", "description": "Map of input signal name -> array of 0/1 levels"},
                "firmware": {"type": "object"}
            }), &[])
        },
        {
            "name": "seda_export_gerber",
            "description": "Export native Gerber (RS-274X) copper/mask/paste/silk/outline layers and Excellon drills. Copper zones are filled by scanline approximation (solid connection, no thermal relief).",
            "inputSchema": schema(json!({
                "project": project,
                "out_dir": {"type": "string"},
                "zone_step_mm": {"type": "number", "description": "Copper zone scanline fill step in mm (default 0.25, range 0.05..2.0)"}
            }), &[])
        },
        {
            "name": "seda_package",
            "description": "Build a complete manufacturing package: Gerbers/Excellon, BOM (csv/xlsx/jlc), CPL (detailed/jlc SMT), A4 landscape schematic/placement PDFs, 2D/3D PNG images and manifest.json with SHA-256 checksums.",
            "inputSchema": schema(json!({
                "project": project,
                "out_dir": {"type": "string", "description": "Package output directory (default: <project>/out/package)"},
                "zone_step_mm": {"type": "number", "description": "Copper zone scanline fill step in mm (default 0.25)"}
            }), &[])
        },
        {
            "name": "seda_ai_status",
            "description": "Show the redacted built-in AI assistant configuration for the project (endpoint, model, whether an API key is set; never returns the key).",
            "inputSchema": schema(json!({"project": project}), &[])
        },
        {
            "name": "seda_ai_setup",
            "description": "Configure the built-in AI assistant (OpenAI-compatible chat completions endpoint) in <project>/.seda/ai.json. Env vars SEDA_AI_BASE_URL / SEDA_AI_MODEL / SEDA_AI_API_KEY override file settings at request time. Returns the redacted summary.",
            "inputSchema": schema(json!({
                "project": project,
                "base_url": {"type": "string", "description": "OpenAI-compatible base URL, e.g. https://api.openai.com/v1"},
                "model": {"type": "string"},
                "path": {"type": "string", "description": "Chat completions path (default /chat/completions)"},
                "api_key": {"type": "string", "description": "API key (stored locally in .seda/ai.json; prefer SEDA_AI_API_KEY when possible)"},
                "clear_api_key": {"type": "boolean"},
                "temperature": {"type": "number", "description": "0.0..2.0 (default 0.2)"},
                "max_tokens": {"type": "integer"},
                "timeout_secs": {"type": "integer", "description": "1..3600 (default 120)"},
                "system_prompt": {"type": "string", "description": "Extra project-level system instructions"},
                "clear_system_prompt": {"type": "boolean"},
                "reset": {"type": "boolean", "description": "Reset all file settings before applying"}
            }), &[])
        },
        {
            "name": "seda_ai_ask",
            "description": "Ask the configured AI model about the project. Sends compiled project context (layers, footprints, nets, ERC, native DRC, BOM) as the system prompt plus the user messages. Advisory only: the model cannot modify files.",
            "inputSchema": schema(json!({
                "project": project,
                "prompt": {"type": "string", "description": "One-shot user prompt (ignored when messages is given)"},
                "messages": {
                    "type": "array",
                    "description": "Chat history [{role: user|assistant, content: string}] (last 30 kept)",
                    "items": {
                        "type": "object",
                        "properties": {"role": {"type": "string", "enum": ["user", "assistant"]}, "content": {"type": "string"}},
                        "required": ["role", "content"]
                    }
                }
            }), &[])
        },
        {
            "name": "seda_ai_models",
            "description": "List model ids exposed by the configured OpenAI-compatible endpoint (GET <base>/models, or derived from <base>/chat/completions).",
            "inputSchema": schema(json!({"project": project}), &[])
        }
    ])
}

fn str_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(|v| v.as_str()).map(|s| s.to_string())
}
fn str_list_arg(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}
fn num_arg(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(|v| v.as_f64())
}
fn int_arg(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| v.as_i64())
}
fn bool_arg(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}
fn vec3_arg(args: &Value, key: &str) -> Result<Option<[f64; 3]>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() == 3 => {
            let mut out = [0.0f64; 3];
            for (i, v) in a.iter().enumerate() {
                let n = v.as_f64().ok_or_else(|| format!("{key} must contain numbers"))?;
                if !n.is_finite() {
                    return Err(format!("{key} must be finite"));
                }
                out[i] = n;
            }
            Ok(Some(out))
        }
        Some(Value::String(text)) => {
            let vals: Vec<f64> = text
                .split(',')
                .map(|s| s.trim().parse::<f64>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| format!("{key} must be three comma-separated numbers"))?;
            if vals.len() != 3 || vals.iter().any(|v| !v.is_finite()) {
                return Err(format!("{key} must be three finite numbers (x,y,z)"));
            }
            Ok(Some([vals[0], vals[1], vals[2]]))
        }
        Some(_) => Err(format!("{key} must be an array [x,y,z] or 'x,y,z'")),
    }
}
fn project_path(args: &Value) -> PathBuf {
    PathBuf::from(str_arg(args, "project").unwrap_or_else(|| ".".into()))
}
fn open(args: &Value) -> Result<(ProjectCtx, Library), String> {
    let ctx = load_project(&project_path(args))?;
    let lib = load_library(&ctx)?;
    Ok((ctx, lib))
}
fn ok_result(value: Value) -> Value {
    json!({
        "content": [{"type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())}],
        "isError": false,
        "structuredContent": {"ok": true, "output": value}
    })
}
fn err_result(msg: &str) -> Value {
    json!({
        "content": [{"type": "text", "text": format!("error: {msg}")}],
        "isError": true,
        "structuredContent": {"ok": false, "error": msg}
    })
}
fn finish(ctx: &mut ProjectCtx, mut value: Value, save: bool) -> Result<Value, String> {
    if save {
        let rep = save_project(ctx)?;
        if let Some(obj) = value.as_object_mut() {
            obj.insert("saved".into(), json!(rep.revision));
            obj.insert("files".into(), json!(rep.files));
        }
    }
    Ok(value)
}

fn run_current_cli(args: &[String]) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let out = Command::new(exe)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run seda: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let parsed: Option<Value> = serde_json::from_str(&stdout).ok();
    let code = out.status.code().unwrap_or(1);
    match parsed {
        Some(v) => Ok(json!({"exit_code": code, "output": v, "stderr": if stderr.is_empty() { Value::Null } else { json!(stderr) }})),
        None => Err(format!("seda exited {code}: {stderr} {stdout}")),
    }
}

fn call_tool(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "seda_project_new" => {
            let dir = PathBuf::from(str_arg(args, "dir").ok_or("missing dir")?);
            let name = str_arg(args, "name").unwrap_or_else(|| {
                dir.file_name().and_then(|s| s.to_str()).unwrap_or("project").to_string()
            });
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    if e.path().file_name().and_then(|n| n.to_str()).map(|n| n.ends_with(".seda.json")).unwrap_or(false) {
                        return Err(format!("project already exists in {}", dir.display()));
                    }
                }
            }
            let mut project = Project::new(&name);
            project.board.set_copper_count(int_arg(args, "layers").unwrap_or(2) as usize)?;
            set_outline_rect(
                &mut project,
                0.0,
                0.0,
                num_arg(args, "width").unwrap_or(60.0),
                num_arg(args, "height").unwrap_or(40.0),
            )?;
            let stem = safe_stem(&name);
            let native = dir.join(format!("{stem}.seda.json"));
            let mut ctx = ProjectCtx { dir, native_path: native, project };
            let report = save_project(&mut ctx)?;
            Ok(ok_result(json!({"ok": true, "dir": ctx.dir, "name": ctx.project.name, "save": report})))
        }
        "seda_project_info" => {
            let ctx = load_project(&project_path(args))?;
            let lib = load_library(&ctx)?;
            let netlist = extract_netlist(&ctx.project, &lib);
            let erc = run_erc(&ctx.project, &lib);
            let bom = build_bom(&ctx.project, &lib, &BomOptions::default());
            Ok(ok_result(json!({
                "name": ctx.project.name,
                "revision": ctx.project.revision,
                "dir": ctx.dir,
                "native_file": ctx.native_path,
                "board": seda_cad::board_summary(&ctx.project),
                "schematic": {"symbols": ctx.project.schematic.symbols.len(), "nets": netlist.nets.len()},
                "erc": {"ok": erc.ok, "errors": erc.errors, "warnings": erc.warnings},
                "bom": {"rows": bom.rows.len(), "issues": bom.issues.len()},
                "applied_skills": ctx.project.applied_skills,
            })))
        }
        "seda_save" => {
            let (mut ctx, _) = open(args)?;
            let rep = save_project(&mut ctx)?;
            Ok(ok_result(json!(rep)))
        }
        "seda_library_search" => {
            let ctx_opt = load_project(&project_path(args)).ok();
            let lib = match &ctx_opt {
                Some(ctx) => Library::load_for_project(&ctx.dir, &ctx.project)?,
                None => Library::builtin(),
            };
            let q = str_arg(args, "query").unwrap_or_default();
            let parts: Vec<Value> = lib.search(&q).into_iter().map(seda_library::part_summary).collect();
            Ok(ok_result(json!({"query": q, "count": parts.len(), "parts": parts})))
        }
        "seda_library_get" => {
            let ctx_opt = load_project(&project_path(args)).ok();
            let lib = match &ctx_opt {
                Some(ctx) => Library::load_for_project(&ctx.dir, &ctx.project)?,
                None => Library::builtin(),
            };
            let id = str_arg(args, "id").ok_or("missing id")?;
            let part = lib.get(&id).ok_or_else(|| format!("part '{id}' not found"))?;
            let issues = seda_library::lint_part(part);
            Ok(ok_result(json!({"origin": lib.origin.get(&id), "part": part, "lint": issues})))
        }
        "seda_library_verify" => {
            let ctx = load_project(&project_path(args))?;
            let records_val = args.get("records").ok_or("missing records")?.clone();
            let records: Vec<crate::sourcing::SupplierRecord> = serde_json::from_value(records_val)
                .map_err(|e| format!("invalid sourcing records: {e}"))?;
            let value = crate::sourcing::verify_records(&ctx.dir, &ctx.project, &records)?;
            Ok(ok_result(value))
        }
        "seda_library_fetch_model" => {
            let (mut ctx, lib) = open(args)?;
            let opts = crate::online::FetchModelOptions {
                parts: str_list_arg(args, "parts"),
                references: str_list_arg(args, "references"),
                lcsc: str_arg(args, "lcsc"),
                force: bool_arg(args, "force").unwrap_or(false),
                dry_run: bool_arg(args, "dry_run").unwrap_or(false),
            };
            let (mut report, changed) = crate::online::fetch_easyeda_models(
                &mut ctx.project,
                &lib,
                &ctx.dir,
                &opts,
            )?;
            if changed && !opts.dry_run {
                let save = save_project(&mut ctx)?;
                if let Some(obj) = report.as_object_mut() {
                    obj.insert("saved".into(), json!(save.revision));
                }
            }
            Ok(ok_result(report))
        }
        "seda_library_stock_check" => {
            let (ctx, lib) = open(args)?;
            let opts = crate::online::StockCheckOptions {
                parts: str_list_arg(args, "parts"),
                update: bool_arg(args, "update").unwrap_or(false),
                strict: bool_arg(args, "strict").unwrap_or(false),
            };
            let report = crate::online::stock_check(&ctx.project, &lib, &ctx.dir, &opts)?;
            Ok(ok_result(report))
        }
        "seda_schematic_describe" => {
            let (ctx, lib) = open(args)?;
            Ok(ok_result(ops::schematic_describe(&ctx.project, &lib)))
        }
        "seda_schematic_add_part" => {
            let (mut ctx, lib) = open(args)?;
            let part = str_arg(args, "part").ok_or("missing part")?;
            let res = ops::add_part(
                &mut ctx.project,
                &lib,
                &part,
                str_arg(args, "reference"),
                str_arg(args, "value"),
                str_arg(args, "footprint"),
                num_arg(args, "x"),
                num_arg(args, "y"),
                num_arg(args, "rotation").unwrap_or(0.0),
            )?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_connect" => {
            let (mut ctx, lib) = open(args)?;
            let from = str_arg(args, "from").ok_or("missing from")?;
            let to = str_arg(args, "to").ok_or("missing to")?;
            let res = ops::connect_pins(&mut ctx.project, &lib, &from, &to)?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_wire" => {
            let (mut ctx, _) = open(args)?;
            let pts = ops::parse_points(&str_arg(args, "points").ok_or("missing points")?)?;
            let res = ops::add_wire(&mut ctx.project, pts)?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_label" => {
            let (mut ctx, lib) = open(args)?;
            let name = str_arg(args, "name").ok_or("missing name")?;
            let spec = str_arg(args, "at_pin")
                .or_else(|| str_arg(args, "at"))
                .ok_or("provide at_pin or at")?;
            let at = ops::parse_at(&spec, &ctx.project, &lib)?;
            let kind = ops::parse_label_kind(&str_arg(args, "kind").unwrap_or_else(|| "local".into()))?;
            let res = ops::add_label(&mut ctx.project, &name, at, kind)?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_add_junction" => {
            let (mut ctx, lib) = open(args)?;
            let at = ops::parse_at(&str_arg(args, "at").ok_or("missing at")?, &ctx.project, &lib)?;
            let res = ops::add_junction(&mut ctx.project, at)?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_add_nc" => {
            let (mut ctx, lib) = open(args)?;
            let at = ops::parse_at(&str_arg(args, "at").ok_or("missing at")?, &ctx.project, &lib)?;
            let res = ops::add_no_connect(&mut ctx.project, at)?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_move" => {
            let (mut ctx, _) = open(args)?;
            let reference = str_arg(args, "reference").ok_or("missing reference")?;
            let res = ops::move_symbol(
                &mut ctx.project,
                &reference,
                num_arg(args, "x"),
                num_arg(args, "y"),
                num_arg(args, "rotation"),
            )?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_schematic_set" => {
            let (mut ctx, lib) = open(args)?;
            let reference = str_arg(args, "reference").ok_or("missing reference")?;
            let res = ops::set_symbol_field(
                &mut ctx.project,
                &lib,
                &reference,
                str_arg(args, "value"),
                str_arg(args, "footprint"),
                bool_arg(args, "dnp"),
                bool_arg(args, "locked"),
            )?;
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_erc" => {
            let (ctx, lib) = open(args)?;
            let report = run_erc(&ctx.project, &lib);
            Ok(ok_result(serde_json::to_value(report).map_err(|e| e.to_string())?))
        }
        "seda_netlist" => {
            let (ctx, lib) = open(args)?;
            Ok(ok_result(serde_json::to_value(extract_netlist(&ctx.project, &lib)).map_err(|e| e.to_string())?))
        }
        "seda_bom" => {
            let (ctx, lib) = open(args)?;
            let opts = BomOptions { require_verified: bool_arg(args, "require_verified").unwrap_or(false) };
            let report = build_bom(&ctx.project, &lib, &opts);
            let requested_format = str_arg(args, "format").map(|s| s.to_lowercase());
            let out_arg = str_arg(args, "out").map(PathBuf::from);
            let fmt = match (&requested_format, &out_arg) {
                (Some(f), _) => f.clone(),
                (None, Some(p)) => p
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("json")
                    .to_lowercase(),
                (None, None) => "json".into(),
            };
            let mut out_path = out_arg;
            if fmt == "xlsx" {
                let path = out_path
                    .clone()
                    .unwrap_or_else(|| ctx.dir.join("out").join("bom.xlsx"));
                let bytes = bom_to_xlsx(&report)?;
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&path, &bytes)
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                out_path = Some(path);
            } else if fmt == "jlc" {
                let path = out_path
                    .clone()
                    .unwrap_or_else(|| ctx.dir.join("out").join("bom_jlc.csv"));
                let text = bom_to_jlc_csv(&report);
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                std::fs::write(&path, text.as_bytes())
                    .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                out_path = Some(path);
            } else if let Some(path) = &out_path {
                let text = match fmt.as_str() {
                    "csv" => bom_to_csv(&report),
                    "md" | "markdown" => seda_bom::bom_to_markdown(&report),
                    _ => serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?,
                };
                seda_core::write_text_atomic(path, &text)?;
            }
            Ok(ok_result(json!({"report": report, "out": out_path, "format": fmt})))
        }
        "seda_board_sync" => {
            let (mut ctx, lib) = open(args)?;
            let rep = sync_board(&mut ctx.project, &lib);
            let save = save_project(&mut ctx)?;
            Ok(ok_result(json!({"sync": rep, "saved": save.revision, "files": save.files})))
        }
        "seda_board_describe" => {
            let (ctx, lib) = open(args)?;
            Ok(ok_result(ops::board_describe(&ctx.project, &lib)))
        }
        "seda_board_setup" => {
            let (mut ctx, _) = open(args)?;
            if let Some(spec) = str_arg(args, "outline") {
                let vals: Vec<f64> = spec.split(',').map(|s| s.trim().parse::<f64>()).collect::<Result<Vec<_>, _>>().map_err(|_| "outline expects x0,y0,x1,y1")?;
                if vals.len() != 4 {
                    return Err("outline expects x0,y0,x1,y1".into());
                }
                set_outline_rect(&mut ctx.project, vals[0], vals[1], vals[2], vals[3])?;
            }
            if let Some(n) = int_arg(args, "layers") {
                set_copper_layers(&mut ctx.project, n as usize)?;
            }
            if let Some(t) = num_arg(args, "thickness_mm") {
                ctx.project.board.thickness_mm = t;
            }
            let res = json!({"ok": true, "layers": ctx.project.board.copper_count(), "outline": ctx.project.board.outline});
            Ok(ok_result(finish(&mut ctx, res, true)?))
        }
        "seda_board_move" => {
            let (mut ctx, _) = open(args)?;
            let reference = str_arg(args, "reference").ok_or("missing reference")?;
            let side = match str_arg(args, "side").as_deref() {
                Some(s) if s.eq_ignore_ascii_case("bottom") => Some(seda_core::Side::Bottom),
                Some(s) if s.eq_ignore_ascii_case("top") => Some(seda_core::Side::Top),
                Some(other) => return Err(format!("unknown side '{other}'")),
                None => None,
            };
            move_footprint(
                &mut ctx.project,
                &reference,
                num_arg(args, "x"),
                num_arg(args, "y"),
                num_arg(args, "rotation"),
                side,
                bool_arg(args, "locked"),
            )?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "reference": reference}), true)?))
        }
        "seda_archive_export" => {
            let ctx = load_project(&project_path(args))?;
            let out = match str_arg(args, "out") {
                Some(p) => PathBuf::from(p),
                None => crate::archive::default_archive_path(&ctx.dir)?,
            };
            let value = crate::archive::export_archive(&ctx.dir, &out)?;
            Ok(ok_result(value))
        }
        "seda_archive_import" => {
            let file = str_arg(args, "file").ok_or("missing file")?;
            let dir = str_arg(args, "dir").ok_or("missing dir")?;
            let value = crate::archive::import_archive(Path::new(&file), Path::new(&dir))?;
            Ok(ok_result(value))
        }
        "seda_kicad_import" => {
            let pcb = str_arg(args, "pcb").ok_or("missing pcb")?;
            let dir = str_arg(args, "dir").ok_or("missing dir")?;
            let name = str_arg(args, "name").map(|s| s.to_string());
            let pro = str_arg(args, "pro").map(PathBuf::from);
            let sch = str_arg(args, "sch").map(PathBuf::from);
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            let value = crate::kicad_import::import_pcb(
                Path::new(&pcb),
                Path::new(&dir),
                name,
                pro.as_deref(),
                sch.as_deref(),
                force,
            )?;
            Ok(ok_result(value))
        }
        "seda_kicad_import_sch" => {
            let sch = str_arg(args, "sch").ok_or("missing sch")?;
            let dir = str_arg(args, "dir").ok_or("missing dir")?;
            let name = str_arg(args, "name").map(|s| s.to_string());
            let force = args.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
            let value = crate::kicad_import::import_sch(Path::new(&sch), Path::new(&dir), name, force)?;
            Ok(ok_result(value))
        }
        "seda_undo" | "seda_redo" => {
            let ctx = load_project(&project_path(args))?;
            let value = if name == "seda_undo" {
                crate::project::undo_project(&ctx)?
            } else {
                crate::project::redo_project(&ctx)?
            };
            Ok(ok_result(value))
        }
        "seda_apply_actions" => {
            let (mut ctx, lib) = open(args)?;
            let actions = args
                .get("actions")
                .and_then(|v| v.as_array())
                .ok_or("missing actions array")?;
            let results = crate::actions::apply_edit_actions(&mut ctx.project, &lib, actions)?;
            let value = json!({"ok": true, "applied": results.len(), "results": results});
            Ok(ok_result(finish(&mut ctx, value, true)?))
        }
        "seda_board_stats" => {
            let (ctx, lib) = open(args)?;
            Ok(ok_result(json!({
                "ok": true,
                "stats": board_stats(&ctx.project, &lib),
            })))
        }
        "seda_board_netclass" => {
            let (mut ctx, _) = open(args)?;
            let action = str_arg(args, "action")
                .unwrap_or_else(|| "list".into())
                .to_lowercase();
            match action.as_str() {
                "list" => Ok(ok_result(json!({
                    "ok": true,
                    "netclasses": ctx.project.netclasses,
                }))),
                "set" => {
                    let value = crate::netclass::set_netclass_from_value(&mut ctx.project, args)?;
                    Ok(ok_result(finish(&mut ctx, value, true)?))
                }
                "remove" => {
                    let name = str_arg(args, "name").ok_or("missing name")?;
                    let value = crate::netclass::remove_netclass(&mut ctx.project, &name)?;
                    Ok(ok_result(finish(&mut ctx, value, true)?))
                }
                other => Err(format!(
                    "unknown netclass action '{other}' (list, set, remove)"
                )),
            }
        }
        "seda_board_waivers" => {
            let (mut ctx, _) = open(args)?;
            let action = str_arg(args, "action")
                .unwrap_or_else(|| "list".into())
                .to_lowercase();
            match action.as_str() {
                "list" => Ok(ok_result(json!({
                    "ok": true,
                    "count": ctx.project.drc_waivers.len(),
                    "waivers": ctx.project.drc_waivers,
                }))),
                "add" => {
                    let check = str_arg(args, "check").ok_or("missing check")?.trim().to_string();
                    let contains = str_arg(args, "contains")
                        .ok_or("missing contains")?
                        .trim()
                        .to_string();
                    if check.is_empty() || contains.is_empty() {
                        return Err("check and contains must not be empty".into());
                    }
                    let reason = str_arg(args, "reason").unwrap_or_default();
                    let id = format!(
                        "w-{}",
                        &seda_core::sha256_hex_str(&format!("{check}|{contains}|{reason}"))[..8]
                    );
                    if let Some(existing) = ctx.project.drc_waivers.iter_mut().find(|w| w.id == id) {
                        existing.check = check.clone();
                        existing.contains = contains.clone();
                        existing.reason = reason.clone();
                    } else {
                        ctx.project.drc_waivers.push(seda_core::DrcWaiver {
                            id: id.clone(),
                            check,
                            contains,
                            reason,
                        });
                    }
                    let value = json!({
                        "ok": true,
                        "id": id,
                        "waivers": ctx.project.drc_waivers,
                    });
                    Ok(ok_result(finish(&mut ctx, value, true)?))
                }
                "remove" => {
                    let id = str_arg(args, "id").ok_or("missing id")?;
                    let before = ctx.project.drc_waivers.len();
                    ctx.project.drc_waivers.retain(|w| w.id != id);
                    if ctx.project.drc_waivers.len() == before {
                        return Err(format!("DRC waiver '{id}' not found"));
                    }
                    let value = json!({
                        "ok": true,
                        "removed": id,
                        "waivers": ctx.project.drc_waivers,
                    });
                    Ok(ok_result(finish(&mut ctx, value, true)?))
                }
                other => Err(format!(
                    "unknown waiver action '{other}' (list, add, remove)"
                )),
            }
        }
        "seda_board_rules" => {
            let (mut ctx, _) = open(args)?;
            let mut rules = ctx.project.design_rules.clone();
            let mut changed = false;
            let fields: [(&str, &mut f64); 11] = [
                ("min_track_width", &mut rules.min_track_width),
                ("min_clearance", &mut rules.min_clearance),
                ("min_via_diameter", &mut rules.min_via_diameter),
                ("min_via_drill", &mut rules.min_via_drill),
                ("hole_clearance", &mut rules.hole_clearance),
                ("copper_edge_clearance", &mut rules.copper_edge_clearance),
                ("min_annular_ring", &mut rules.min_annular_ring),
                ("hole_to_board_edge", &mut rules.hole_to_board_edge),
                ("solder_mask_web", &mut rules.solder_mask_web_mm),
                ("via_smd_clearance", &mut rules.via_smd_clearance_mm),
                ("silk_pad_clearance", &mut rules.silk_pad_clearance_mm),
            ];
            for (key, slot) in fields {
                if let Some(v) = num_arg(args, key) {
                    if !v.is_finite() || v < 0.0 {
                        return Err(format!("{key} must be a finite non-negative number"));
                    }
                    *slot = v;
                    changed = true;
                }
            }
            if let Some(v) = bool_arg(args, "allow_via_in_pad") {
                if rules.allow_via_in_pad != v {
                    rules.allow_via_in_pad = v;
                    changed = true;
                }
            }
            if changed {
                ctx.project.design_rules = rules;
                let value = json!({"ok": true, "design_rules": ctx.project.design_rules});
                Ok(ok_result(finish(&mut ctx, value, true)?))
            } else {
                Ok(ok_result(json!({"ok": true, "design_rules": rules})))
            }
        }
        "seda_board_set" => {
            let (mut ctx, _) = open(args)?;
            let reference = str_arg(args, "reference").ok_or("missing reference")?;
            let value = str_arg(args, "value");
            let mpn = str_arg(args, "mpn");
            if value.is_none() && mpn.is_none() {
                return Err("seda_board_set requires value and/or mpn".into());
            }
            set_footprint_fields(&mut ctx.project, &reference, value.as_deref(), mpn.as_deref())?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "reference": reference}), true)?))
        }
        "seda_board_set_model" => {
            let (mut ctx, _) = open(args)?;
            let reference = str_arg(args, "reference").ok_or("missing reference")?;
            let clear = bool_arg(args, "clear").unwrap_or(false);
            let model = str_arg(args, "model");
            let offset = vec3_arg(args, "offset")?;
            let rotation = vec3_arg(args, "rotation")?;
            let scale = vec3_arg(args, "scale")?;
            if clear && (model.is_some() || offset.is_some() || rotation.is_some() || scale.is_some()) {
                return Err("clear cannot be combined with model/offset/rotation/scale".into());
            }
            if !clear && model.is_none() && offset.is_none() && rotation.is_none() && scale.is_none() {
                return Err("seda_board_set_model requires model, offset, rotation, scale or clear".into());
            }
            set_footprint_model(
                &mut ctx.project,
                &reference,
                model.as_deref(),
                offset,
                rotation,
                scale,
                clear,
            )?;
            let fp = ctx
                .project
                .board
                .footprints
                .iter()
                .find(|f| f.reference == reference)
                .ok_or("reference not found")?;
            let scale_out = fp
                .model_scale_xyz
                .map(|s| vec![s[0], s[1], s[2]])
                .or_else(|| fp.model_scale.map(|s| vec![s, s, s]))
                .unwrap_or_else(|| vec![1.0, 1.0, 1.0]);
            let value = json!({
                "ok": true,
                "reference": reference,
                "model": fp.model,
                "offset": fp.model_offset,
                "rotation": fp.model_rotation,
                "scale": scale_out,
            });
            Ok(ok_result(finish(&mut ctx, value, true)?))
        }
        "seda_model_check" => {
            let (ctx, lib) = open(args)?;
            let report = crate::model_check_report(&ctx.project, &lib, ctx.dir.as_path());
            Ok(ok_result(report))
        }
        "seda_board_remove_footprint" => {
            let (mut ctx, _) = open(args)?;
            let reference = str_arg(args, "reference").ok_or("missing reference")?;
            remove_footprint(&mut ctx.project, &reference)?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "removed": reference}), true)?))
        }
        "seda_board_add_footprint" => {
            let (mut ctx, lib) = open(args)?;
            let part = str_arg(args, "part").ok_or("missing part")?;
            let x = num_arg(args, "x").ok_or("missing x")?;
            let y = num_arg(args, "y").ok_or("missing y")?;
            let side = match str_arg(args, "side").as_deref() {
                Some(s) if s.eq_ignore_ascii_case("bottom") => Some(seda_core::Side::Bottom),
                Some(s) if s.eq_ignore_ascii_case("top") => Some(seda_core::Side::Top),
                Some(other) => return Err(format!("unknown side '{other}'")),
                None => None,
            };
            let reference = add_board_footprint(
                &mut ctx.project,
                &lib,
                &part,
                str_arg(args, "reference").as_deref(),
                x,
                y,
                num_arg(args, "rotation").unwrap_or(0.0),
                side,
                bool_arg(args, "locked").unwrap_or(false),
            )?;
            Ok(ok_result(finish(
                &mut ctx,
                json!({"ok": true, "reference": reference, "part_id": part, "board_only": true}),
                true,
            )?))
        }
        "seda_board_add_track" => {
            let (mut ctx, _) = open(args)?;
            let net = str_arg(args, "net").ok_or("missing net")?;
            let layer = str_arg(args, "layer").ok_or("missing layer")?;
            let pts = ops::parse_points(&str_arg(args, "points").ok_or("missing points")?)?;
            let id = add_track(&mut ctx.project, &net, &layer, num_arg(args, "width"), pts)?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "id": id, "net": net, "layer": layer}), true)?))
        }
        "seda_board_add_via" => {
            let (mut ctx, _) = open(args)?;
            let net = str_arg(args, "net").ok_or("missing net")?;
            let x = num_arg(args, "x").ok_or("missing x")?;
            let y = num_arg(args, "y").ok_or("missing y")?;
            let id = add_via(&mut ctx.project, &net, x, y, num_arg(args, "diameter"), num_arg(args, "drill"))?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "id": id}), true)?))
        }
        "seda_board_add_zone" => {
            let (mut ctx, _) = open(args)?;
            let net = str_arg(args, "net").ok_or("missing net")?;
            let layers_raw = str_arg(args, "layers").ok_or("missing layers")?;
            let layers: Vec<String> = layers_raw
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let poly = ops::parse_points(&str_arg(args, "polygon").ok_or("missing polygon")?)?;
            let id = add_zone(
                &mut ctx.project,
                &net,
                layers,
                bool_arg(args, "keepout").unwrap_or(false),
                num_arg(args, "clearance_mm"),
                poly,
            )?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "id": id}), true)?))
        }
        "seda_board_add_text" => {
            let (mut ctx, _) = open(args)?;
            let text = str_arg(args, "text").ok_or("missing text")?;
            let x = num_arg(args, "x").ok_or("missing x")?;
            let y = num_arg(args, "y").ok_or("missing y")?;
            let id = add_board_text(
                &mut ctx.project,
                &text,
                x,
                y,
                str_arg(args, "layer").as_deref(),
                num_arg(args, "size_mm"),
            )?;
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "id": id}), true)?))
        }
        "seda_board_remove_track" => {
            let (mut ctx, _) = open(args)?;
            let id = str_arg(args, "id").ok_or("missing id")?;
            if !remove_track(&mut ctx.project, &id) {
                return Err(format!("track '{id}' not found"));
            }
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "removed": id}), true)?))
        }
        "seda_board_remove_via" => {
            let (mut ctx, _) = open(args)?;
            let id = str_arg(args, "id").ok_or("missing id")?;
            if !remove_via(&mut ctx.project, &id) {
                return Err(format!("via '{id}' not found"));
            }
            Ok(ok_result(finish(&mut ctx, json!({"ok": true, "removed": id}), true)?))
        }
        "seda_board_check" => {
            let (ctx, lib) = open(args)?;
            let report = run_drc(&ctx.project, &lib);
            Ok(ok_result(serde_json::to_value(report).map_err(|e| e.to_string())?))
        }
        "seda_render" => {
            let (ctx, lib) = open(args)?;
            let target = str_arg(args, "target").unwrap_or_else(|| "pcb".into());
            let ext = match target.as_str() {
                "schematic_pdf" | "placement_pdf" => "pdf",
                "pcb_2d" | "pcb_3d" => "png",
                "pos_csv" => "csv",
                "step" => "step",
                _ => "svg",
            };
            let out = str_arg(args, "out")
                .map(PathBuf::from)
                .unwrap_or_else(|| ctx.dir.join("out").join(format!("{target}.{ext}")));
            if let Some(parent) = out.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let bytes: Vec<u8> = match target.as_str() {
                "pcb" => render_board_svg(&ctx.project, &lib).into_bytes(),
                "schematic" => render_schematic_svg(&ctx.project, &lib).into_bytes(),
                "pcb_2d" => board_png_2d(
                    &ctx.project,
                    &lib,
                    int_arg(args, "width").unwrap_or(1200) as u32,
                    int_arg(args, "height").unwrap_or(900) as u32,
                )?,
                "pcb_3d" => {
                    let width = int_arg(args, "width").unwrap_or(1200) as u32;
                    let height = int_arg(args, "height").unwrap_or(900) as u32;
                    let engine = str_arg(args, "engine").unwrap_or_else(|| "native".into());
                    let default_yaw = 0.62_f32.to_degrees();
                    let default_pitch = 0.92_f32.to_degrees();
                    let yaw_deg = num_arg(args, "yaw");
                    let pitch_deg = num_arg(args, "pitch");
                    for (name, val) in [("yaw", yaw_deg), ("pitch", pitch_deg)] {
                        if let Some(v) = val {
                            if !v.is_finite() {
                                return Err(format!("invalid {name}: must be a finite angle in degrees"));
                            }
                        }
                    }
                    if yaw_deg.is_some() || pitch_deg.is_some() {
                        let yaw = (yaw_deg.unwrap_or(default_yaw as f64) as f32).to_radians();
                        let pitch = (pitch_deg.unwrap_or(default_pitch as f64) as f32).to_radians();
                        let (bytes, _used) = crate::render3d::render_board_image_view(
                            &ctx.project,
                            &lib,
                            ctx.dir.as_path(),
                            width,
                            height,
                            &engine,
                            Some((yaw, pitch)),
                        )?;
                        bytes
                    } else if engine.eq_ignore_ascii_case("native") || engine.is_empty() {
                        board_png_3d_with_base_view(
                            &ctx.project,
                            &lib,
                            Some(ctx.dir.as_path()),
                            width,
                            height,
                            0.62,
                            0.92,
                        )?
                    } else {
                        let (bytes, _used) = crate::render3d::render_board_image_view(
                            &ctx.project,
                            &lib,
                            ctx.dir.as_path(),
                            width,
                            height,
                            &engine,
                            None,
                        )?;
                        bytes
                    }
                }
                "schematic_pdf" => schematic_pdf(&ctx.project, &lib)?,
                "placement_pdf" => placement_pdf(&ctx.project, &lib)?,
                "pos_csv" => {
                    let jlc = matches!(
                        str_arg(args, "format").unwrap_or_else(|| "detailed".into()).to_lowercase().as_str(),
                        "jlc" | "jlcpcb"
                    );
                    let smd_only = bool_arg(args, "smd_only").unwrap_or(false);
                    pos_to_csv(&ctx.project, &lib, jlc, smd_only).into_bytes()
                }
                "step" => {
                    let opts = StepOptions {
                        board_only: bool_arg(args, "board_only").unwrap_or(false),
                        fuse_shapes: bool_arg(args, "fuse_shapes").unwrap_or(false),
                        timestamp: str_arg(args, "timestamp"),
                        include_copper: bool_arg(args, "copper").unwrap_or(false),
                        include_silkscreen: bool_arg(args, "silkscreen").unwrap_or(false),
                        drill_holes: bool_arg(args, "drill_holes").unwrap_or(false),
                    };
                    board_step_with_options(&ctx.project, &lib, Some(ctx.dir.as_path()), &opts)
                        .step
                        .into_bytes()
                }
                other => {
                    return Err(format!(
                        "unknown render target '{other}' (pcb, schematic, pcb_2d, pcb_3d, schematic_pdf, placement_pdf, pos_csv, step)"
                    ))
                }
            };
            std::fs::write(&out, &bytes).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
            Ok(ok_result(json!({"ok": true, "target": target, "out": out, "bytes": bytes.len()})))
        }
        "seda_step_import" => {
            let file = str_arg(args, "file").ok_or("seda_step_import requires file")?;
            let mesh = load_step_mesh(Path::new(&file))?;
            let stem = Path::new(&file)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("step_mesh");
            let mut mesh_out: Option<Value> = None;
            if let Some(out) = str_arg(args, "out") {
                let out_path = PathBuf::from(&out);
                if let Some(parent) = out_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let ext = out_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let (format, bytes) = if ext == "obj" {
                    ("obj", mesh_to_obj(&mesh.triangles).into_bytes())
                } else {
                    ("stl", mesh_to_ascii_stl(&mesh.triangles, stem).into_bytes())
                };
                std::fs::write(&out_path, &bytes)
                    .map_err(|e| format!("cannot write {}: {e}", out_path.display()))?;
                mesh_out = Some(json!({"out": out_path, "format": format, "bytes": bytes.len()}));
            }
            Ok(ok_result(json!({
                "ok": true,
                "file": file,
                "solids": mesh.solids,
                "faces": mesh.faces,
                "cylinders": mesh.cylinders,
                "cones": mesh.cones,
                "skipped_faces": mesh.skipped_faces,
                "triangles": mesh.triangles.len(),
                "names": mesh.names,
                "bbox": mesh.bbox.map(|b| b.to_vec()),
                "warnings": mesh.warnings,
                "mesh": mesh_out,
            })))
        }
        "seda_skill_list" => {
            let (ctx, _) = open(args)?;
            let idx = load_index(&ctx.dir)?;
            let builtin: Vec<Value> = builtin_skills()
                .iter()
                .map(|s| json!({"id": s.id, "version": s.version, "name": s.name, "description": s.description, "tags": s.tags, "pcb": s.pcb}))
                .collect();
            Ok(ok_result(json!({"builtin": builtin, "index": idx, "applied_skills": ctx.project.applied_skills})))
        }
        "seda_skill_show" => {
            let (ctx, _) = open(args)?;
            let id = str_arg(args, "id").ok_or("missing id")?;
            let skill = load_skill_file(&ctx.dir, &format!("{id}.json")).or_else(|_| {
                builtin_skills().into_iter().find(|s| s.id == id).ok_or_else(|| format!("skill '{id}' not found"))
            })?;
            Ok(ok_result(serde_json::to_value(skill).map_err(|e| e.to_string())?))
        }
        "seda_skill_apply" => {
            let (mut ctx, _) = open(args)?;
            let id = str_arg(args, "id").ok_or("missing id")?;
            let skill = apply_skill(&ctx.dir, &mut ctx.project, &id)?;
            let rep = save_project(&mut ctx)?;
            Ok(ok_result(json!({"ok": true, "skill": skill.id, "version": skill.version, "saved": rep.revision, "applied_skills": ctx.project.applied_skills})))
        }
        "seda_skill_add" => {
            let (mut ctx, _) = open(args)?;
            let file = PathBuf::from(str_arg(args, "file").ok_or("missing file")?);
            let skill = add_skill_file(&ctx.dir, &mut ctx.project, &file)?;
            let rep = save_project(&mut ctx)?;
            Ok(ok_result(json!({"ok": true, "skill": skill.id, "version": skill.version, "saved": rep.revision})))
        }
        "seda_skill_check" => {
            let (ctx, lib) = open(args)?;
            let (skills, warnings) = load_enabled_skills(&ctx.dir, &ctx.project)?;
            let report = check_skills(&ctx.project, &lib, &skills);
            Ok(ok_result(json!({"report": report, "load_warnings": warnings, "merged_pcb": format!("{:?}", merged_pcb(&skills))})))
        }
        "seda_route" => {
            let p = project_path(args);
            let mut cli: Vec<String> = vec!["--project".into(), p.to_string_lossy().to_string(), "route".into()];
            let mode = str_arg(args, "mode");
            let mut add_opt = bool_arg(args, "optimize").unwrap_or(false);
            let mut add_place = bool_arg(args, "place").unwrap_or(false);
            let mut add_joint = bool_arg(args, "joint").unwrap_or(false);
            let mut add_inc = bool_arg(args, "incremental").unwrap_or(false);
            match mode.as_deref() {
                None | Some("route") | Some("plan") => {}
                Some("optimize") => { add_opt = true; }
                Some("place") => { add_place = true; add_opt = false; }
                Some("joint") => { add_joint = true; add_opt = false; }
                Some("incremental") => { add_inc = true; add_opt = false; }
                Some(other) => return Err(format!("unknown route mode '{other}' (route, optimize, place, joint, incremental)")),
            }
            if add_opt { cli.push("--optimize".into()); }
            if add_place { cli.push("--place".into()); }
            if add_joint { cli.push("--joint".into()); }
            if add_inc { cli.push("--incremental".into()); }
            if let Some(v) = int_arg(args, "seed") { cli.extend(["--seed".into(), v.to_string()]); }
            if let Some(v) = num_arg(args, "grid") { cli.extend(["--grid".into(), v.to_string()]); }
            if let Some(v) = str_arg(args, "grids") { cli.extend(["--grids".into(), v]); }
            if let Some(v) = str_arg(args, "seeds") { cli.extend(["--seeds".into(), v]); }
            if let Some(v) = num_arg(args, "soft_penalty") { cli.extend(["--soft-penalty".into(), v.to_string()]); }
            if bool_arg(args, "neck_down_all").unwrap_or(false) { cli.push("--neck-down-all".into()); }
            if bool_arg(args, "fine_retry").unwrap_or(false) { cli.push("--fine-retry".into()); }
            if bool_arg(args, "skip_zone_nets").unwrap_or(false) { cli.push("--skip-zone-nets".into()); }
            if bool_arg(args, "no_skip_existing").unwrap_or(false) { cli.push("--no-skip-existing".into()); }
            if let Some(v) = str_arg(args, "grid_offset_cells") { cli.extend(["--grid-offset-cells".into(), v]); }
            if let Some(v) = num_arg(args, "direction_penalty") { cli.extend(["--direction-penalty".into(), v.to_string()]); }
            if bool_arg(args, "pth_transitions").unwrap_or(false) { cli.push("--pth-transitions".into()); }
            if let Some(v) = str_arg(args, "include_nets") { cli.extend(["--include-nets".into(), v]); }
            if let Some(v) = str_arg(args, "exclude_nets") { cli.extend(["--exclude-nets".into(), v]); }
            if let Some(v) = int_arg(args, "passes") { cli.extend(["--passes".into(), v.to_string()]); }
            if let Some(v) = int_arg(args, "attempts") { cli.extend(["--attempts".into(), v.to_string()]); }
            if let Some(v) = num_arg(args, "via_cost") { cli.extend(["--via-cost".into(), v.to_string()]); }
            if let Some(v) = str_arg(args, "via_costs") { cli.extend(["--via-costs".into(), v]); }
            if let Some(arr) = args.get("net_weights").and_then(|v| v.as_array()) {
                for w in arr.iter().filter_map(|v| v.as_str()) {
                    cli.extend(["--net-weight".into(), w.to_string()]);
                }
            }
            if let Some(v) = num_arg(args, "neck_down_width") { cli.extend(["--neck-down-width".into(), v.to_string()]); }
            if bool_arg(args, "auto_neck_down").unwrap_or(false) { cli.push("--auto-neck-down".into()); }
            if bool_arg(args, "auto_neck_down_all").unwrap_or(false) { cli.push("--auto-neck-down-all".into()); }
            if bool_arg(args, "microvias").unwrap_or(false) { cli.push("--microvias".into()); }
            if let Some(v) = num_arg(args, "microvia_diameter") { cli.extend(["--microvia-diameter".into(), v.to_string()]); }
            if let Some(v) = num_arg(args, "microvia_drill") { cli.extend(["--microvia-drill".into(), v.to_string()]); }
            if let Some(v) = str_arg(args, "via_pairs") { cli.extend(["--via-pairs".into(), v]); }
            if bool_arg(args, "soft_pad_escape").unwrap_or(false) { cli.push("--soft-pad-escape".into()); }
            if bool_arg(args, "no_stitch_vias").unwrap_or(false) { cli.push("--no-stitch-vias".into()); }
            if bool_arg(args, "no_avoid_plane_voids").unwrap_or(false) { cli.push("--no-avoid-plane-voids".into()); }
            if let Some(v) = str_arg(args, "objective") { cli.extend(["--objective".into(), v]); }
            if let Some(v) = str_arg(args, "neck_caps") { cli.extend(["--neck-caps".into(), v]); }
            if let Some(v) = str_arg(args, "routing_bin").or_else(|| str_arg(args, "spcb")) { cli.extend(["--routing-bin".into(), v]); }
            if bool_arg(args, "drc").unwrap_or(false) { cli.push("--drc".into()); }
            if let Some(v) = int_arg(args, "place_candidates") { cli.extend(["--place-candidates".into(), v.to_string()]); }
            if let Some(v) = int_arg(args, "refine") { cli.extend(["--refine".into(), v.to_string()]); }
            if let Some(v) = int_arg(args, "place_iterations") { cli.extend(["--place-iterations".into(), v.to_string()]); }
            if let Some(v) = str_arg(args, "nets") { cli.extend(["--nets".into(), v]); }
            if let Some(v) = str_arg(args, "footprint") { cli.extend(["--footprint".into(), v]); }
            let res = run_current_cli(&cli)?;
            let is_error = res.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(1) != 0;
            Ok(json!({
                "content": [{"type": "text", "text": serde_json::to_string_pretty(&res).unwrap_or_default()}],
                "isError": is_error,
                "structuredContent": {"ok": !is_error, "exit_code": res.get("exit_code"), "output": res.get("output")}
            }))
        }
        "seda_package" => {
            let p = project_path(args);
            let mut cli: Vec<String> = vec![
                "--project".into(),
                p.to_string_lossy().to_string(),
                "package".into(),
            ];
            if let Some(out) = str_arg(args, "out_dir") {
                cli.extend(["--out".into(), out]);
            }
            if let Some(zs) = num_arg(args, "zone_step_mm") {
                cli.extend(["--zone-step".into(), zs.to_string()]);
            }
            let res = run_current_cli(&cli)?;
            let is_error = res.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(1) != 0;
            Ok(json!({
                "content": [{"type": "text", "text": serde_json::to_string_pretty(&res).unwrap_or_default()}],
                "isError": is_error,
                "structuredContent": {"ok": !is_error, "exit_code": res.get("exit_code"), "output": res.get("output")}
            }))
        }
        "seda_schematic_blocks" => {
            let (mut ctx, lib) = open(args)?;
            let action = str_arg(args, "action").unwrap_or_else(|| "auto".to_string()).to_ascii_lowercase();
            let mut res = match action.as_str() {
                "auto" => {
                    let layout = bool_arg(args, "layout").unwrap_or(true);
                    let reset = bool_arg(args, "reset").unwrap_or(false);
                    seda_schematic::blocks::auto_blocks_with(&mut ctx.project, &lib, layout, reset)
                }
                "add" => {
                    let name = str_arg(args, "name").ok_or("missing name")?;
                    let refs: Vec<String> = match args.get("refs") {
                        Some(Value::Array(arr)) => arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect(),
                        Some(Value::String(s)) => s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        _ => Vec::new(),
                    };
                    seda_schematic::blocks::add_block(&mut ctx.project, &lib, &name, &refs, str_arg(args, "color").as_deref())?
                }
                "remove" => {
                    let name = str_arg(args, "name").ok_or("missing name")?;
                    seda_schematic::blocks::remove_block(&mut ctx.project, &name)?
                }
                "clear" => seda_schematic::blocks::clear_blocks(&mut ctx.project),
                other => return Err(format!("unknown action '{other}' (auto, add, remove, clear)")),
            };
            let save = save_project(&mut ctx)?;
            if let Some(o) = res.as_object_mut() {
                o.insert("save".into(), json!(save));
            }
            Ok(ok_result(res))
        }
        "seda_firmware_describe" => {
            let (ctx, lib) = open(args)?;
            Ok(ok_result(crate::firmware::describe(&ctx.project, &lib)))
        }
        "seda_firmware_set" => {
            let (mut ctx, lib) = open(args)?;
            let doc_val = args.get("firmware").unwrap_or(args);
            let doc = crate::firmware::doc_from_json(doc_val)?;
            ctx.project.firmware = doc;
            let validation = crate::firmware::validate_doc(&ctx.project, &lib);
            let save = save_project(&mut ctx)?;
            Ok(ok_result(json!({
                "ok": true,
                "firmware": ctx.project.firmware,
                "validation": validation.to_json(),
                "save": save,
            })))
        }
        "seda_firmware_validate" => {
            let (ctx, lib) = open(args)?;
            let doc = match args.get("firmware") {
                Some(v) if !v.is_null() => crate::firmware::doc_from_json(v)?,
                _ => ctx.project.firmware.clone(),
            };
            let mut project = ctx.project.clone();
            project.firmware = doc;
            let validation = crate::firmware::validate_doc(&project, &lib);
            Ok(ok_result(json!({"validation": validation.to_json()})))
        }
        "seda_firmware_generate" => {
            let (ctx, lib) = open(args)?;
            let doc = match args.get("firmware") {
                Some(v) if !v.is_null() => crate::firmware::doc_from_json(v)?,
                _ => ctx.project.firmware.clone(),
            };
            let out_dir = match str_arg(args, "out") {
                Some(o) => {
                    let p = PathBuf::from(o);
                    if p.is_absolute() { p } else { ctx.dir.join(p) }
                }
                None => ctx.dir.join("firmware"),
            };
            let report = crate::firmware::generate(&ctx.project, &lib, &doc, &out_dir)?;
            Ok(ok_result(report))
        }
        "seda_firmware_simulate" => {
            let (ctx, _lib) = open(args)?;
            let doc = match args.get("firmware") {
                Some(v) if !v.is_null() => crate::firmware::doc_from_json(v)?,
                _ => ctx.project.firmware.clone(),
            };
            let steps = int_arg(args, "steps").map(|v| v.max(1) as usize);
            let inputs = match args.get("inputs") {
                Some(v) if !v.is_null() => crate::firmware::inputs_from_json(v)?,
                _ => std::collections::BTreeMap::new(),
            };
            let report = crate::firmware::simulate(&doc, steps, &inputs)?;
            Ok(ok_result(report))
        }
        "seda_export_gerber" => {
            let (ctx, lib) = open(args)?;
            let out = str_arg(args, "out_dir").map(PathBuf::from).unwrap_or_else(|| ctx.dir.join("out").join("gerbers"));
            let opts = GerberOptions {
                zone_step_mm: num_arg(args, "zone_step_mm").unwrap_or(0.25),
            };
            let report = export_gerber_with_options(&ctx.project, &lib, &out, &opts)?;
            Ok(ok_result(serde_json::to_value(report).map_err(|e| e.to_string())?))
        }
        "seda_ai_status" => {
            let ctx = load_project(&project_path(args))?;
            Ok(ok_result(ai::config_summary(&ctx.dir)))
        }
        "seda_ai_setup" => {
            let ctx = load_project(&project_path(args))?;
            let mut patch = serde_json::Map::new();
            for key in ["base_url", "model", "path", "api_key", "system_prompt"] {
                if let Some(v) = str_arg(args, key) {
                    patch.insert(key.into(), json!(v));
                }
            }
            if let Some(v) = num_arg(args, "temperature") {
                patch.insert("temperature".into(), json!(v));
            }
            if let Some(v) = int_arg(args, "max_tokens") {
                patch.insert("max_tokens".into(), json!(v));
            }
            if let Some(v) = int_arg(args, "timeout_secs") {
                patch.insert("timeout_secs".into(), json!(v));
            }
            for key in ["clear_api_key", "clear_system_prompt", "reset"] {
                if bool_arg(args, key).unwrap_or(false) {
                    patch.insert(key.into(), json!(true));
                }
            }
            let summary = ai::save_config(&ctx.dir, &Value::Object(patch))?;
            Ok(ok_result(summary))
        }
        "seda_ai_ask" => {
            let (ctx, lib) = open(args)?;
            let messages = match args.get("messages") {
                Some(v) if !v.is_null() => v.clone(),
                _ => {
                    let prompt = str_arg(args, "prompt").ok_or("missing prompt (or messages)")?;
                    json!([{"role": "user", "content": prompt}])
                }
            };
            let value = ai::ask(&ctx.dir, &ctx.project, &lib, &messages)?;
            Ok(ok_result(value))
        }
        "seda_ai_models" => {
            let ctx = load_project(&project_path(args))?;
            let value = ai::list_models(&ctx.dir)?;
            Ok(ok_result(value))
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn handle_request(method: &str, req: &Value) -> Result<Value, (i64, String)> {
    match method {
        "initialize" => {
            let version = req
                .pointer("/params/protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2024-11-05");
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "seda", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "sEDA is an AI-first electronic design tool: schematic capture + ERC, BOM, PCB CAD, design skills, KiCad-compatible and native project save, Gerber/Excellon export, sEDA-Routing routing, manufacturing packages and a built-in AI assistant (seda_ai_status/seda_ai_setup/seda_ai_ask, also in the Web UI). Native .seda.json is the source of truth; .kicad_pcb/.kicad_sch are mirrors. Use seda_project_info -> seda_library_search -> schematic/board tools -> seda_erc -> seda_bom -> seda_board_sync -> seda_route -> seda_board_check -> seda_export_gerber -> seda_package."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = req.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("");
            let args = req.pointer("/params/arguments").cloned().unwrap_or_else(|| json!({}));
            match call_tool(name, &args) {
                Ok(v) => Ok(v),
                Err(e) => Ok(err_result(&e)),
            }
        }
        other => Err((-32601, format!("method not found: {other}"))),
    }
}

/// Run the MCP stdio server loop until stdin closes.
pub fn cmd_mcp() -> i32 {
    let stdin = io::stdin();
    let mut stdout = io::stdout();
    eprintln!("seda mcp server ready (stdio)");
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                let resp = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("parse error: {e}")}});
                let _ = writeln!(stdout, "{resp}");
                let _ = stdout.flush();
                continue;
            }
        };
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let id = req.get("id").cloned();
        if id.is_none() {
            // notification (e.g. notifications/initialized)
            continue;
        }
        let resp = match handle_request(method, &req) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        };
        let _ = writeln!(stdout, "{resp}");
        let _ = stdout.flush();
    }
    0
}
