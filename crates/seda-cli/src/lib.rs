//! `seda` CLI: AI-first schematic, BOM, PCB CAD, sEDA-Routing routing bridge,
//! native Gerber export, embedded Web editor and MCP server.
#![recursion_limit = "512"]

mod actions;
mod ai;
mod archive;
mod firmware;
mod incremental;
mod joint;
mod kicad_import;
mod mcp;
mod netclass;
mod online;
mod ops;
mod progress;
pub mod project;
mod render3d;
mod route_opts;
mod route_req;
pub mod serve;
mod sourcing;
mod update;

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::{Args, Parser, Subcommand};
use serde_json::{json, Value};
use seda_bom::{bom_to_csv, bom_to_jlc_csv, bom_to_markdown, build_bom, BomOptions};
use seda_cad::{
    add_board_footprint, add_board_text, add_track, add_via, add_zone, board_stats,
    board_summary, import_routing_plans, move_footprint, remove_footprint, render_board_svg,
    run_drc, set_copper_layers, set_footprint_fields, set_footprint_model, set_outline_rect,
    sync_board,
};
use seda_core::{PartDef, Project};
use seda_export::{
    board_png_2d, board_png_3d_with_base, board_step_with_options, bom_to_xlsx, deflated_zip,
    load_step_mesh, mesh_to_ascii_stl, mesh_to_obj, placement_pdf, pos_to_csv, schematic_pdf,
    StepOptions,
};
use seda_gerber::{export_gerber_with_options, GerberOptions};
use seda_kicad::{write_kicad_pcb, write_kicad_pro};
use seda_library::Library;
use seda_schematic::{extract_netlist, placed_pins, render_schematic_svg, run_erc};
use seda_skills::{
    add_skill_file, apply_skill, builtin_skills, check_skills, disable_skill, load_enabled_skills,
    load_index, load_skill_file, merged_pcb, remove_skill,
};

use project::{
    load_library, load_project, safe_stem, save_if_enabled, save_project, ProjectCtx, SaveReport,
};

#[derive(Parser)]
#[command(
    name = "seda",
    version,
    about = "sEDA: AI-first schematic, BOM, PCB CAD editor with KiCad-compatible output, Gerber export and sEDA-Routing routing"
)]
struct Cli {
    /// Project directory or `<name>.seda.json` file.
    #[arg(long, global = true, default_value = ".")]
    project: PathBuf,
    /// Mutating commands do not auto-save when set (use `seda save` later).
    #[arg(long, global = true)]
    no_save: bool,
    /// Omit the subcommand to launch the Web editor for the current project (or a default
    /// demo project under SEDA_HOME / ~/sEDA/demo) and open the default browser.
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Report environment, tool paths and capabilities.
    Doctor,
    /// Create a new sEDA project directory.
    New(NewArgs),
    /// Import a KiCad `.kicad_pcb` (+ sibling `.kicad_pro`) as a new board-only sEDA project.
    ImportKicad(ImportKicadArgs),
    /// Import a flat KiCad `.kicad_sch` as a new schematic-only sEDA project (writes a library overlay).
    ImportKicadSch(ImportKicadSchArgs),
    /// Show project summary.
    Info,
    /// Save native project + KiCad-compatible mirror + derived reports.
    Save,
    /// Undo the last content-changing save (restores native project and regenerates outputs).
    Undo,
    /// Redo the last undone change.
    Redo,
    /// Component library commands.
    Lib(LibArgs),
    /// Schematic capture commands.
    Sch(SchArgs),
    /// Run electrical rule checks.
    Erc,
    /// Print the extracted netlist.
    Netlist,
    /// Generate bill of materials.
    Bom(BomArgs),
    /// Export pick-and-place / CPL (POS) CSV.
    Pos(PosArgs),
    /// PCB CAD commands.
    Board(BoardArgs),
    /// Design skill library commands.
    Skill(SkillArgs),
    /// Route the board through the sEDA-Routing engine.
    Route(RouteArgs),
    /// Firmware / behavior logic designed with the board (signals, behaviors, simulation, codegen).
    Firmware(FirmwareArgs),
    /// Export Gerber and Excellon files natively.
    Gerber(GerberArgs),
    /// Build a complete manufacturing package (Gerbers, BOM/CPL, PDFs, 2D/3D PNGs, manifest).
    Package(PackageArgs),
    /// Built-in AI assistant (OpenAI-compatible endpoint) status, setup and chat.
    Ai(AiArgs),
    /// Apply an explicit list of edit actions from a JSON file (AI edit proposals, automation).
    ApplyActions(ApplyActionsArgs),
    /// Export/import a portable project archive (stored ZIP with native project sources).
    Archive(ArchiveArgs),
    /// Tessellate a STEP 3D file (planar/cylindrical B-rep) to a mesh summary and optional STL/OBJ.
    StepImport(StepImportArgs),
    /// Serve the embedded Web schematic/PCB editor.
    Serve(ServeArgs),
    /// Check the release server for a newer version and download/apply updates.
    Update(update::UpdateArgs),
    /// Run the dedicated MCP stdio server.
    Mcp,
}

#[derive(Args)]
struct NewArgs {
    dir: PathBuf,
    #[arg(long)]
    name: Option<String>,
    #[arg(long, default_value_t = 2)]
    layers: usize,
    #[arg(long, default_value_t = 60.0)]
    width: f64,
    #[arg(long, default_value_t = 40.0)]
    height: f64,
}

#[derive(Args)]
struct StepImportArgs {
    /// Source STEP file (ISO-10303-21; planar and cylindrical B-rep faces are tessellated).
    file: PathBuf,
    /// Optional output mesh path (.stl writes ASCII STL, .obj writes Wavefront OBJ).
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct ImportKicadArgs {
    /// Source KiCad `.kicad_pcb` file.
    pcb: PathBuf,
    /// Target directory for the new sEDA project (must not contain a project unless --force).
    dir: PathBuf,
    /// Project name (defaults to the KiCad PCB file stem).
    #[arg(long)]
    name: Option<String>,
    /// Optional `.kicad_pro` (defaults to the sibling of the PCB when present).
    #[arg(long)]
    pro: Option<PathBuf>,
    /// Optional flat KiCad `.kicad_sch` to merge into the same project (board+schematic import).
    #[arg(long)]
    sch: Option<PathBuf>,
    /// Replace an existing sEDA project in the target directory.
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct ImportKicadSchArgs {
    /// Source KiCad `.kicad_sch` file (flat single sheet).
    sch: PathBuf,
    /// Target directory for the new sEDA project (must not contain a project unless --force).
    dir: PathBuf,
    /// Project name (defaults to the KiCad schematic file stem).
    #[arg(long)]
    name: Option<String>,
    /// Replace an existing sEDA project in the target directory.
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct LibArgs {
    #[command(subcommand)]
    cmd: LibCmd,
}

#[derive(Subcommand)]
enum LibCmd {
    List {
        #[arg(long)]
        query: Option<String>,
    },
    Search {
        query: String,
    },
    Show {
        id: String,
    },
    Lint {
        #[arg(long)]
        part: Option<String>,
    },
    Add {
        file: PathBuf,
    },
    /// Remove project-local library parts (library/*.json) not referenced by any schematic symbol.
    Prune,
    /// Record supplier sourcing evidence (distributor/SKU/stock/price/URL) and verify MPN.
    Verify {
        /// Source library part id (e.g. R_0603) for single-record mode.
        #[arg(long)]
        part: Option<String>,
        /// Supplier/distributor name (e.g. DigiKey, LCSC).
        #[arg(long)]
        distributor: Option<String>,
        /// Supplier SKU / order code.
        #[arg(long)]
        sku: Option<String>,
        /// Manufacturer part number to match against the library MPN.
        #[arg(long)]
        mpn: Option<String>,
        #[arg(long)]
        stock: Option<u64>,
        /// Unit price (in currency).
        #[arg(long)]
        price: Option<f64>,
        #[arg(long, default_value = "USD")]
        currency: String,
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        note: Option<String>,
        /// JSON file with records: array, {"records":[...]} or {"parts":[...]}.
        #[arg(long)]
        file: Option<PathBuf>,
        /// Look up each record's LCSC code online (JLCPCB parts API) to refresh stock,
        /// unit price and URL and validate the MPN.
        #[arg(long)]
        online: bool,
    },
    /// Fetch EasyEDA/LCSC 3D STEP models for project parts and assign them to board footprints.
    FetchModel {
        /// Library part id to fetch a model for (repeatable; default: all board footprints).
        #[arg(long = "part")]
        part: Vec<String>,
        /// Footprint reference to fetch a model for (repeatable; overrides --part).
        #[arg(long = "reference")]
        reference: Vec<String>,
        /// Explicit LCSC code (e.g. C14663); requires exactly one selected part.
        #[arg(long)]
        lcsc: Option<String>,
        /// Re-download existing model files and replace existing footprint model assignments.
        #[arg(long)]
        force: bool,
        /// Report planned actions only (no network requests, writes or footprint changes).
        #[arg(long)]
        dry_run: bool,
    },
    /// Generate a parametric THT header/socket library part JSON (1xN or 2xN, chosen pitch).
    GenConnector {
        /// Pin pitch in mm (e.g. 1.00, 1.25, 1.27, 2.00, 2.54).
        #[arg(long, default_value_t = 1.25)]
        pitch: f64,
        /// Number of rows: 1 (single row) or 2 (dual row).
        #[arg(long, default_value_t = 1)]
        rows: usize,
        /// Total pin count (must be divisible by rows).
        #[arg(long)]
        pins: usize,
        /// Connector kind: header, socket or generic (header/socket also selects the
        /// matching embedded 1.25 mm STEP model when available).
        #[arg(long, default_value = "header")]
        kind: String,
        /// Library part id (default: CONN_{rows}x{cols}_P{pitch}mm_THT).
        #[arg(long)]
        id: Option<String>,
        /// Output JSON path (default: <project>/library/<id>.json).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Live LCSC stock/price check for project parts via the JLCPCB parts API.
    StockCheck {
        /// Library part id to check (repeatable; default: every part referenced by the project).
        #[arg(long = "part")]
        part: Vec<String>,
        /// Persist live stock/price to library/sourcing_verified.json (marks entries verified).
        #[arg(long)]
        update: bool,
        /// Fail (exit 2) when any part is out of stock or its MPN does not match.
        #[arg(long)]
        strict: bool,
    },
}

#[derive(Args)]
struct SchArgs {
    #[command(subcommand)]
    cmd: SchCmd,
}

#[derive(Subcommand)]
enum SchCmd {
    Describe,
    Pins {
        #[arg(long = "ref")]
        reference: Option<String>,
    },
    AddPart {
        #[arg(long)]
        part: String,
        #[arg(long = "ref")]
        reference: Option<String>,
        #[arg(long)]
        value: Option<String>,
        #[arg(long)]
        footprint: Option<String>,
        #[arg(long)]
        x: Option<f64>,
        #[arg(long)]
        y: Option<f64>,
        #[arg(long, default_value_t = 0.0)]
        rotation: f64,
    },
    Connect {
        #[arg(long = "from")]
        from: String,
        #[arg(long = "to")]
        to: String,
    },
    Wire {
        #[arg(long)]
        points: String,
    },
    AddLabel {
        #[arg(long)]
        name: String,
        #[arg(long)]
        at: Option<String>,
        #[arg(long = "at-pin")]
        at_pin: Option<String>,
        #[arg(long, default_value = "local")]
        kind: String,
    },
    AddJunction {
        #[arg(long)]
        at: String,
    },
    AddNc {
        #[arg(long)]
        at: String,
    },
    Move {
        #[arg(long = "ref")]
        reference: String,
        #[arg(long)]
        x: Option<f64>,
        #[arg(long)]
        y: Option<f64>,
        #[arg(long)]
        rotation: Option<f64>,
    },
    Set {
        #[arg(long = "ref")]
        reference: String,
        #[arg(long)]
        value: Option<String>,
        #[arg(long)]
        footprint: Option<String>,
        #[arg(long)]
        dnp: Option<bool>,
        #[arg(long)]
        locked: Option<bool>,
    },
    Render {
        #[arg(long)]
        out: PathBuf,
    },
    /// Export an A4 landscape schematic PDF.
    Pdf {
        #[arg(long)]
        out: PathBuf,
    },
    /// Functional blocks on the schematic: auto-classify + arrange, add, remove or clear.
    Block(SchBlockArgs),
}

#[derive(Args)]
struct SchBlockArgs {
    #[command(subcommand)]
    cmd: SchBlockCmd,
}

#[derive(Subcommand)]
enum SchBlockCmd {
    /// Classify symbols into Power / Controller / Interface / Sensors / Indicators / Connectors /
    /// Other blocks and frame them (arranges symbols, attached labels, wire vertices and nearby
    /// free texts into a tidy layout unless --no-layout). User-defined blocks are preserved.
    Auto {
        /// Keep symbol positions; only draw block frames around the existing placement.
        #[arg(long)]
        no_layout: bool,
        /// Discard user-defined custom blocks and rebuild every group automatically.
        #[arg(long)]
        reset: bool,
    },
    /// Add a block frame around the given symbols.
    Add {
        #[arg(long)]
        name: String,
        /// Comma-separated symbol references (e.g. "U1,C1,C2").
        #[arg(long = "refs", value_delimiter = ',')]
        refs: Vec<String>,
        /// Optional accent color (#rrggbb); palette color is used when omitted.
        #[arg(long)]
        color: Option<String>,
    },
    /// Remove a block frame by name (symbols keep their positions).
    Remove {
        #[arg(long)]
        name: String,
    },
    /// Remove every block frame.
    Clear,
}

#[derive(Args)]
struct BomArgs {
    #[arg(long)]
    format: Option<String>,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long)]
    require_verified: bool,
}

#[derive(Args)]
struct PosArgs {
    /// Output CSV path (omit to print CSV to stdout).
    #[arg(long)]
    out: Option<PathBuf>,
    /// `detailed` (all columns incl. value/package/MPN/LCSC/DNP) or `jlc` (JLCPCB 5-column CPL).
    #[arg(long, default_value = "detailed")]
    format: String,
    /// Only include footprints with at least one SMD pad.
    #[arg(long)]
    smd_only: bool,
}

#[derive(Args)]
struct BoardArgs {
    #[command(subcommand)]
    cmd: BoardCmd,
}

#[derive(Subcommand)]
enum BoardCmd {
    Sync,
    Describe,
    /// Show board statistics and design-quality metrics (net lengths, layer usage, density, DRC summary).
    Stats,
    Setup {
        /// Outline rectangle as `x0,y0,x1,y1` mm.
        #[arg(long)]
        outline: Option<String>,
        #[arg(long)]
        layers: Option<usize>,
        #[arg(long)]
        thickness: Option<f64>,
    },
    Move {
        reference: String,
        #[arg(long)]
        x: Option<f64>,
        #[arg(long)]
        y: Option<f64>,
        #[arg(long)]
        rotation: Option<f64>,
        #[arg(long)]
        side: Option<String>,
        #[arg(long)]
        lock: bool,
        #[arg(long)]
        unlock: bool,
    },
    /// Manage netclasses (list, set, remove).
    Netclass {
        #[command(subcommand)]
        cmd: NetclassCmd,
    },
    /// Manage audited DRC waivers (list, add, remove).
    Waiver {
        #[command(subcommand)]
        cmd: WaiverCmd,
    },
    /// Show or update native DRC design rules.
    Rules {
        #[arg(long)]
        min_track_width: Option<f64>,
        #[arg(long)]
        min_clearance: Option<f64>,
        #[arg(long)]
        min_via_diameter: Option<f64>,
        #[arg(long)]
        min_via_drill: Option<f64>,
        #[arg(long)]
        hole_clearance: Option<f64>,
        #[arg(long)]
        copper_edge_clearance: Option<f64>,
        #[arg(long)]
        min_annular_ring: Option<f64>,
        #[arg(long)]
        hole_to_board_edge: Option<f64>,
        /// Minimum solder-mask web between different-net pads on the same side (mm; 0 disables).
        #[arg(long)]
        solder_mask_web: Option<f64>,
        /// Minimum copper clearance between a via and an SMD pad on a shared outer layer (mm; 0 disables).
        #[arg(long)]
        via_smd_clearance: Option<f64>,
        /// Minimum clearance between silkscreen text ink and exposed pad copper (mm; 0 disables).
        #[arg(long)]
        silk_pad_clearance: Option<f64>,
        /// Minimum clearance from THT lead holes to opposite-side footprint courtyards (mm; 0 disables).
        #[arg(long)]
        tht_opposite_side_clearance: Option<f64>,
        /// Accept via drill holes inside SMD pads for filled/capped via processes (true/false).
        #[arg(long, value_name = "BOOL", num_args = 0..=1, default_missing_value = "true")]
        allow_via_in_pad: Option<bool>,
        /// Apply a manufacturer DFM preset first (jlcpcb-2layer, jlcpcb-4layer, jlcpcb-advanced);
        /// explicit rule flags override preset values.
        #[arg(long)]
        preset: Option<String>,
    },
    /// Hide footprint reference silkscreen text whose ink overlaps exposed pads (auto silk cleanup).
    SilkClean {
        /// Minimum clearance between text ink and pad copper in mm (default 0.1).
        #[arg(long)]
        clearance: Option<f64>,
    },
    /// Add dog-bone vias next to SMD pads of a net (with short stubs) so they can reach inner or
    /// bottom plane pours. Pads that already have a same-net via within 0.9 mm are skipped.
    StitchVias {
        /// Net name (e.g. GND).
        #[arg(long)]
        net: String,
        /// Via diameter in mm (default 0.4).
        #[arg(long)]
        via_diameter: Option<f64>,
        /// Via drill in mm (default 0.2).
        #[arg(long)]
        via_drill: Option<f64>,
        /// Stub track width in mm (default 0.2).
        #[arg(long)]
        width: Option<f64>,
        /// Clearance to other-net copper in mm (default: project rules / netclass maximum).
        #[arg(long)]
        clearance: Option<f64>,
        /// Maximum number of vias to add (0 = all pads).
        #[arg(long)]
        max_vias: Option<usize>,
    },
    /// Automatically repair isolated copper zone islands of a net by adding a stitching
    /// via inside each island and a short track to the nearest same-net copper.
    RepairIslands {
        /// Net name (e.g. GND).
        #[arg(long, default_value = "GND")]
        net: String,
        /// Via diameter in mm (default 0.4).
        #[arg(long)]
        via_diameter: Option<f64>,
        /// Via drill in mm (default 0.2).
        #[arg(long)]
        via_drill: Option<f64>,
        /// Connecting track width in mm (default 0.15).
        #[arg(long)]
        width: Option<f64>,
        /// Maximum islands to repair (default 20).
        #[arg(long)]
        max: Option<usize>,
    },
    /// Update a board footprint's value/MPN (value is mirrored to the schematic symbol).
    Set {
        reference: String,
        #[arg(long)]
        value: Option<String>,
        #[arg(long)]
        mpn: Option<String>,
    },
    /// Assign or clear a footprint's 3D model path and optional transform.
    SetModel {
        reference: String,
        /// Model path (STEP/STL/OBJ; variables like ${KIPRJMOD} allowed).
        #[arg(long)]
        model: Option<String>,
        /// Model offset `x,y,z` in mm (footprint-local).
        #[arg(long)]
        offset: Option<String>,
        /// Model rotation `x,y,z` in degrees (footprint-local).
        #[arg(long)]
        rotate: Option<String>,
        /// Model scale `x,y,z` (positive; uniform or non-uniform).
        #[arg(long)]
        scale: Option<String>,
        /// Clear the model path and transforms.
        #[arg(long)]
        clear: bool,
        /// Auto-align the model to the footprint pads: center its XY bounding box on the
        /// pad bounding box and choose the closest 90-degree Z rotation by aspect ratio.
        #[arg(long)]
        auto_align: bool,
    },
    /// Remove a footprint from the board (locked footprints must be unlocked first).
    RemoveFootprint {
        reference: String,
    },
    /// Add a board-only library footprint (no schematic symbol, e.g. mounting hole).
    AddFootprint {
        #[arg(long)]
        part: String,
        #[arg(long = "ref")]
        reference: Option<String>,
        #[arg(long)]
        x: f64,
        #[arg(long)]
        y: f64,
        #[arg(long, default_value_t = 0.0)]
        rotation: f64,
        #[arg(long)]
        side: Option<String>,
        #[arg(long)]
        lock: bool,
    },
    AddTrack {
        #[arg(long)]
        net: String,
        #[arg(long)]
        layer: String,
        #[arg(long)]
        width: Option<f64>,
        #[arg(long)]
        points: String,
    },
    AddVia {
        #[arg(long)]
        net: String,
        #[arg(long)]
        x: f64,
        #[arg(long)]
        y: f64,
        #[arg(long)]
        diameter: Option<f64>,
        #[arg(long)]
        drill: Option<f64>,
    },
    RemoveTrack {
        id: String,
    },
    RemoveVia {
        id: String,
    },
    AddZone {
        #[arg(long)]
        net: String,
        #[arg(long)]
        layers: String,
        #[arg(long)]
        polygon: String,
        #[arg(long)]
        keepout: bool,
        #[arg(long)]
        clearance: Option<f64>,
    },
    AddText {
        #[arg(long)]
        text: String,
        #[arg(long)]
        x: f64,
        #[arg(long)]
        y: f64,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long)]
        size: Option<f64>,
    },
    ImportPlan {
        #[arg(long)]
        placement: Option<PathBuf>,
        #[arg(long)]
        route: Option<PathBuf>,
    },
    Check {
        #[arg(long)]
        strict: bool,
    },
    Render {
        #[arg(long)]
        out: PathBuf,
    },
    /// Report 3D model coverage: resolved models, missing model files and footprints without models.
    ModelCheck {
        /// Include per-footprint model source details (local vs builtin embedded model).
        #[arg(long)]
        verbose: bool,
    },
    /// Export a 2D top view or isometric 3D PCB preview as PNG.
    Image {
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value = "2d")]
        view: String,
        #[arg(long, default_value_t = 1200)]
        width: u32,
        #[arg(long, default_value_t = 900)]
        height: u32,
        /// 3D render engine: native (default, STEP/STL/OBJ models), kicad (kicad-cli render), auto (KiCad when installed, else native)
        #[arg(long, default_value = "native")]
        engine: String,
        /// Native 3D camera yaw in degrees (default 35.52; implies native for auto)
        #[arg(long)]
        yaw: Option<f32>,
        /// Native 3D camera pitch/elevation in degrees (default 52.71, clamped to +-83)
        #[arg(long)]
        pitch: Option<f32>,
    },
    /// Export an A4 landscape component placement drawing PDF (drawing + coordinate table).
    PlacementPdf {
        #[arg(long)]
        out: PathBuf,
    },
    /// Export the 3D board assembly (board substrate + component bodies) as STEP (AP214).
    Step {
        #[arg(long)]
        out: PathBuf,
        /// Export only the board substrate (skip component bodies).
        #[arg(long)]
        board_only: bool,
        /// Fuse overlapping component sub-parts into single solids (CSG boolean union).
        #[arg(long)]
        fuse_shapes: bool,
        /// Fixed STEP header timestamp (e.g. 2026-01-02T03:04:05) for reproducible output.
        #[arg(long)]
        timestamp: Option<String>,
        /// Export outer-layer copper (pads, tracks, via barrels) as a `Copper` product.
        #[arg(long)]
        copper: bool,
        /// Export silkscreen references / board texts as a `Silkscreen` surface product.
        #[arg(long)]
        silkscreen: bool,
        /// Cut pad/via drill holes (16-gon cylinders) through the board substrate.
        #[arg(long)]
        drill_holes: bool,
    },
}

#[derive(Subcommand)]
enum NetclassCmd {
    /// List netclasses and their net assignments.
    List,
    /// Create/update a netclass (assigning nets removes them from other netclasses).
    Set {
        name: String,
        #[arg(long)]
        width: Option<f64>,
        #[arg(long)]
        clearance: Option<f64>,
        #[arg(long)]
        via_diameter: Option<f64>,
        #[arg(long)]
        via_drill: Option<f64>,
        /// Comma-separated net names (replaces the class net list; empty string clears).
        #[arg(long)]
        nets: Option<String>,
        /// Comma-separated wildcard net patterns such as `USB_*,CC[12]` (replaces the class patterns).
        #[arg(long)]
        patterns: Option<String>,
        /// Maximum total track length for nets in this class (mm, DRC-enforced).
        #[arg(long)]
        max_length: Option<f64>,
        /// Maximum routed length skew for `_P`/`_N` or `+`/`-` pairs in this class (mm, DRC-enforced).
        #[arg(long)]
        max_skew: Option<f64>,
        /// Target single-ended characteristic impedance for nets in this class (ohm, DRC-enforced).
        #[arg(long)]
        impedance_ohm: Option<f64>,
        /// Allowed impedance tolerance percent (default 10 when --impedance-ohm is set).
        #[arg(long)]
        impedance_tolerance_pct: Option<f64>,
        /// Maximum continuous track current for nets in this class (A, IPC-2221 DRC at 10 °C rise).
        #[arg(long)]
        max_current_a: Option<f64>,
    },
    /// Remove a netclass (Default cannot be removed; its nets fall back to Default).
    Remove { name: String },
}

#[derive(Subcommand)]
enum WaiverCmd {
    /// List DRC waivers in the project.
    List,
    /// Add (or update) a waiver matching a check name (or '*') and an item substring.
    Add {
        #[arg(long)]
        check: String,
        #[arg(long)]
        contains: String,
        #[arg(long, default_value = "")]
        reason: String,
    },
    /// Remove a DRC waiver by id.
    Remove { id: String },
}

#[derive(Args)]
struct SkillArgs {
    #[command(subcommand)]
    cmd: SkillCmd,
}

#[derive(Subcommand)]
enum SkillCmd {
    List,
    Show { id: String },
    Add { file: PathBuf },
    Apply { id: String },
    Disable { id: String },
    Remove { id: String },
    Check,
}

#[derive(Args)]
struct FirmwareArgs {
    #[command(subcommand)]
    cmd: FirmwareCmd,
}

#[derive(Subcommand)]
enum FirmwareCmd {
    /// Show the firmware document, validation findings, MCU candidates and target pin map.
    Describe,
    /// Select the target MCU symbol, language and output file name.
    SetTarget(SetTargetArgs),
    /// Add (or --replace) a signal mapping to an MCU pin.
    AddSignal(AddSignalArgs),
    /// Remove a signal by name.
    RemoveSignal(RemoveSignalArgs),
    /// Add a behavior rule (condition -> actions).
    AddBehavior(AddBehaviorArgs),
    /// Remove a behavior by name or 1-based index.
    RemoveBehavior(RemoveBehaviorArgs),
    /// Set custom code appended to the generated firmware (--file, --text or --clear).
    SetCode(SetCodeArgs),
    /// Validate signals and behaviors against the schematic.
    Validate,
    /// Generate firmware skeleton + pin map files (default <project>/firmware).
    Generate(GenerateArgs),
    /// Simulate the behaviors for N steps with input stimulus.
    Simulate(SimulateArgs),
}

#[derive(Args)]
struct SetTargetArgs {
    /// Schematic symbol reference of the controller (e.g. U2).
    #[arg(long = "ref")]
    target_ref: Option<String>,
    /// Firmware language: arduino | c | micropython.
    #[arg(long)]
    language: Option<String>,
    /// Output file stem (default firmware).
    #[arg(long)]
    name: Option<String>,
}

#[derive(Args)]
struct AddSignalArgs {
    #[arg(long)]
    name: String,
    /// MCU pin number (e.g. 5) or pin name (e.g. PB0).
    #[arg(long)]
    pin: String,
    /// Schematic net expected on that pin (auto-filled from the schematic when omitted).
    #[arg(long)]
    net: Option<String>,
    /// output | input | input_pullup (default output).
    #[arg(long)]
    direction: Option<String>,
    #[arg(long)]
    active_low: bool,
    #[arg(long)]
    initial_high: bool,
    #[arg(long)]
    comment: Option<String>,
    /// Replace an existing signal with the same name.
    #[arg(long)]
    replace: bool,
}

#[derive(Args)]
struct RemoveSignalArgs {
    #[arg(long)]
    name: String,
}

#[derive(Args)]
struct AddBehaviorArgs {
    #[arg(long)]
    name: Option<String>,
    /// Condition: empty/always, start, "BTN == 1", "!BTN", "rise(BTN)", "BTN && !MUTE".
    #[arg(long = "when")]
    when: Option<String>,
    /// Actions separated by ';' or ',': "LED = toggle", "LED = 1", "LED = 0".
    #[arg(long = "do")]
    actions: String,
    #[arg(long)]
    comment: Option<String>,
}

#[derive(Args)]
struct RemoveBehaviorArgs {
    #[arg(long)]
    name: Option<String>,
    /// 1-based behavior index.
    #[arg(long)]
    index: Option<usize>,
}

#[derive(Args)]
struct SetCodeArgs {
    #[arg(long)]
    file: Option<PathBuf>,
    #[arg(long)]
    text: Option<String>,
    #[arg(long)]
    clear: bool,
}

#[derive(Args)]
struct GenerateArgs {
    /// Output directory (default <project>/firmware).
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Args)]
struct SimulateArgs {
    /// Number of simulation ticks (default: longest stimulus, at least 1).
    #[arg(long)]
    steps: Option<usize>,
    /// Input stimulus, repeatable: "BTN=0,1,0,1".
    #[arg(long = "input")]
    inputs: Vec<String>,
    /// JSON stimulus file: {"steps": N, "inputs": {"BTN": [0,1,0]}} or {"BTN": [0,1,0]}.
    #[arg(long)]
    stimulus: Option<PathBuf>,
}

#[derive(Args)]
struct RouteArgs {
    /// Use `seda-routing optimize` (multi-strategy) instead of `seda-routing plan`.
    #[arg(long)]
    optimize: bool,
    /// Let sEDA-Routing run placement before routing (`seda-routing plan --stage all`, or a placement step followed by `seda-routing optimize` when combined with --optimize).
    #[arg(long)]
    place: bool,
    #[arg(long)]
    seed: Option<u64>,
    #[arg(long)]
    grid: Option<f64>,
    #[arg(long, help = "Comma list of grids for seda-routing optimize (overrides --grid)")]
    grids: Option<String>,
    #[arg(long, help = "Additional seeds to try in seda-routing optimize, e.g. \"2,3\"")]
    seeds: Option<String>,
    #[arg(long)]
    passes: Option<usize>,
    #[arg(long)]
    attempts: Option<usize>,
    #[arg(long)]
    via_cost: Option<f64>,
    #[arg(long)]
    via_costs: Option<String>,
    #[arg(long)]
    soft_penalty: Option<f64>,
    /// Per-net placement/routing weight, repeatable: `--net-weight RF=4.0`.
    #[arg(long = "net-weight", value_name = "NET=WEIGHT")]
    net_weights: Vec<String>,
    #[arg(long)]
    neck_down_width: Option<f64>,
    #[arg(long)]
    auto_neck_down: bool,
    /// Retry remaining unrouted nets with a full-board global neck-down width cap.
    #[arg(long)]
    auto_neck_down_all: bool,
    /// Apply the neck-down width to every net from the start (plan stage).
    #[arg(long)]
    neck_down_all: bool,
    /// After routing, retry still-unrouted nets on a half-size grid around kept copper.
    #[arg(long)]
    fine_retry: bool,
    /// Leave nets with copper zones to the pour instead of routing them as tracks.
    #[arg(long)]
    skip_zone_nets: bool,
    /// Re-route nets that already have tracks/vias instead of skipping them.
    #[arg(long)]
    no_skip_existing: bool,
    /// Grid lattice offset in grid-cell fractions, e.g. "0.5,0" (plan stage).
    #[arg(long)]
    grid_offset_cells: Option<String>,
    /// Extra cost factor for moves perpendicular to a layer's preferred direction (plan stage).
    #[arg(long)]
    direction_penalty: Option<f64>,
    /// Allow free layer changes inside own through-hole pads (plan stage, experimental).
    #[arg(long)]
    pth_transitions: bool,
    /// Incremental routing/optimization: comma-separated nets or globs to (re-)route
    /// (matching existing copper is replaced, other nets are preserved).
    #[arg(long)]
    include_nets: Option<String>,
    /// Comma-separated nets or globs to exclude from routing.
    #[arg(long)]
    exclude_nets: Option<String>,
    /// Allow adjacent-layer microvia transitions (laser microvias).
    #[arg(long)]
    microvias: bool,
    /// Optional microvia diameter override in mm.
    #[arg(long)]
    microvia_diameter: Option<f64>,
    /// Optional microvia drill override in mm.
    #[arg(long)]
    microvia_drill: Option<f64>,
    /// Additional blind/buried via layer pairs, comma-separated LAYER:LAYER.
    #[arg(long)]
    via_pairs: Option<String>,
    /// Experimental: allow soft pad-escape anchors during congestion passes.
    #[arg(long)]
    soft_pad_escape: bool,
    /// Disable automatic plane-net return/stitching vias.
    #[arg(long)]
    no_stitch_vias: bool,
    /// Do not keep impedance/diff-pair tracks off uncovered reference-plane voids.
    #[arg(long)]
    no_avoid_plane_voids: bool,
    #[arg(long)]
    objective: Option<String>,
    #[arg(long)]
    neck_caps: Option<String>,
    /// Explicit path to the seda-routing executable (default: SEDA_ROUTING_BIN / PATH / sibling workspace).
    #[arg(long = "routing-bin", alias = "spcb")]
    routing_bin: Option<PathBuf>,
    /// Also run kicad-cli DRC on the saved `.kicad_pcb` when KiCad is installed.
    #[arg(long)]
    drc: bool,
    /// Joint placement + routing: evaluate routed placement candidates and refine movable
    /// footprints using incremental rerouting (routing-optimized placement in one operation).
    #[arg(long)]
    joint: bool,
    /// Number of placement candidates evaluated by `--joint` (default 2).
    #[arg(long)]
    place_candidates: Option<usize>,
    /// Maximum incremental reroute evaluations during `--joint` placement refinement (default 6; 0 disables).
    #[arg(long)]
    refine: Option<usize>,
    /// Iterations for sEDA-Routing placement optimization in `--joint` candidates.
    #[arg(long)]
    place_iterations: Option<usize>,
    /// Incremental routing: reroute only the selected nets, preserving all other copper.
    #[arg(long)]
    incremental: bool,
    /// Comma-separated net names for `--incremental`.
    #[arg(long)]
    nets: Option<String>,
    /// Footprint reference whose routed nets should be rerouted by `--incremental`.
    #[arg(long)]
    footprint: Option<String>,
    /// With `--incremental`: if the reroute is incomplete, add the nets whose copper blocks
    /// the failed pads (within ~0.9 mm) to the reroute set and retry (up to 3 repair rounds).
    #[arg(long)]
    repair: bool,
    /// Emit machine-readable progress lines to stderr (used by the Web editor stream;
    /// enabled automatically for --optimize).
    #[arg(long)]
    progress: bool,
    /// Cancel flag file: when it appears, stop the engine and abort before importing/saving.
    #[arg(long)]
    cancel_file: Option<PathBuf>,
    /// Print only a compact routing summary instead of the full JSON report.
    #[arg(long)]
    summary: bool,
    /// Disable automatic alternate-seed retry when 1-2 nets remain unrouted (plan mode).
    #[arg(long)]
    no_auto_retry: bool,
}

#[derive(Args)]
struct GerberArgs {
    #[arg(long)]
    out: Option<PathBuf>,
    /// Copper zone scanline fill step in mm (default 0.25, range 0.05..2.0).
    #[arg(long)]
    zone_step: Option<f64>,
}

#[derive(Args)]
struct PackageArgs {
    /// Output directory (default: <project>/out/package).
    #[arg(long)]
    out: Option<PathBuf>,
    /// Copper zone scanline fill step in mm (default 0.25).
    #[arg(long)]
    zone_step: Option<f64>,
    /// Generate the package even if native DRC fails (failures are recorded in manifest/result).
    #[arg(long)]
    allow_drc_errors: bool,
}

#[derive(Args)]
struct AiArgs {
    #[command(subcommand)]
    cmd: AiCmd,
}

#[derive(Subcommand)]
enum AiCmd {
    /// Show redacted AI configuration status (API key is never printed).
    Status,
    /// Save OpenAI-compatible endpoint/model settings into <project>/.seda/ai.json.
    Setup(AiSetupArgs),
    /// Ask the configured AI model a one-shot question with project context.
    Ask(AiAskArgs),
    /// Interactive multi-turn AI chat in the terminal (one message per line; /clear, /status, /exit).
    Chat,
    /// List models exposed by the configured OpenAI-compatible endpoint (GET /models).
    Models,
    /// Print the project system prompt sent to the model.
    Prompt,
}

#[derive(Args)]
struct AiSetupArgs {
    /// OpenAI-compatible API base URL, e.g. https://api.openai.com/v1 or http://localhost:11434/v1
    #[arg(long)]
    base_url: Option<String>,
    /// Model name, e.g. gpt-4o-mini, llama3.1
    #[arg(long)]
    model: Option<String>,
    /// Chat completions path appended to base URL (default /chat/completions)
    #[arg(long)]
    path: Option<String>,
    /// API key (stored in <project>/.seda/ai.json; prefer SEDA_AI_API_KEY env var)
    #[arg(long)]
    api_key: Option<String>,
    /// Remove the stored API key
    #[arg(long)]
    clear_api_key: bool,
    /// Sampling temperature 0.0..2.0
    #[arg(long)]
    temperature: Option<f64>,
    /// Max response tokens
    #[arg(long)]
    max_tokens: Option<u32>,
    /// HTTP timeout in seconds (1..3600)
    #[arg(long)]
    timeout_secs: Option<u64>,
    /// Extra project-level system instructions
    #[arg(long)]
    system_prompt: Option<String>,
    /// Remove extra system instructions
    #[arg(long)]
    clear_system_prompt: bool,
    /// Reset all file settings before applying the given options
    #[arg(long)]
    reset: bool,
}

#[derive(Args)]
struct AiAskArgs {
    /// Prompt text (joined with spaces). If omitted, the prompt is read from stdin.
    prompt: Vec<String>,
    /// Print only the plain reply text instead of a JSON envelope
    #[arg(long)]
    text: bool,
}

#[derive(Args)]
struct ApplyActionsArgs {
    /// JSON file with an actions array, {"actions":[...]}, or an AI proposal object.
    #[arg(long)]
    file: PathBuf,
    /// Apply in memory and report ERC/DRC + placement validation without saving anything.
    #[arg(long)]
    dry_run: bool,
}

#[derive(Args)]
struct ArchiveArgs {
    #[command(subcommand)]
    cmd: ArchiveCmd,
}

#[derive(Subcommand)]
enum ArchiveCmd {
    /// Export the project sources (excl. out/, .seda/history, .seda/ai.json) into a stored ZIP.
    Export {
        /// Output archive path (default: <project>/out/<name>.seda.zip).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Import a project archive into a new or empty directory and regenerate outputs.
    Import {
        #[arg(long)]
        file: PathBuf,
        #[arg(long)]
        dir: PathBuf,
    },
}

#[derive(Args)]
struct ServeArgs {
    #[arg(long, default_value_t = 8765)]
    port: u16,
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long)]
    no_open: bool,
}

/// CLI entry point (binary `seda`). No arguments launches the Web editor (double-click).
pub fn run_cli() -> ExitCode {
    let no_args = std::env::args_os().len() <= 1;
    let cli = Cli::parse();
    match dispatch(cli) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("error: {e}");
            if no_args {
                // Double-clicked from Explorer: keep the console window visible on failure.
                eprintln!("Press Enter to close this window...");
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
            }
            ExitCode::from(1)
        }
    }
}

fn write_bytes_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
    }
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    println!("{text}");
    Ok(())
}

fn dispatch(cli: Cli) -> Result<i32, String> {
    let Some(command) = cli.command else {
        return cmd_launcher(&cli.project);
    };
    match command {
        Commands::Doctor => cmd_doctor(&cli.project),
        Commands::New(a) => cmd_new(a),
        Commands::ImportKicad(a) => cmd_import_kicad(a),
        Commands::ImportKicadSch(a) => cmd_import_kicad_sch(a),
        Commands::Info => cmd_info(&cli.project),
        Commands::Save => {
            let mut ctx = load_project(&cli.project)?;
            let report = save_project(&mut ctx)?;
            print_json(&report)?;
            Ok(0)
        }
        Commands::Undo => cmd_history(&cli.project, "undo"),
        Commands::Redo => cmd_history(&cli.project, "redo"),
        Commands::Lib(a) => cmd_lib(&cli.project, a),
        Commands::Sch(a) => cmd_sch(&cli.project, a, cli.no_save),
        Commands::Erc => cmd_erc(&cli.project),
        Commands::Netlist => cmd_netlist(&cli.project),
        Commands::Bom(a) => cmd_bom(&cli.project, a),
        Commands::Pos(a) => cmd_pos(&cli.project, a),
        Commands::Board(a) => cmd_board(&cli.project, a, cli.no_save),
        Commands::Skill(a) => cmd_skill(&cli.project, a),
        Commands::Route(a) => cmd_route(&cli.project, a),
        Commands::Firmware(a) => cmd_firmware(&cli.project, a, cli.no_save),
        Commands::Gerber(a) => cmd_gerber(&cli.project, a),
        Commands::Package(a) => cmd_package(&cli.project, a),
        Commands::Ai(a) => cmd_ai(&cli.project, a),
        Commands::ApplyActions(a) => cmd_apply_actions(&cli.project, a, cli.no_save),
        Commands::Archive(a) => cmd_archive(&cli.project, a),
        Commands::StepImport(a) => cmd_step_import(a),
        Commands::Serve(a) => {
            let ctx = load_project(&cli.project)?;
            serve::cmd_serve(ctx.dir, a.host, a.port, a.no_open)
        }
        Commands::Update(a) => update::cmd_update(&a),
        Commands::Mcp => Ok(mcp::cmd_mcp()),
    }
}

// ---------------------------------------------------------------------------
// AI assistant
// ---------------------------------------------------------------------------

fn cmd_ai(project_path: &Path, args: AiArgs) -> Result<i32, String> {
    match args.cmd {
        AiCmd::Status => {
            let ctx = load_project(project_path)?;
            let summary = ai::config_summary(&ctx.dir);
            print_json(&summary)?;
            Ok(0)
        }
        AiCmd::Setup(a) => {
            let ctx = load_project(project_path)?;
            let mut patch = serde_json::Map::new();
            if a.reset {
                patch.insert("reset".into(), json!(true));
            }
            if let Some(v) = a.base_url {
                patch.insert("base_url".into(), json!(v));
            }
            if let Some(v) = a.model {
                patch.insert("model".into(), json!(v));
            }
            if let Some(v) = a.path {
                patch.insert("path".into(), json!(v));
            }
            if let Some(v) = a.api_key {
                patch.insert("api_key".into(), json!(v));
            }
            if a.clear_api_key {
                patch.insert("clear_api_key".into(), json!(true));
            }
            if let Some(v) = a.temperature {
                patch.insert("temperature".into(), json!(v));
            }
            if let Some(v) = a.max_tokens {
                patch.insert("max_tokens".into(), json!(v));
            }
            if let Some(v) = a.timeout_secs {
                patch.insert("timeout_secs".into(), json!(v));
            }
            if let Some(v) = a.system_prompt {
                patch.insert("system_prompt".into(), json!(v));
            }
            if a.clear_system_prompt {
                patch.insert("clear_system_prompt".into(), json!(true));
            }
            let summary = ai::save_config(&ctx.dir, &Value::Object(patch))?;
            print_json(&summary)?;
            Ok(0)
        }
        AiCmd::Ask(a) => {
            let ctx = load_project(project_path)?;
            let library = load_library(&ctx)?;
            let prompt = if a.prompt.is_empty() {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)
                    .map_err(|e| format!("cannot read prompt from stdin: {e}"))?;
                s
            } else {
                a.prompt.join(" ")
            };
            let prompt = prompt.trim();
            if prompt.is_empty() {
                return Err("prompt is empty (pass text arguments or pipe it on stdin)".into());
            }
            let messages = json!([{"role": "user", "content": prompt}]);
            match ai::ask(&ctx.dir, &ctx.project, &library, &messages) {
                Ok(v) => {
                    if a.text {
                        println!("{}", v.get("reply").and_then(|r| r.as_str()).unwrap_or(""));
                    } else {
                        print_json(&v)?;
                    }
                    Ok(0)
                }
                Err(e) => {
                    if a.text {
                        eprintln!("error: {e}");
                    } else {
                        print_json(&json!({"ok": false, "error": e}))?;
                    }
                    Ok(2)
                }
            }
        }
        AiCmd::Chat => {
            let ctx = load_project(project_path)?;
            let library = load_library(&ctx)?;
            let cfg = ai::load_config(&ctx.dir)?;
            if !cfg.configured() {
                return Err(
                    "AI assistant is not configured. Run `seda ai setup --base-url <url> --model <model>` or set SEDA_AI_BASE_URL and SEDA_AI_MODEL."
                        .into(),
                );
            }
            eprintln!(
                "sEDA AI chat ({}, {}) — one message per line; /clear, /status, /exit",
                cfg.model,
                cfg.endpoint()
            );
            let stdin = std::io::stdin();
            let mut history: Vec<Value> = Vec::new();
            for line in stdin.lock().lines() {
                let line = line.map_err(|e| format!("stdin read failed: {e}"))?;
                let text = line.trim();
                if text.is_empty() {
                    continue;
                }
                match text {
                    "/exit" | "/quit" => break,
                    "/clear" => {
                        history.clear();
                        println!("(history cleared)");
                        continue;
                    }
                    "/status" => {
                        let summary = ai::config_summary(&ctx.dir);
                        let pretty = serde_json::to_string_pretty(&summary).unwrap_or_default();
                        println!("{pretty}");
                        continue;
                    }
                    _ => {}
                }
                history.push(json!({"role": "user", "content": text}));
                match ai::ask(&ctx.dir, &ctx.project, &library, &Value::Array(history.clone())) {
                    Ok(v) => {
                        let reply = v
                            .get("reply")
                            .and_then(|r| r.as_str())
                            .unwrap_or("")
                            .to_string();
                        println!("{reply}");
                        history.push(json!({"role": "assistant", "content": reply}));
                    }
                    Err(e) => {
                        history.pop();
                        eprintln!("error: {e}");
                    }
                }
            }
            Ok(0)
        }
        AiCmd::Models => {
            let ctx = load_project(project_path)?;
            match ai::list_models(&ctx.dir) {
                Ok(v) => {
                    print_json(&v)?;
                    Ok(0)
                }
                Err(e) => {
                    print_json(&json!({"ok": false, "error": e}))?;
                    Ok(2)
                }
            }
        }
        AiCmd::Prompt => {
            let ctx = load_project(project_path)?;
            let library = load_library(&ctx)?;
            print!("{}", ai::build_system_prompt(&ctx.project, &library));
            Ok(0)
        }
    }
}

fn cmd_history(project_path: &Path, action: &str) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let res = if action == "undo" {
        project::undo_project(&ctx)?
    } else {
        project::redo_project(&ctx)?
    };
    print_json(&res)?;
    Ok(0)
}

fn cmd_archive(project_path: &Path, args: ArchiveArgs) -> Result<i32, String> {
    match args.cmd {
        ArchiveCmd::Export { out } => {
            let out = match out {
                Some(p) => p,
                None => archive::default_archive_path(project_path)?,
            };
            let res = archive::export_archive(project_path, &out)?;
            print_json(&res)?;
            Ok(0)
        }
        ArchiveCmd::Import { file, dir } => {
            let res = archive::import_archive(&file, &dir)?;
            print_json(&res)?;
            Ok(0)
        }
    }
}

fn cmd_apply_actions(
    project_path: &Path,
    args: ApplyActionsArgs,
    no_save: bool,
) -> Result<i32, String> {
    let mut ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let text = std::fs::read_to_string(&args.file)
        .map_err(|e| format!("cannot read {}: {e}", args.file.display()))?;
    let raw: Value = serde_json::from_str(&text)
        .map_err(|e| format!("invalid action JSON in {}: {e}", args.file.display()))?;
    let actions: Vec<Value> = if let Some(arr) = raw.as_array() {
        arr.clone()
    } else if let Some(arr) = raw.get("actions").and_then(|v| v.as_array()) {
        arr.clone()
    } else {
        return Err("JSON must be an actions array, {\"actions\":[...]} or a proposal object".into());
    };
    let results = actions::apply_edit_actions(&mut ctx.project, &library, &actions)?;
    let mut out = json!({"ok": true, "applied": results.len(), "results": results});
    if args.dry_run {
        let erc = run_erc(&ctx.project, &library);
        let drc = run_drc(&ctx.project, &library);
        // Placement / geometry summary from the in-memory result (nothing is written).
        let failed: Vec<Value> = drc
            .checks
            .iter()
            .filter(|c| {
                !c.ok
                    && matches!(
                        c.name.as_str(),
                        "outline"
                            | "footprints_inside_outline"
                            | "schematic_parity"
                            | "courtyard_overlap"
                            | "board_edge_clearance"
                            | "hole_clearance"
                            | "hole_to_board_edge"
                            | "keepout"
                    )
            })
            .map(|c| json!({"name": c.name, "items": c.items}))
            .collect();
        if let Some(obj) = out.as_object_mut() {
            obj.insert("dry_run".into(), json!(true));
            obj.insert("saved".into(), json!(false));
            obj.insert(
                "erc".into(),
                json!({"ok": erc.ok, "errors": erc.errors, "warnings": erc.warnings}),
            );
            obj.insert(
                "placement".into(),
                json!({"ok": failed.is_empty(), "failed": failed}),
            );
            obj.insert(
                "drc".into(),
                json!({"ok": drc.ok, "errors": drc.errors, "waived": drc.waived_count}),
            );
        }
        print_json(&out)?;
        return Ok(0);
    }
    if let Some(save) = save_if_enabled(&mut ctx, no_save)? {
        if let Some(obj) = out.as_object_mut() {
            obj.insert("saved".into(), json!(save.revision));
            obj.insert("files".into(), json!(save.files));
        }
    }
    print_json(&out)?;
    Ok(0)
}

// ---------------------------------------------------------------------------
// Doctor / info / new
// ---------------------------------------------------------------------------

/// Per-footprint model inventory with source details for `board model-check --verbose`.
pub(crate) fn model_check_verbose_report(
    project: &Project,
    library: &Library,
    base_dir: &Path,
) -> Value {
    let items = seda_export::model_inventory(project, library, Some(base_dir));
    let count = |status: &str| items.iter().filter(|i| i.status == status).count();
    let resolved = count("resolved");
    let missing_file = count("missing_file");
    let no_model = count("no_model");
    let board_only = count("board_only");
    let entries: Vec<Value> = items
        .iter()
        .map(|i| {
            let source = if i.status == "resolved" {
                match i.resolved.as_deref() {
                    Some(r) if r.starts_with("builtin:") => "builtin",
                    Some(_) => "local",
                    None => "missing",
                }
            } else if i.status == "missing_file" {
                "missing"
            } else {
                "none"
            };
            json!({
                "reference": i.reference,
                "package": i.package,
                "model": i.model,
                "resolved": i.resolved,
                "source": source,
                "status": i.status,
            })
        })
        .collect();
    let problems: Vec<Value> = items
        .iter()
        .filter(|i| i.status == "missing_file" || i.status == "no_model")
        .map(|i| {
            json!({
                "reference": i.reference,
                "package": i.package,
                "model": i.model,
                "status": i.status,
            })
        })
        .collect();
    let ok = missing_file == 0 && no_model == 0;
    json!({
        "ok": ok,
        "total": items.len(),
        "resolved": resolved,
        "missing_file": missing_file,
        "no_model": no_model,
        "board_only": board_only,
        "problems": problems,
        "items": entries,
    })
}

/// JSON report of footprint 3D model coverage, shared by `board model-check` and
/// the Web UI `/api/modelcheck` endpoint.
pub(crate) fn model_check_report(
    project: &Project,
    library: &Library,
    base_dir: &Path,
) -> Value {
    let items = seda_export::model_inventory(project, library, Some(base_dir));
    let count = |status: &str| items.iter().filter(|i| i.status == status).count();
    let resolved = count("resolved");
    let missing_file = count("missing_file");
    let no_model = count("no_model");
    let board_only = count("board_only");
    let problems: Vec<Value> = items
        .iter()
        .filter(|i| i.status == "missing_file" || i.status == "no_model")
        .map(|i| {
            json!({
                "reference": i.reference,
                "package": i.package,
                "model": i.model,
                "status": i.status,
            })
        })
        .collect();
    let ok = missing_file == 0 && no_model == 0;
    json!({
        "ok": ok,
        "total": items.len(),
        "resolved": resolved,
        "missing_file": missing_file,
        "no_model": no_model,
        "board_only": board_only,
        "problems": problems,
    })
}

/// Locate the bundled sEDA-Routing executable. Search order: explicit override,
/// `SEDA_ROUTING_BIN` (legacy `SPCB_BIN`), next to `seda`, the embedded
/// `sEDA-Routing/` workspace (repo `target/{release,debug}` and sibling workspaces,
/// including legacy `sPCB-Routing/`), current directory, then `PATH`. The new
/// `seda-routing` binary is preferred over the legacy `spcb` binary everywhere.
pub(crate) fn find_routing_bin(override_path: Option<&Path>) -> Option<PathBuf> {
    fn scan_workspace(base: &Path, exe_names: &[&str; 2]) -> Option<PathBuf> {
        for exe_name in exe_names {
            for profile in ["release", "debug"] {
                let p = base.join("target").join(profile).join(exe_name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }
    if let Some(p) = override_path {
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    for var in ["SEDA_ROUTING_BIN", "SPCB_BIN"] {
        if let Ok(v) = std::env::var(var) {
            let p = PathBuf::from(v.trim());
            if !v.trim().is_empty() && p.is_file() {
                return Some(p);
            }
        }
    }
    let exe_names: [&str; 2] = if cfg!(windows) {
        ["seda-routing.exe", "spcb.exe"]
    } else {
        ["seda-routing", "spcb"]
    };
    let project_dirs = ["sEDA-Routing", "sPCB-Routing"];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Same directory next to seda (release package / installer).
            for exe_name in exe_names {
                let sibling = dir.join(exe_name);
                if sibling.is_file() {
                    return Some(sibling);
                }
            }
        }
    }
    // Workspace roots to scan, most specific first. The embedded `sEDA-Routing/`
    // workspace is preferred over the legacy `sPCB-Routing/` in every root.
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Installed layout: <repo>/dist/seda.exe or <repo>/bin/seda.exe -> <repo>.
            if let Some(parent) = dir.parent() {
                roots.push(parent.to_path_buf());
            }
            // Cargo layout: <repo>/target/debug|release/seda.exe -> <repo>.
            if let Some(repo_root) = dir.parent().and_then(|p| p.parent()) {
                if repo_root != dir {
                    roots.push(repo_root.to_path_buf());
                }
            }
            // Sibling workspace (e.g. C:\\MCP\\sEDA + C:\\MCP\\sEDA-Routing).
            if let Some(parent) = dir.parent() {
                if let Some(sibling_root) = parent.parent() {
                    roots.push(sibling_root.to_path_buf());
                }
            }
        }
    }
    if let Ok(cur) = std::env::current_dir() {
        roots.push(cur.clone());
        if let Some(parent) = cur.parent() {
            roots.push(parent.to_path_buf());
        }
    }
    for project_dir in project_dirs {
        for root in &roots {
            if let Some(p) = scan_workspace(&root.join(project_dir), &exe_names) {
                return Some(p);
            }
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for exe_name in exe_names {
            for dir in std::env::split_paths(&path_var) {
                let p = dir.join(exe_name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub(crate) fn find_kicad_cli() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "kicad-cli.exe" } else { "kicad-cli" };
    let mut candidates = Vec::new();
    if let Ok(v) = std::env::var("KICAD_CLI") {
        if !v.trim().is_empty() {
            candidates.push(PathBuf::from(v.trim()));
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join(exe));
        }
    }
    if cfg!(windows) {
        let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
        let root = Path::new(&pf).join("KiCad");
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            let version_key = |p: &Path| -> (u64, u64) {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let mut it = name.split(|c: char| !c.is_ascii_digit());
                let a = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                let b = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                (a, b)
            };
            dirs.sort_by(|a, b| version_key(b).cmp(&version_key(a)));
            for d in dirs {
                candidates.push(d.join("bin").join(exe));
            }
        }
    }
    for p in [
        "/usr/bin/kicad-cli",
        "/usr/local/bin/kicad-cli",
        "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli",
    ] {
        candidates.push(PathBuf::from(p));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn cmd_doctor(project: &Path) -> Result<i32, String> {
    let routing_bin = find_routing_bin(None);
    let kicad = find_kicad_cli();
    let project_info = match load_project(project) {
        Ok(ctx) => json!({
            "loaded": true,
            "dir": ctx.dir,
            "native": ctx.native_path,
            "name": ctx.project.name,
            "revision": ctx.project.revision,
        }),
        Err(e) => json!({"loaded": false, "error": e}),
    };
    let ai_info = match load_project(project) {
        Ok(ctx) => ai::doctor_summary(&ctx.dir),
        Err(_) => ai::doctor_summary(project),
    };
    let value = json!({
        "ok": true,
        "name": "sEDA",
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "native_schema": seda_core::SCHEMA_VERSION,
        "project": project_info,
        "routing_bin": routing_bin.as_ref().map(|p| p.to_string_lossy().to_string()),
        "kicad_cli": kicad.as_ref().map(|p| p.to_string_lossy().to_string()),
        "kicad_optional": true,
        "capabilities": {
            "schematic": true,
            "erc": true,
            "bom": true,
            "pcb_cad": true,
            "native_project": true,
            "kicad_compatible_export": ["kicad_pcb", "kicad_sch", "kicad_pro"],
            "gerber": true,
            "excellon": true,
            "routing": routing_bin.is_some(),
            "mcp": true,
            "web_editor": true,
            "ai_assistant": true,
            "skills": true,
            "self_update": true,
            "cross_platform": ["windows", "macos", "linux"]
        },
        "update_url": update::default_update_url(),
        "ai": ai_info,
        "env": {
            "SEDA_HOME": std::env::var("SEDA_HOME").ok(),
            "SEDA_ROUTING_BIN": std::env::var("SEDA_ROUTING_BIN").ok(),
            "KICAD_CLI": std::env::var("KICAD_CLI").ok(),
            "SEDA_AI_BASE_URL": std::env::var("SEDA_AI_BASE_URL").ok(),
            "SEDA_AI_MODEL": std::env::var("SEDA_AI_MODEL").ok(),
            "SEDA_UPDATE_URL": std::env::var("SEDA_UPDATE_URL").ok(),
            "SEDA_AI_API_KEY_SET": !std::env::var("SEDA_AI_API_KEY").unwrap_or_default().trim().is_empty(),
        }
    });
    print_json(&value)?;
    Ok(0)
}

/// Create a new project directory (native JSON + mirrors + derived outputs) and return its
/// loaded context and save report. Used by `seda new` and the no-argument launcher.
fn new_project_ctx(
    dir: &Path,
    name: Option<&str>,
    layers: usize,
    width: f64,
    height: f64,
) -> Result<(ProjectCtx, SaveReport), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    // reject if a project already exists
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.path()
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.ends_with(".seda.json"))
                .unwrap_or(false)
            {
                return Err(format!("project already exists in {}", dir.display()));
            }
        }
    }
    let name = name.map(|s| s.to_string()).unwrap_or_else(|| {
        dir.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project")
            .to_string()
    });
    if name.trim().is_empty() {
        return Err("project name must not be empty".into());
    }
    let mut project = Project::new(&name);
    project.board.set_copper_count(layers)?;
    set_outline_rect(&mut project, 0.0, 0.0, width, height)?;
    project.notes.push("Created by sEDA".into());
    let stem = safe_stem(&name);
    let native_path = dir.join(format!("{stem}.seda.json"));
    std::fs::create_dir_all(dir.join(".seda").join("skills"))
        .map_err(|e| format!("cannot create .seda/skills: {e}"))?;
    let mut ctx = ProjectCtx {
        dir: dir.to_path_buf(),
        native_path,
        project,
    };
    let report = save_project(&mut ctx)?;
    Ok((ctx, report))
}

fn cmd_new(args: NewArgs) -> Result<i32, String> {
    let (ctx, report) = new_project_ctx(
        &args.dir,
        args.name.as_deref(),
        args.layers,
        args.width,
        args.height,
    )?;
    print_json(&json!({
        "ok": true,
        "dir": ctx.dir,
        "name": ctx.project.name,
        "layers": ctx.project.board.copper_count(),
        "outline": ctx.project.board.outline,
        "save": report,
    }))?;
    Ok(0)
}

fn launcher_demo_dir() -> PathBuf {
    if let Some(h) = std::env::var_os("SEDA_HOME") {
        let p = PathBuf::from(h);
        if !p.as_os_str().is_empty() {
            return p.join("demo");
        }
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let p = PathBuf::from(profile);
        if !p.as_os_str().is_empty() {
            return p.join("sEDA").join("demo");
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = PathBuf::from(home);
        if !p.as_os_str().is_empty() {
            return p.join("sEDA").join("demo");
        }
    }
    std::env::temp_dir().join("sEDA").join("demo")
}

fn seda_server_on_port(port: u16) -> bool {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::time::Duration;
    let Ok(mut s) = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_millis(300),
    ) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_millis(400)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(400)));
    let req = format!("GET /api/health HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf);
    buf.contains("sEDA") && buf.contains("\"ok\":true")
}

/// Resolve the project directory for launcher / native-GUI startup: an existing project
/// at `project_path` (the current directory by default), otherwise a default demo project
/// under `SEDA_HOME/demo` (or `~/sEDA/demo`, 2 layers, 60 x 40 mm), created on first use.
pub fn resolve_launcher_project(project_path: &Path) -> Result<PathBuf, String> {
    if let Ok(ctx) = load_project(project_path) {
        return Ok(ctx.dir);
    }
    let dir = launcher_demo_dir();
    match load_project(&dir) {
        Ok(ctx) => Ok(ctx.dir),
        Err(_) => {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            let (ctx, _report) = new_project_ctx(&dir, Some("demo"), 2, 60.0, 40.0)?;
            Ok(ctx.dir)
        }
    }
}

/// No-argument launcher (double-click in Explorer): start the embedded Web editor for the
/// project in the current directory, or for a default demo project under `SEDA_HOME/demo`
/// (or `~/sEDA/demo`), creating it on first use, and open the default browser. If an sEDA
/// editor is already serving on the selected port, just open the browser at that URL.
fn cmd_launcher(project_path: &Path) -> Result<i32, String> {
    let dir = resolve_launcher_project(project_path)?;
    let host = "127.0.0.1";
    // Automation/test switch: suppress opening the default browser.
    let no_open = std::env::var_os("SEDA_LAUNCH_NO_OPEN").is_some();
    let mut port: u16 = std::env::var("SEDA_LAUNCH_PORT")
        .ok()
        .and_then(|v| v.trim().parse::<u16>().ok())
        .unwrap_or(8765);
    let first_port = port;
    // Reuse an sEDA editor already serving on any port in the launcher range (other local
    // services may occupy the first ports).
    let existing = (first_port..first_port.saturating_add(32)).find(|p| seda_server_on_port(*p));
    if let Some(existing_port) = existing {
        let url = format!("http://{host}:{existing_port}/");
        eprintln!("sEDA editor is already running: {url} (project: {})", dir.display());
        eprintln!("Close the existing editor console window to stop it.");
        if !no_open {
            serve::open_browser(&url);
        }
        print_json(&json!({"ok": true, "url": url, "project": dir, "existing": true}))?;
        return Ok(0);
    }
    loop {
        match std::net::TcpListener::bind((host, port)) {
            Ok(l) => {
                drop(l);
                break;
            }
            Err(_) if port < first_port.saturating_add(32) => port = port.saturating_add(1),
            Err(e) => return Err(format!("cannot bind {host}:{port}: {e}")),
        }
    }
    eprintln!(
        "sEDA launcher: opening Web editor for {} (close this console window to stop the server)",
        dir.display()
    );
    serve::cmd_serve(dir, host.to_string(), port, no_open)
}

fn cmd_import_kicad(args: ImportKicadArgs) -> Result<i32, String> {
    let report = kicad_import::import_pcb(
        &args.pcb,
        &args.dir,
        args.name,
        args.pro.as_deref(),
        args.sch.as_deref(),
        args.force,
    )?;
    print_json(&report)?;
    Ok(0)
}

fn cmd_import_kicad_sch(args: ImportKicadSchArgs) -> Result<i32, String> {
    let report = kicad_import::import_sch(&args.sch, &args.dir, args.name, args.force)?;
    print_json(&report)?;
    Ok(0)
}

fn cmd_info(project_path: &Path) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let netlist = extract_netlist(&ctx.project, &library);
    let erc = run_erc(&ctx.project, &library);
    let bom = build_bom(&ctx.project, &library, &BomOptions::default());
    let stem = safe_stem(&ctx.project.name);
    let value = json!({
        "ok": true,
        "name": ctx.project.name,
        "revision": ctx.project.revision,
        "dir": ctx.dir,
        "native_file": ctx.native_path,
        "kicad_files": {
            "pcb": ctx.dir.join(format!("{stem}.kicad_pcb")),
            "sch": ctx.dir.join(format!("{stem}.kicad_sch")),
            "pro": ctx.dir.join(format!("{stem}.kicad_pro")),
        },
        "board": board_summary(&ctx.project),
        "schematic": {
            "symbols": ctx.project.schematic.symbols.len(),
            "wires": ctx.project.schematic.wires.len(),
            "labels": ctx.project.schematic.labels.len(),
            "junctions": ctx.project.schematic.junctions.len(),
            "nets": netlist.nets.len(),
        },
        "erc": {"ok": erc.ok, "errors": erc.errors, "warnings": erc.warnings},
        "bom": {"rows": bom.rows.len(), "issues": bom.issues.len(), "errors": bom.errors},
        "applied_skills": ctx.project.applied_skills,
        "library_warnings": library.warnings,
    });
    print_json(&value)?;
    Ok(0)
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

fn library_for(project_path: &Path) -> Library {
    match load_project(project_path) {
        Ok(ctx) => Library::load_for_project(&ctx.dir, &ctx.project).unwrap_or_else(|e| {
            let mut lib = Library::builtin();
            lib.warnings.push(e);
            lib
        }),
        Err(_) => Library::builtin(),
    }
}

fn cmd_lib(project_path: &Path, args: LibArgs) -> Result<i32, String> {
    let library = library_for(project_path);
    match args.cmd {
        LibCmd::List { query } => {
            let parts: Vec<Value> = if let Some(q) = &query {
                library.search(q).into_iter().map(seda_library::part_summary).collect()
            } else {
                library.list().into_iter().map(seda_library::part_summary).collect()
            };
            print_json(&json!({"ok": true, "count": parts.len(), "parts": parts, "warnings": library.warnings}))?;
            Ok(0)
        }
        LibCmd::Search { query } => {
            let parts: Vec<Value> = library.search(&query).into_iter().map(seda_library::part_summary).collect();
            print_json(&json!({"ok": true, "query": query, "count": parts.len(), "parts": parts}))?;
            Ok(0)
        }
        LibCmd::Show { id } => {
            let part = library.get(&id).ok_or_else(|| format!("part '{id}' not found"))?;
            let origin = library.origin.get(&id).cloned().unwrap_or_default();
            let issues = seda_library::lint_part(part);
            print_json(&json!({"ok": true, "origin": origin, "part": part, "lint": issues}))?;
            Ok(0)
        }
        LibCmd::Lint { part } => {
            let issues: Vec<_> = if let Some(id) = &part {
                match library.get(id) {
                    Some(p) => seda_library::lint_part(p),
                    None => return Err(format!("part '{id}' not found")),
                }
            } else {
                library.lint()
            };
            let errors = issues.iter().filter(|i| i.severity == "error").count();
            print_json(&json!({
                "ok": errors == 0,
                "errors": errors,
                "warnings": issues.len() - errors,
                "issues": issues,
            }))?;
            Ok(if errors == 0 { 0 } else { 2 })
        }
        LibCmd::Add { file } => {
            let ctx = load_project(project_path)?;
            let text = seda_core::read_text_bom(&file)?;
            let mut part: PartDef = serde_json::from_str(&text)
                .map_err(|e| format!("invalid part file {}: {e}", file.display()))?;
            seda_library::Library::normalize_part(&mut part);
            let issues = seda_library::lint_part(&part);
            let errors = issues.iter().filter(|i| i.severity == "error").count();
            if errors > 0 {
                let messages: Vec<&str> = issues
                    .iter()
                    .filter(|i| i.severity == "error")
                    .map(|i| i.message.as_str())
                    .collect();
                return Err(format!("part failed lint: {}", messages.join("; ")));
            }
            let dir = ctx.dir.join("library");
            std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            let file_name = format!("{}.json", safe_stem(&part.id));
            let dest = dir.join(&file_name);
            let mut pretty = serde_json::to_string_pretty(&part).map_err(|e| e.to_string())?;
            pretty.push('\n');
            seda_core::write_text_atomic(&dest, &pretty)?;
            print_json(&json!({
                "ok": true,
                "part": seda_library::part_summary(&part),
                "file": dest,
                "lint": issues,
            }))?;
            Ok(0)
        }
        LibCmd::Prune => {
            let ctx = load_project(project_path)?;
            // Keep parts referenced by schematic symbols AND by board footprints
            // (board-only mechanical parts such as mounting holes are not in the schematic).
            let used: std::collections::BTreeSet<String> = ctx
                .project
                .schematic
                .symbols
                .iter()
                .map(|s| s.part_id.clone())
                .chain(
                    ctx.project
                        .board
                        .footprints
                        .iter()
                        .map(|f| f.part_id.clone()),
                )
                .collect();
            let dir = ctx.dir.join("library");
            let mut removed: Vec<String> = Vec::new();
            let mut kept_files = 0usize;
            if dir.is_dir() {
                let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                    .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
                    .collect();
                files.sort();
                for f in files {
                    let text = seda_core::read_text_bom(&f)?;
                    let value: serde_json::Value = serde_json::from_str(&text)
                        .map_err(|e| format!("invalid library JSON {}: {e}", f.display()))?;
                    let mut ids: Vec<String> = Vec::new();
                    if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                        ids.push(id.to_string());
                    } else if let Some(arr) = value.as_array() {
                        for v in arr {
                            if let Some(id) = v.get("id").and_then(|v| v.as_str()) {
                                ids.push(id.to_string());
                            }
                        }
                    } else if let Some(arr) = value.get("parts").and_then(|v| v.as_array()) {
                        for v in arr {
                            if let Some(id) = v.get("id").and_then(|v| v.as_str()) {
                                ids.push(id.to_string());
                            }
                        }
                    }
                    if !ids.is_empty() && ids.iter().all(|id| !used.contains(id)) {
                        std::fs::remove_file(&f)
                            .map_err(|e| format!("cannot remove {}: {e}", f.display()))?;
                        removed.extend(ids);
                    } else {
                        kept_files += 1;
                    }
                }
            }
            print_json(&json!({
                "ok": true,
                "dir": dir,
                "removed": removed,
                "kept_files": kept_files,
            }))?;
            Ok(0)
        }
        LibCmd::Verify {
            part,
            distributor,
            sku,
            mpn,
            stock,
            price,
            currency,
            url,
            note,
            file,
            online,
        } => {
            let ctx = load_project(project_path)?;
            let mut records: Vec<sourcing::SupplierRecord> = if let Some(file) = file {
                let text = seda_core::read_text_bom(&file)?;
                sourcing::parse_records_file(&text)?
            } else {
                let part = part.ok_or("lib verify requires --part or --file")?;
                let distributor = distributor.ok_or("lib verify requires --distributor or --file")?;
                let sku = sku.ok_or("lib verify requires --sku or --file")?;
                vec![sourcing::SupplierRecord {
                    part,
                    distributor,
                    sku,
                    mpn: mpn.unwrap_or_default(),
                    stock,
                    unit_price: price,
                    currency,
                    url: url.unwrap_or_default(),
                    note: note.unwrap_or_default(),
                }]
            };
            if online {
                let agent = online::http_agent(30);
                for rec in &mut records {
                    let code = online::normalize_lcsc_code(&rec.sku)
                        .or_else(|| online::normalize_lcsc_code(&rec.url));
                    let Some(code) = code else {
                        continue;
                    };
                    let dist = rec.distributor.trim().to_ascii_uppercase();
                    let lcsc_record = dist.contains("LCSC")
                        || dist.contains("JLCPCB")
                        || rec.sku.trim().eq_ignore_ascii_case(&code);
                    if !lcsc_record {
                        continue;
                    }
                    let live = online::lookup_lcsc_live(&agent, &code)?
                        .ok_or_else(|| {
                            format!(
                                "{}: LCSC code {code} not found in JLCPCB parts API",
                                rec.part
                            )
                        })?;
                    rec.stock = Some(live.stock);
                    if live.unit_price.is_some() {
                        rec.unit_price = live.unit_price;
                    }
                    rec.currency = "USD".into();
                    if rec.url.trim().is_empty() {
                        rec.url = live.url.clone();
                    }
                    if rec.mpn.trim().is_empty() {
                        rec.mpn = live.mpn.clone();
                    }
                    if rec.note.trim().is_empty() {
                        rec.note = format!(
                            "live stock/price via JLCPCB parts API (stock {}, {})",
                            live.stock, live.library_type
                        );
                    }
                }
            }
            let report = sourcing::verify_records(&ctx.dir, &ctx.project, &records)?;
            print_json(&report)?;
            Ok(0)
        }
        LibCmd::GenConnector {
            pitch,
            rows,
            pins,
            kind,
            id,
            out,
        } => {
            let report = generate_connector_part(
                project_path,
                pitch,
                rows,
                pins,
                &kind,
                id.as_deref(),
                out.as_deref(),
            )?;
            print_json(&report)?;
            Ok(0)
        }
        LibCmd::FetchModel {
            part,
            reference,
            lcsc,
            force,
            dry_run,
        } => {
            let mut ctx = load_project(project_path)?;
            let library = load_library(&ctx)?;
            let opts = online::FetchModelOptions {
                parts: part,
                references: reference,
                lcsc,
                force,
                dry_run,
            };
            let (mut report, changed) =
                online::fetch_easyeda_models(&mut ctx.project, &library, &ctx.dir, &opts)?;
            let ok = report.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if changed && !dry_run {
                let save = save_project(&mut ctx)?;
                if let Some(obj) = report.as_object_mut() {
                    obj.insert("save".into(), serde_json::to_value(&save).unwrap_or(Value::Null));
                }
            }
            print_json(&report)?;
            Ok(if ok { 0 } else { 2 })
        }
        LibCmd::StockCheck {
            part,
            update,
            strict,
        } => {
            let ctx = load_project(project_path)?;
            let library = load_library(&ctx)?;
            let opts = online::StockCheckOptions {
                parts: part,
                update,
                strict,
            };
            let report = online::stock_check(&ctx.project, &library, &ctx.dir, &opts)?;
            let ok = report.get("ok").and_then(Value::as_bool).unwrap_or(false);
            print_json(&report)?;
            Ok(if ok { 0 } else { 2 })
        }
    }
}

// ---------------------------------------------------------------------------
// Schematic
// ---------------------------------------------------------------------------

fn cmd_sch(project_path: &Path, args: SchArgs, no_save: bool) -> Result<i32, String> {
    let mut ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let mut result: Value;
    match args.cmd {
        SchCmd::Describe => {
            result = ops::schematic_describe(&ctx.project, &library);
            print_json(&result)?;
            return Ok(0);
        }
        SchCmd::Pins { reference } => {
            let pins: Vec<Value> = placed_pins(&ctx.project, &library)
                .into_iter()
                .filter(|p| reference.as_ref().map(|r| r == &p.reference).unwrap_or(true))
                .map(|p| {
                    json!({
                        "key": format!("{}.{}", p.reference, p.pin.number),
                        "reference": p.reference, "part_id": p.part_id,
                        "pin": p.pin.number, "name": p.pin.name,
                        "electrical_type": p.pin.electrical_type,
                        "x": p.pin.x, "y": p.pin.y,
                    })
                })
                .collect();
            print_json(&json!({"ok": true, "pins": pins}))?;
            return Ok(0);
        }
        SchCmd::AddPart {
            part,
            reference,
            value,
            footprint,
            x,
            y,
            rotation,
        } => {
            result = ops::add_part(
                &mut ctx.project,
                &library,
                &part,
                reference,
                value,
                footprint,
                x,
                y,
                rotation,
            )?;
        }
        SchCmd::Connect { from, to } => {
            result = ops::connect_pins(&mut ctx.project, &library, &from, &to)?;
        }
        SchCmd::Wire { points } => {
            let pts = ops::parse_points(&points)?;
            result = ops::add_wire(&mut ctx.project, pts)?;
        }
        SchCmd::AddLabel {
            name,
            at,
            at_pin,
            kind,
        } => {
            let spec = at_pin
                .or(at)
                .ok_or_else(|| "provide --at x,y or --at-pin REF.PIN".to_string())?;
            let point = ops::parse_at(&spec, &ctx.project, &library)?;
            let kind = ops::parse_label_kind(&kind)?;
            result = ops::add_label(&mut ctx.project, &name, point, kind)?;
        }
        SchCmd::AddJunction { at } => {
            let point = ops::parse_at(&at, &ctx.project, &library)?;
            result = ops::add_junction(&mut ctx.project, point)?;
        }
        SchCmd::AddNc { at } => {
            let point = ops::parse_at(&at, &ctx.project, &library)?;
            result = ops::add_no_connect(&mut ctx.project, point)?;
        }
        SchCmd::Move {
            reference,
            x,
            y,
            rotation,
        } => {
            result = ops::move_symbol(&mut ctx.project, &reference, x, y, rotation)?;
        }
        SchCmd::Set {
            reference,
            value,
            footprint,
            dnp,
            locked,
        } => {
            result = ops::set_symbol_field(
                &mut ctx.project,
                &library,
                &reference,
                value,
                footprint,
                dnp,
                locked,
            )?;
        }
        SchCmd::Render { out } => {
            let svg = render_schematic_svg(&ctx.project, &library);
            seda_core::write_text_atomic(&out, &svg)?;
            print_json(&json!({"ok": true, "out": out, "bytes": svg.len()}))?;
            return Ok(0);
        }
        SchCmd::Pdf { out } => {
            let bytes = schematic_pdf(&ctx.project, &library)?;
            write_bytes_file(&out, &bytes)?;
            print_json(&json!({"ok": true, "out": out, "paper": "A4 landscape", "bytes": bytes.len()}))?;
            return Ok(0);
        }
        SchCmd::Block(b) => match b.cmd {
            SchBlockCmd::Auto { no_layout, reset } => {
                result = seda_schematic::blocks::auto_blocks_with(&mut ctx.project, &library, !no_layout, reset);
            }
            SchBlockCmd::Add { name, refs, color } => {
                result = seda_schematic::blocks::add_block(&mut ctx.project, &library, &name, &refs, color.as_deref())?;
            }
            SchBlockCmd::Remove { name } => {
                result = seda_schematic::blocks::remove_block(&mut ctx.project, &name)?;
            }
            SchBlockCmd::Clear => {
                result = seda_schematic::blocks::clear_blocks(&mut ctx.project);
            }
        },
    }
    if let Some(save) = save_if_enabled(&mut ctx, no_save)? {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("saved".into(), json!(save.revision));
            obj.insert("files".into(), json!(save.files));
        }
    }
    print_json(&result)?;
    Ok(0)
}

fn cmd_erc(project_path: &Path) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let report = run_erc(&ctx.project, &library);
    print_json(&report)?;
    Ok(if report.ok { 0 } else { 2 })
}

fn cmd_netlist(project_path: &Path) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    print_json(&extract_netlist(&ctx.project, &library))?;
    Ok(0)
}

fn cmd_bom(project_path: &Path, args: BomArgs) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let report = build_bom(
        &ctx.project,
        &library,
        &BomOptions {
            require_verified: args.require_verified,
        },
    );
    let fmt = match &args.format {
        Some(f) => f.to_lowercase(),
        None => {
            if let Some(out) = &args.out {
                out.extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_lowercase())
                    .unwrap_or_else(|| "json".into())
            } else {
                "json".into()
            }
        }
    };
    if fmt == "xlsx" {
        let out = args.out.clone().unwrap_or_else(|| ctx.dir.join("out").join("bom.xlsx"));
        let bytes = bom_to_xlsx(&report)?;
        write_bytes_file(&out, &bytes)?;
        print_json(&json!({
            "ok": report.ok,
            "out": out,
            "format": "xlsx",
            "bytes": bytes.len(),
            "rows": report.rows.len(),
            "total_components": report.total_components,
            "errors": report.errors,
            "warnings": report.warnings,
            "issues": report.issues,
        }))?;
    } else if fmt == "jlc" {
        let text = bom_to_jlc_csv(&report);
        if let Some(out) = &args.out {
            seda_core::write_text_atomic(out, &text)?;
            print_json(&json!({
                "ok": report.ok,
                "out": out,
                "format": "jlc",
                "rows": text.lines().count().saturating_sub(1),
                "bytes": text.len(),
                "errors": report.errors,
                "warnings": report.warnings,
            }))?;
        } else {
            print!("{text}");
        }
    } else if let Some(out) = &args.out {
        let text = match fmt.as_str() {
            "csv" => bom_to_csv(&report),
            "md" | "markdown" => bom_to_markdown(&report),
            "json" => {
                let mut t = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
                t.push('\n');
                t
            }
            other => return Err(format!("unknown BOM format '{other}' (csv, json, md, xlsx, jlc)")),
        };
        seda_core::write_text_atomic(out, &text)?;
        print_json(&json!({
            "ok": report.ok,
            "out": out,
            "format": fmt,
            "rows": report.rows.len(),
            "total_components": report.total_components,
            "errors": report.errors,
            "warnings": report.warnings,
            "issues": report.issues,
        }))?;
    } else if fmt == "csv" {
        print!("{}", bom_to_csv(&report));
    } else if fmt == "md" || fmt == "markdown" {
        print!("{}", bom_to_markdown(&report));
    } else {
        print_json(&report)?;
    }
    Ok(if report.ok { 0 } else { 2 })
}

fn cmd_pos(project_path: &Path, args: PosArgs) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let jlc = match args.format.to_ascii_lowercase().as_str() {
        "jlc" | "jlcpcb" => true,
        "detailed" | "detail" | "cpl" | "pos" => false,
        other => return Err(format!("unknown POS format '{other}' (detailed, jlc)")),
    };
    let csv = pos_to_csv(&ctx.project, &library, jlc, args.smd_only);
    if let Some(out) = &args.out {
        write_bytes_file(out, csv.as_bytes())?;
        print_json(&json!({
            "ok": true,
            "out": out,
            "format": if jlc { "jlc" } else { "detailed" },
            "smd_only": args.smd_only,
            "rows": csv.lines().count().saturating_sub(1),
            "bytes": csv.len(),
        }))?;
    } else {
        print!("{csv}");
    }
    Ok(0)
}

// ---------------------------------------------------------------------------
// Board
// ---------------------------------------------------------------------------

fn set_rule_value(name: &str, val: Option<f64>, slot: &mut f64) -> Result<bool, String> {
    match val {
        Some(v) => {
            if !v.is_finite() || v < 0.0 {
                return Err(format!("{name} must be a finite non-negative number"));
            }
            *slot = v;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn parse_vec3_spec(spec: &str, flag: &str) -> Result<[f64; 3], String> {
    let vals: Vec<f64> = spec
        .split(',')
        .map(|s| s.trim().parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| format!("--{flag} must be three comma-separated numbers"))?;
    if vals.len() != 3 || vals.iter().any(|v| !v.is_finite()) {
        return Err(format!("--{flag} must be three finite numbers (x,y,z)"));
    }
    Ok([vals[0], vals[1], vals[2]])
}

fn cmd_board(project_path: &Path, args: BoardArgs, no_save: bool) -> Result<i32, String> {
    let mut ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let mut result: Value;
    match args.cmd {
        BoardCmd::Sync => {
            let mut report = sync_board(&mut ctx.project, &library);
            if !library.warnings.is_empty() {
                report.warnings.extend(library.warnings.clone());
            }
            mutation_save(&mut ctx, no_save)?;
            print_json(&json!({"ok": true, "sync": report, "saved": !no_save}))?;
            return Ok(0);
        }
        BoardCmd::Describe => {
            result = ops::board_describe(&ctx.project, &library);
            print_json(&result)?;
            return Ok(0);
        }
        BoardCmd::Stats => {
            print_json(&json!({"ok": true, "stats": board_stats(&ctx.project, &library)}))?;
            return Ok(0);
        }
        BoardCmd::Setup {
            outline,
            layers,
            thickness,
        } => {
            if let Some(spec) = &outline {
                let vals: Vec<f64> = spec
                    .split(',')
                    .map(|s| s.trim().parse::<f64>())
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| "outline expects x0,y0,x1,y1".to_string())?;
                if vals.len() != 4 {
                    return Err("outline expects x0,y0,x1,y1".into());
                }
                set_outline_rect(&mut ctx.project, vals[0], vals[1], vals[2], vals[3])?;
            }
            if let Some(n) = layers {
                set_copper_layers(&mut ctx.project, n)?;
            }
            if let Some(t) = thickness {
                if !(t.is_finite() && t > 0.0) {
                    return Err("thickness must be > 0".into());
                }
                ctx.project.board.thickness_mm = t;
            }
            result = json!({"ok": true, "outline": ctx.project.board.outline, "layers": ctx.project.board.copper_count(), "thickness_mm": ctx.project.board.thickness_mm});
        }
        BoardCmd::Move {
            reference,
            x,
            y,
            rotation,
            side,
            lock,
            unlock,
        } => {
            if lock && unlock {
                return Err("--lock and --unlock are mutually exclusive".into());
            }
            let side_enum = match side.as_deref() {
                Some(s) if s.eq_ignore_ascii_case("top") => Some(seda_core::Side::Top),
                Some(s) if s.eq_ignore_ascii_case("bottom") || s.eq_ignore_ascii_case("back") => {
                    Some(seda_core::Side::Bottom)
                }
                Some(other) => return Err(format!("unknown side '{other}' (top, bottom)")),
                None => None,
            };
            let locked = if lock { Some(true) } else if unlock { Some(false) } else { None };
            move_footprint(&mut ctx.project, &reference, x, y, rotation, side_enum, locked)?;
            result = json!({"ok": true, "reference": reference});
        }
        BoardCmd::Netclass { cmd } => match cmd {
            NetclassCmd::List => {
                print_json(&json!({"ok": true, "netclasses": ctx.project.netclasses}))?;
                return Ok(0);
            }
            NetclassCmd::Set {
                name,
                width,
                clearance,
                via_diameter,
                via_drill,
                nets,
                patterns,
                max_length,
                max_skew,
                impedance_ohm,
                impedance_tolerance_pct,
                max_current_a,
            } => {
                let split_csv = |value: Option<String>| {
                    value.map(|s| {
                        s.split(',')
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect::<Vec<_>>()
                    })
                };
                result = netclass::set_netclass(
                    &mut ctx.project,
                    &name,
                    width,
                    clearance,
                    via_diameter,
                    via_drill,
                    split_csv(nets),
                    split_csv(patterns),
                    max_length,
                    max_skew,
                    impedance_ohm,
                    impedance_tolerance_pct,
                    max_current_a,
                )?;
            }
            NetclassCmd::Remove { name } => {
                result = netclass::remove_netclass(&mut ctx.project, &name)?;
            }
        },
        BoardCmd::Waiver { cmd } => match cmd {
            WaiverCmd::List => {
                print_json(&json!({
                    "ok": true,
                    "count": ctx.project.drc_waivers.len(),
                    "waivers": ctx.project.drc_waivers,
                }))?;
                return Ok(0);
            }
            WaiverCmd::Add {
                check,
                contains,
                reason,
            } => {
                let check = check.trim().to_string();
                let contains = contains.trim().to_string();
                if check.is_empty() {
                    return Err("--check must not be empty (use '*' for any check)".into());
                }
                if contains.is_empty() {
                    return Err("--contains must not be empty".into());
                }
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
                result = json!({
                    "ok": true,
                    "id": id,
                    "waivers": ctx.project.drc_waivers,
                });
            }
            WaiverCmd::Remove { id } => {
                let before = ctx.project.drc_waivers.len();
                ctx.project.drc_waivers.retain(|w| w.id != id);
                if ctx.project.drc_waivers.len() == before {
                    return Err(format!("DRC waiver '{id}' not found"));
                }
                result = json!({
                    "ok": true,
                    "removed": id,
                    "waivers": ctx.project.drc_waivers,
                });
            }
        },
        BoardCmd::Rules {
            min_track_width,
            min_clearance,
            min_via_diameter,
            min_via_drill,
            hole_clearance,
            copper_edge_clearance,
            min_annular_ring,
            hole_to_board_edge,
            solder_mask_web,
            via_smd_clearance,
            silk_pad_clearance,
            tht_opposite_side_clearance,
            allow_via_in_pad,
            preset,
        } => {
            let mut rules = ctx.project.design_rules.clone();
            let mut changed = false;
            if let Some(preset) = preset.as_deref() {
                let key = preset.trim().to_ascii_lowercase();
                match key.as_str() {
                    "jlcpcb-2layer" | "jlc-2layer" => {
                        rules.min_track_width = 0.15;
                        rules.min_clearance = 0.15;
                        rules.min_via_diameter = 0.6;
                        rules.min_via_drill = 0.3;
                        rules.hole_clearance = 0.25;
                        rules.copper_edge_clearance = 0.3;
                        rules.min_annular_ring = 0.13;
                        rules.hole_to_board_edge = 0.3;
                        rules.solder_mask_web_mm = 0.1;
                        rules.via_smd_clearance_mm = 0.0;
                        rules.silk_pad_clearance_mm = 0.1;
                        rules.allow_via_in_pad = false;
                        rules.tht_opposite_side_clearance_mm = 0.0;
                    }
                    "jlcpcb-4layer" | "jlc-4layer" => {
                        rules.min_track_width = 0.10;
                        rules.min_clearance = 0.10;
                        rules.min_via_diameter = 0.4;
                        rules.min_via_drill = 0.2;
                        rules.hole_clearance = 0.25;
                        rules.copper_edge_clearance = 0.3;
                        rules.min_annular_ring = 0.10;
                        rules.hole_to_board_edge = 0.3;
                        rules.solder_mask_web_mm = 0.1;
                        rules.via_smd_clearance_mm = 0.0;
                        rules.silk_pad_clearance_mm = 0.10;
                        rules.allow_via_in_pad = false;
                        rules.tht_opposite_side_clearance_mm = 0.0;
                    }
                    "jlcpcb-advanced" | "jlc-advanced" => {
                        rules.min_track_width = 0.08;
                        rules.min_clearance = 0.08;
                        rules.min_via_diameter = 0.3;
                        rules.min_via_drill = 0.15;
                        rules.hole_clearance = 0.2;
                        rules.copper_edge_clearance = 0.25;
                        rules.min_annular_ring = 0.075;
                        rules.hole_to_board_edge = 0.3;
                        rules.solder_mask_web_mm = 0.08;
                        rules.via_smd_clearance_mm = 0.0;
                        rules.silk_pad_clearance_mm = 0.08;
                        rules.allow_via_in_pad = false;
                        rules.tht_opposite_side_clearance_mm = 0.0;
                    }
                    other => {
                        return Err(format!(
                            "unknown DFM preset '{other}' (jlcpcb-2layer, jlcpcb-4layer, jlcpcb-advanced)"
                        ));
                    }
                }
                changed = true;
            }
            changed |= set_rule_value("--min-track-width", min_track_width, &mut rules.min_track_width)?;
            changed |= set_rule_value("--min-clearance", min_clearance, &mut rules.min_clearance)?;
            changed |= set_rule_value("--min-via-diameter", min_via_diameter, &mut rules.min_via_diameter)?;
            changed |= set_rule_value("--min-via-drill", min_via_drill, &mut rules.min_via_drill)?;
            changed |= set_rule_value("--hole-clearance", hole_clearance, &mut rules.hole_clearance)?;
            changed |= set_rule_value(
                "--copper-edge-clearance",
                copper_edge_clearance,
                &mut rules.copper_edge_clearance,
            )?;
            changed |= set_rule_value("--min-annular-ring", min_annular_ring, &mut rules.min_annular_ring)?;
            changed |= set_rule_value("--hole-to-board-edge", hole_to_board_edge, &mut rules.hole_to_board_edge)?;
            changed |= set_rule_value("--solder-mask-web", solder_mask_web, &mut rules.solder_mask_web_mm)?;
            changed |= set_rule_value("--via-smd-clearance", via_smd_clearance, &mut rules.via_smd_clearance_mm)?;
            changed |= set_rule_value("--silk-pad-clearance", silk_pad_clearance, &mut rules.silk_pad_clearance_mm)?;
            changed |= set_rule_value(
                "--tht-opposite-side-clearance",
                tht_opposite_side_clearance,
                &mut rules.tht_opposite_side_clearance_mm,
            )?;
            if let Some(v) = allow_via_in_pad {
                if rules.allow_via_in_pad != v {
                    rules.allow_via_in_pad = v;
                    changed = true;
                }
            }
            if !changed {
                print_json(&json!({"ok": true, "design_rules": rules}))?;
                return Ok(0);
            }
            ctx.project.design_rules = rules;
            result = json!({"ok": true, "design_rules": ctx.project.design_rules});
        }
        BoardCmd::SilkClean { clearance } => {
            let clr = clearance.unwrap_or(0.1).max(0.0);
            let hidden =
                seda_cad::auto_hide_overlapping_silk_refs(&mut ctx.project, &library, clr);
            result = json!({
                "ok": true,
                "clearance_mm": clr,
                "hidden_count": hidden.len(),
                "hidden": hidden,
            });
        }
        BoardCmd::StitchVias {
            net,
            via_diameter,
            via_drill,
            width,
            clearance,
            max_vias,
        } => {
            result = stitch_plane_vias(
                &mut ctx.project,
                &library,
                &net,
                via_diameter,
                via_drill,
                width,
                clearance,
                max_vias,
            )?;
        }
        BoardCmd::RepairIslands {
            net,
            via_diameter,
            via_drill,
            width,
            max,
        } => {
            result = repair_isolated_islands(
                &mut ctx.project,
                &library,
                &net,
                via_diameter,
                via_drill,
                width,
                max,
            )?;
        }
        BoardCmd::Set {
            reference,
            value,
            mpn,
        } => {
            if value.is_none() && mpn.is_none() {
                return Err("board set requires --value and/or --mpn".into());
            }
            set_footprint_fields(&mut ctx.project, &reference, value.as_deref(), mpn.as_deref())?;
            result = json!({"ok": true, "reference": reference});
        }
        BoardCmd::SetModel {
            reference,
            model,
            offset,
            rotate,
            scale,
            clear,
            auto_align,
        } => {
            if clear
                && (model.is_some() || offset.is_some() || rotate.is_some() || scale.is_some() || auto_align)
            {
                return Err(
                    "--clear cannot be combined with --model/--offset/--rotate/--scale/--auto-align"
                        .into(),
                );
            }
            if auto_align && (offset.is_some() || rotate.is_some() || scale.is_some()) {
                return Err(
                    "--auto-align cannot be combined with --offset/--rotate/--scale (refine explicitly after auto-align)"
                        .into(),
                );
            }
            if !clear
                && !auto_align
                && model.is_none()
                && offset.is_none()
                && rotate.is_none()
                && scale.is_none()
            {
                return Err(
                    "board set-model requires --model, --offset, --rotate, --scale, --auto-align or --clear"
                        .into(),
                );
            }
            let offset = offset.as_deref().map(|s| parse_vec3_spec(s, "offset")).transpose()?;
            let rotation = rotate.as_deref().map(|s| parse_vec3_spec(s, "rotate")).transpose()?;
            let scale = scale.as_deref().map(|s| parse_vec3_spec(s, "scale")).transpose()?;
            // Apply model path first so --auto-align can resolve and load the mesh.
            set_footprint_model(
                &mut ctx.project,
                &reference,
                model.as_deref(),
                None,
                None,
                None,
                clear,
            )?;
            let mut auto_info = Value::Null;
            if auto_align {
                let (auto_rot, auto_off, info) = auto_align_footprint_model(
                    &ctx.project,
                    &library,
                    &ctx.dir,
                    &reference,
                )?;
                set_footprint_model(
                    &mut ctx.project,
                    &reference,
                    None,
                    Some(auto_off),
                    Some(auto_rot),
                    None,
                    false,
                )?;
                auto_info = info;
            } else if offset.is_some() || rotation.is_some() || scale.is_some() {
                set_footprint_model(
                    &mut ctx.project,
                    &reference,
                    None,
                    offset,
                    rotation,
                    scale,
                    false,
                )?;
            }
            let fp = ctx
                .project
                .board
                .footprints
                .iter()
                .find(|f| f.reference == reference)
                .ok_or_else(|| format!("footprint '{reference}' not found on board"))?;
            let scale_out = fp
                .model_scale_xyz
                .map(|s| vec![s[0], s[1], s[2]])
                .or_else(|| fp.model_scale.map(|s| vec![s, s, s]))
                .unwrap_or_else(|| vec![1.0, 1.0, 1.0]);
            result = json!({
                "ok": true,
                "reference": reference,
                "model": fp.model,
                "offset": fp.model_offset,
                "rotation": fp.model_rotation,
                "scale": scale_out,
                "auto_align": auto_info,
            });
        }
        BoardCmd::RemoveFootprint { reference } => {
            remove_footprint(&mut ctx.project, &reference)?;
            result = json!({"ok": true, "removed": reference});
        }
        BoardCmd::AddFootprint {
            part,
            reference,
            x,
            y,
            rotation,
            side,
            lock,
        } => {
            let side_enum = match side.as_deref() {
                Some(s) if s.eq_ignore_ascii_case("top") => Some(seda_core::Side::Top),
                Some(s) if s.eq_ignore_ascii_case("bottom") || s.eq_ignore_ascii_case("back") => {
                    Some(seda_core::Side::Bottom)
                }
                Some(other) => return Err(format!("unknown side '{other}' (top, bottom)")),
                None => None,
            };
            let reference = add_board_footprint(
                &mut ctx.project,
                &library,
                &part,
                reference.as_deref(),
                x,
                y,
                rotation,
                side_enum,
                lock,
            )?;
            result = json!({"ok": true, "reference": reference, "part_id": part, "board_only": true});
        }
        BoardCmd::AddTrack {
            net,
            layer,
            width,
            points,
        } => {
            let pts = ops::parse_points(&points)?;
            let id = add_track(&mut ctx.project, &net, &layer, width, pts)?;
            result = json!({"ok": true, "id": id, "net": net, "layer": layer});
        }
        BoardCmd::AddVia {
            net,
            x,
            y,
            diameter,
            drill,
        } => {
            let id = add_via(&mut ctx.project, &net, x, y, diameter, drill)?;
            result = json!({"ok": true, "id": id, "net": net});
        }
        BoardCmd::RemoveTrack { id } => {
            let removed = seda_cad::remove_track(&mut ctx.project, &id);
            if !removed {
                return Err(format!("track '{id}' not found"));
            }
            result = json!({"ok": true, "removed": id});
        }
        BoardCmd::RemoveVia { id } => {
            let removed = seda_cad::remove_via(&mut ctx.project, &id);
            if !removed {
                return Err(format!("via '{id}' not found"));
            }
            result = json!({"ok": true, "removed": id});
        }
        BoardCmd::AddZone {
            net,
            layers,
            polygon,
            keepout,
            clearance,
        } => {
            let layer_list: Vec<String> = layers
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if layer_list.is_empty() {
                return Err("--layers must list at least one copper layer".into());
            }
            let poly = ops::parse_points(&polygon)?;
            let id = add_zone(&mut ctx.project, &net, layer_list, keepout, clearance, poly)?;
            result = json!({"ok": true, "id": id});
        }
        BoardCmd::AddText {
            text,
            x,
            y,
            layer,
            size,
        } => {
            let id = add_board_text(&mut ctx.project, &text, x, y, layer.as_deref(), size)?;
            result = json!({"ok": true, "id": id});
        }
        BoardCmd::ImportPlan { placement, route } => {
            if placement.is_none() && route.is_none() {
                return Err("provide --placement and/or --route".into());
            }
            let report = import_routing_plans(
                &mut ctx.project,
                placement.as_deref(),
                route.as_deref(),
            )?;
            result = json!({"ok": true, "import": report});
        }
        BoardCmd::Check { strict } => {
            let report = run_drc(&ctx.project, &library);
            let fail = !report.ok || (strict && !report.warnings.is_empty());
            print_json(&report)?;
            return Ok(if fail { 2 } else { 0 });
        }
        BoardCmd::Render { out } => {
            let svg = render_board_svg(&ctx.project, &library);
            seda_core::write_text_atomic(&out, &svg)?;
            print_json(&json!({"ok": true, "out": out, "bytes": svg.len()}))?;
            return Ok(0);
        }
        BoardCmd::ModelCheck { verbose } => {
            let report = if verbose {
                model_check_verbose_report(&ctx.project, &library, ctx.dir.as_path())
            } else {
                model_check_report(&ctx.project, &library, ctx.dir.as_path())
            };
            let ok = report.get("ok").and_then(Value::as_bool).unwrap_or(false);
            print_json(&report)?;
            return Ok(if ok { 0 } else { 2 });
        }
        BoardCmd::Image {
            out,
            view,
            width,
            height,
            engine,
            yaw,
            pitch,
        } => {
            let default_yaw = 0.62_f32.to_degrees();
            let default_pitch = 0.92_f32.to_degrees();
            for (name, val) in [("yaw", yaw), ("pitch", pitch)] {
                if let Some(v) = val {
                    if !v.is_finite() {
                        return Err(format!("invalid --{name}: must be a finite angle in degrees"));
                    }
                }
            }
            let camera = if yaw.is_some() || pitch.is_some() {
                Some((
                    yaw.unwrap_or(default_yaw).to_radians(),
                    pitch.unwrap_or(default_pitch).to_radians(),
                ))
            } else {
                None
            };
            let (bytes, used_engine) = match view.to_lowercase().as_str() {
                "2d" | "top" => (board_png_2d(&ctx.project, &library, width, height)?, "native"),
                "3d" | "iso" | "isometric" => render3d::render_board_image_view(
                    &ctx.project,
                    &library,
                    ctx.dir.as_path(),
                    width,
                    height,
                    &engine,
                    camera,
                )?,
                other => return Err(format!("unknown image view '{other}' (2d, 3d)")),
            };
            write_bytes_file(&out, &bytes)?;
            let mut report = json!({
                "ok": true,
                "out": out,
                "view": view.to_lowercase(),
                "engine": used_engine,
                "width": width.clamp(64, 4096),
                "height": height.clamp(64, 4096),
                "bytes": bytes.len(),
            });
            if let Some((y, p)) = camera {
                report["yaw"] = json!(y.to_degrees());
                report["pitch"] = json!(p.to_degrees());
            }
            print_json(&report)?;
            return Ok(0);
        }
        BoardCmd::PlacementPdf { out } => {
            let bytes = placement_pdf(&ctx.project, &library)?;
            write_bytes_file(&out, &bytes)?;
            print_json(&json!({"ok": true, "out": out, "paper": "A4 landscape", "bytes": bytes.len()}))?;
            return Ok(0);
        }
        BoardCmd::Step {
            out,
            board_only,
            fuse_shapes,
            timestamp,
            copper,
            silkscreen,
            drill_holes,
        } => {
            let opts = StepOptions {
                board_only,
                fuse_shapes,
                timestamp: timestamp.clone(),
                include_copper: copper,
                include_silkscreen: silkscreen,
                drill_holes,
            };
            let report = board_step_with_options(&ctx.project, &library, Some(ctx.dir.as_path()), &opts);
            write_bytes_file(&out, report.step.as_bytes())?;
            print_json(&json!({
                "ok": true,
                "out": out,
                "format": "STEP AP214 (ISO-10303-21)",
                "bytes": report.step.len(),
                "solids": report.solids,
                "surfaces": report.surfaces,
                "components": report.components,
                "fuse_shapes": fuse_shapes,
                "copper": copper,
                "silkscreen": silkscreen,
                "drill_holes": drill_holes,
                "warnings": report.warnings,
            }))?;
            return Ok(0);
        }
    }
    if let Some(save) = save_if_enabled(&mut ctx, no_save)? {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("saved".into(), json!(save.revision));
            obj.insert("files".into(), json!(save.files));
        }
    }
    print_json(&result)?;
    Ok(0)
}

fn mutation_save(ctx: &mut ProjectCtx, no_save: bool) -> Result<Option<project::SaveReport>, String> {
    save_if_enabled(ctx, no_save)
}

// ---------------------------------------------------------------------------
// Skills
// ---------------------------------------------------------------------------

fn skill_summary(s: &seda_skills::SkillPack) -> Value {
    json!({
        "id": s.id,
        "version": s.version,
        "name": s.name,
        "description": s.description,
        "tags": s.tags,
        "applies_to": s.applies_to,
        "required_parts": s.parts.required.len(),
        "checks": s.checks.len(),
        "pcb": s.pcb,
    })
}

fn cmd_skill(project_path: &Path, args: SkillArgs) -> Result<i32, String> {
    let mut ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    match args.cmd {
        SkillCmd::List => {
            let builtin: Vec<Value> = builtin_skills().iter().map(skill_summary).collect();
            let idx = load_index(&ctx.dir)?;
            print_json(&json!({
                "ok": true,
                "builtin": builtin,
                "project_index": idx,
                "applied_skills": ctx.project.applied_skills,
            }))?;
            Ok(0)
        }
        SkillCmd::Show { id } => {
            let skill = if let Ok(local) = load_skill_file(&ctx.dir, &format!("{id}.json")) {
                local
            } else {
                builtin_skills()
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or_else(|| format!("skill '{id}' not found"))?
            };
            let errs = seda_skills::validate_skill(&skill);
            print_json(&json!({"ok": true, "skill": skill, "validation_errors": errs}))?;
            Ok(0)
        }
        SkillCmd::Add { file } => {
            let skill = add_skill_file(&ctx.dir, &mut ctx.project, &file)?;
            let save = save_project(&mut ctx)?;
            print_json(&json!({"ok": true, "skill": skill_summary(&skill), "saved": save.revision, "applied_skills": ctx.project.applied_skills}))?;
            Ok(0)
        }
        SkillCmd::Apply { id } => {
            let skill = apply_skill(&ctx.dir, &mut ctx.project, &id)?;
            let save = save_project(&mut ctx)?;
            print_json(&json!({"ok": true, "skill": skill_summary(&skill), "saved": save.revision, "applied_skills": ctx.project.applied_skills}))?;
            Ok(0)
        }
        SkillCmd::Disable { id } => {
            let found = disable_skill(&ctx.dir, &mut ctx.project, &id)?;
            let save = save_project(&mut ctx)?;
            print_json(&json!({"ok": true, "id": id, "found": found, "saved": save.revision}))?;
            Ok(0)
        }
        SkillCmd::Remove { id } => {
            let removed = remove_skill(&ctx.dir, &mut ctx.project, &id)?;
            let save = save_project(&mut ctx)?;
            print_json(&json!({"ok": true, "id": id, "removed": removed, "saved": save.revision}))?;
            Ok(0)
        }
        SkillCmd::Check => {
            let (skills, warnings) = load_enabled_skills(&ctx.dir, &ctx.project)?;
            let report = check_skills(&ctx.project, &library, &skills);
            print_json(&json!({
                "ok": report.ok,
                "errors": report.errors,
                "warnings": report.warnings,
                "results": report.results,
                "load_warnings": warnings,
                "enabled_skills": skills.iter().map(|s| format!("{}@{}", s.id, s.version)).collect::<Vec<_>>(),
            }))?;
            Ok(if report.ok { 0 } else { 2 })
        }
    }
}

// ---------------------------------------------------------------------------
// Routing via sEDA-Routing
// ---------------------------------------------------------------------------

fn parse_net_weight_args(entries: &[String]) -> Result<BTreeMap<String, f64>, String> {
    let mut map = BTreeMap::new();
    for entry in entries {
        let Some((net, weight)) = entry.rsplit_once('=') else {
            return Err(format!("invalid --net-weight '{entry}' (expected NET=WEIGHT)"));
        };
        let net = net.trim();
        if net.is_empty() {
            return Err(format!("invalid --net-weight '{entry}' (empty net name)"));
        }
        let weight: f64 = weight
            .trim()
            .parse()
            .map_err(|_| format!("invalid --net-weight '{entry}' (bad weight)"))?;
        if !(weight.is_finite() && weight > 0.0) {
            return Err(format!("invalid --net-weight '{entry}' (weight must be > 0)"));
        }
        map.insert(net.to_string(), weight);
    }
    Ok(map)
}

fn run_kicad_drc(kicad_cli: &Path, pcb: &Path) -> Result<Value, String> {
    let out_json = std::env::temp_dir().join(format!(
        "seda-drc-{}-{}.json",
        std::process::id(),
        seda_core::now_unix()
    ));
    let _ = std::fs::remove_file(&out_json);
    let output = Command::new(kicad_cli)
        .args(["pcb", "drc", "--format", "json", "-o"])
        .arg(&out_json)
        .arg(pcb)
        .output()
        .map_err(|e| format!("failed to run kicad-cli: {e}"))?;
    if !out_json.is_file() {
        return Err(format!(
            "kicad-cli pcb drc produced no JSON (exit {:?}): {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let text = std::fs::read_to_string(&out_json).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&out_json);
    let root: Value = serde_json::from_str(&text).map_err(|e| format!("invalid kicad DRC JSON: {e}"))?;
    let violations = root.get("violations").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut error_items = Vec::new();
    for v in &violations {
        let sev = v.get("severity").and_then(|s| s.as_str()).unwrap_or("");
        let desc = v.get("description").and_then(|s| s.as_str()).unwrap_or("");
        if sev.eq_ignore_ascii_case("error") {
            errors += 1;
        } else if sev.eq_ignore_ascii_case("warning") {
            warnings += 1;
        }
        if error_items.len() < 20 && sev.eq_ignore_ascii_case("error") {
            error_items.push(desc.to_string());
        }
    }
    let unconnected = root
        .get("unconnected_items")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let parity = root
        .get("schematic_parity")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    Ok(json!({
        "tool": "kicad-cli",
        "ok": errors == 0 && unconnected == 0 && parity == 0,
        "errors": errors,
        "warnings": warnings,
        "unconnected_items": unconnected,
        "schematic_parity_items": parity,
        "error_items": error_items,
    }))
}

/// Best-effort 3D model auto-align: center the model's XY bounding box on the footprint
/// pad bounding box and pick the 90-degree Z rotation whose aspect ratio best matches
/// the pad grid. Returns `(rotation [x,y,z], offset [x,y,z], info_json)`.
fn auto_align_footprint_model(
    project: &Project,
    library: &Library,
    base_dir: &Path,
    reference: &str,
) -> Result<([f64; 3], [f64; 3], Value), String> {
    let fp = project
        .board
        .footprints
        .iter()
        .find(|f| f.reference == reference)
        .ok_or_else(|| format!("footprint '{reference}' not found on board"))?;
    let tris = seda_export::load_footprint_model_triangles(project, library, Some(base_dir), reference)?;
    if tris.is_empty() {
        return Err(format!("3D model of '{reference}' has no triangles"));
    }
    let (mut minx, mut miny, mut maxx, mut maxy) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for t in &tris {
        for v in t {
            minx = minx.min(v[0] as f64);
            maxx = maxx.max(v[0] as f64);
            miny = miny.min(v[1] as f64);
            maxy = maxy.max(v[1] as f64);
        }
    }
    let (mut pminx, mut pminy, mut pmaxx, mut pmaxy) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut pad_count = 0usize;
    for pad in &fp.pads {
        pad_count += 1;
        let rot90 = (pad.rotation.abs() % 180.0 - 90.0).abs() < 1e-6;
        let (w, h) = if rot90 {
            (pad.height, pad.width)
        } else {
            (pad.width, pad.height)
        };
        pminx = pminx.min(pad.x - w / 2.0);
        pmaxx = pmaxx.max(pad.x + w / 2.0);
        pminy = pminy.min(pad.y - h / 2.0);
        pmaxy = pmaxy.max(pad.y + h / 2.0);
    }
    if pad_count == 0 {
        return Err(format!("footprint '{reference}' has no pads to align to"));
    }
    let (mcx, mcy) = ((minx + maxx) / 2.0, (miny + maxy) / 2.0);
    let (pcx, pcy) = ((pminx + pmaxx) / 2.0, (pminy + pmaxy) / 2.0);
    let mex = (maxx - minx).max(1e-6);
    let mey = (maxy - miny).max(1e-6);
    let pex = (pmaxx - pminx).max(1e-6);
    let pey = (pmaxy - pminy).max(1e-6);
    let pad_aspect = pex / pey;
    let mut best_angle = 0.0f64;
    let mut best_score = f64::INFINITY;
    for angle in [0.0f64, 90.0, 180.0, 270.0] {
        let quarter = (angle / 90.0).round() as i64 % 2 != 0;
        let (rex, rey) = if quarter { (mey, mex) } else { (mex, mey) };
        let score = (rex / rey - pad_aspect).abs() + angle * 1e-9;
        if score < best_score {
            best_score = score;
            best_angle = angle;
        }
    }
    let rcenter = seda_core::rotate_ccw(seda_core::Point2::new(mcx, mcy), best_angle);
    let offset = [pcx - rcenter.x, pcy - rcenter.y, 0.0];
    let info = json!({
        "method": "bbox_center_aspect",
        "rotation_deg": best_angle,
        "offset": offset,
        "model_bbox": [minx, miny, maxx, maxy],
        "pad_bbox": [pminx, pminy, pmaxx, pmaxy],
        "model_aspect": if (best_angle / 90.0).round() as i64 % 2 != 0 { mey / mex } else { mex / mey },
        "pad_aspect": pad_aspect,
        "warnings": [
            "Primary-axis THT leads that extend on opposite sides may need a manual 180-degree rotation override"
        ],
    });
    Ok(([0.0, 0.0, best_angle], offset, info))
}

fn set_route_arg(args: &mut Vec<String>, flag: &str, value: &str) {
    if let Some(i) = args.iter().position(|a| a == flag) {
        if i + 1 < args.len() {
            args[i + 1] = value.to_string();
        } else {
            args.push(value.to_string());
        }
    } else {
        args.push(flag.to_string());
        args.push(value.to_string());
    }
}

fn print_route_result(report: &Value, summary_only: bool) -> Result<(), String> {
    if !summary_only {
        return print_json(report);
    }
    let drc = report.get("drc");
    let failed_checks: Vec<String> = drc
        .and_then(|d| d.get("checks"))
        .and_then(Value::as_array)
        .map(|checks| {
            checks
                .iter()
                .filter(|c| c.get("ok").and_then(Value::as_bool) == Some(false))
                .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let compact = json!({
        "ok": report.get("ok"),
        "mode": report.get("mode"),
        "summary": report.get("summary"),
        "drc": {
            "ok": drc.and_then(|d| d.get("ok")).and_then(Value::as_bool),
            "errors": drc.and_then(|d| d.get("errors")).cloned().unwrap_or(json!(0)),
            "failed_checks": failed_checks,
        },
        "kicad_drc": report.get("kicad_drc"),
        "save_revision": report.get("save").and_then(|s| s.get("revision")).cloned().unwrap_or(Value::Null),
        "warnings": report.get("warnings"),
        "auto_retry": report.get("auto_retry").cloned().unwrap_or(json!([])),
        "repair_rounds": report.get("repair_rounds").cloned().unwrap_or(Value::Null),
        "repair_nets_added": report.get("repair_nets_added").cloned().unwrap_or(Value::Null),
    });
    print_json(&compact)
}

fn cmd_route(project_path: &Path, args: RouteArgs) -> Result<i32, String> {
    progress::enable(args.progress || args.optimize);
    progress::set_cancel_file(args.cancel_file.clone());
    progress::emit("prepare", "Preparing work board");
    progress::check_cancelled()?;
    let mut ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let routing_bin = find_routing_bin(args.routing_bin.as_deref())
        .ok_or_else(|| "seda-routing executable not found (set SEDA_ROUTING_BIN, --routing-bin, or build sEDA-Routing)".to_string())?;
    let allow_via_in_pad = ctx.project.design_rules.allow_via_in_pad;
    let (skills, skill_warnings) = load_enabled_skills(&ctx.dir, &ctx.project)?;
    let merged = merged_pcb(&skills);

    let stem = safe_stem(&ctx.project.name);
    let work_dir = ctx.dir.join("out").join("routing-work");
    let plans_dir = ctx.dir.join("out").join("plans");
    std::fs::create_dir_all(&work_dir).map_err(|e| format!("cannot create {}: {e}", work_dir.display()))?;
    std::fs::create_dir_all(&plans_dir).map_err(|e| format!("cannot create {}: {e}", plans_dir.display()))?;
    let work_pcb = work_dir.join(format!("{stem}.kicad_pcb"));
    let work_pro = work_dir.join(format!("{stem}.kicad_pro"));
    let mut warnings: Vec<String> = Vec::new();
    warnings.extend(skill_warnings);
    warnings.extend(write_kicad_pcb(&ctx.project, &library, &work_pcb, false)?);
    write_kicad_pro(&ctx.project, &work_pro, &stem)?;
    // Resolve sEDA netclasses (explicit + wildcard patterns + length/skew limits) into
    // explicit sEDA-Routing requirements: sEDA-Routing does not apply KiCad `netclass_patterns`.
    let req_path = work_dir.join(format!("{stem}.requirements.json"));
    let (req_value, req_summary) = route_req::build_routing_requirements(&ctx.project, &library);
    let mut req_text = serde_json::to_string_pretty(&req_value).map_err(|e| e.to_string())?;
    req_text.push('\n');
    std::fs::write(&req_path, req_text)
        .map_err(|e| format!("cannot write {}: {e}", req_path.display()))?;

    // Remove stale plan files so a failed routing run cannot import old data.
    for kind in ["route", "placement", "validation"] {
        let p = plans_dir.join(format!("{stem}.{kind}.json"));
        if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }

    // Merge net weights: project defaults -> enabled skills -> CLI overrides.
    let cli_weights = parse_net_weight_args(&args.net_weights)?;
    let mut net_weights = ctx.project.placement.net_weights.clone();
    for (k, v) in &merged.net_weights {
        net_weights.insert(k.clone(), *v);
    }
    for (k, v) in &cli_weights {
        net_weights.insert(k.clone(), *v);
    }

    let cli_overrides = route_opts::CliRouteOverrides {
        grid: args.grid,
        passes: args.passes,
        attempts: args.attempts,
        via_cost: args.via_cost,
        via_costs: args.via_costs.clone(),
        soft_penalty: args.soft_penalty,
        seed: args.seed,
        objective: args.objective.clone(),
        auto_neck_down: args.auto_neck_down,
        auto_neck_down_all: args.auto_neck_down_all,
        fine_retry: args.fine_retry,
        microvias: args.microvias,
        microvia_diameter: args.microvia_diameter,
        microvia_drill: args.microvia_drill,
        via_pairs: args.via_pairs.clone(),
        soft_pad_escape: args.soft_pad_escape,
        no_stitch_vias: args.no_stitch_vias,
        no_avoid_plane_voids: args.no_avoid_plane_voids,
        skip_zone_nets: args.skip_zone_nets,
        no_skip_existing: args.no_skip_existing,
        grids: args.grids.clone(),
        seeds: args.seeds.clone(),
        grid_offset_cells: args.grid_offset_cells.clone(),
        direction_penalty: args.direction_penalty,
        pth_transitions: args.pth_transitions,
        neck_down_width: args.neck_down_width,
        neck_down_all: args.neck_down_all,
        neck_caps: args.neck_caps.clone(),
        include_nets: args.include_nets.clone(),
        exclude_nets: args.exclude_nets.clone(),
    };
    let eff = route_opts::EffectiveRoute::resolve(
        &ctx.project.routing,
        &cli_overrides,
        merged.grid_mm,
        merged.route_passes,
        merged.via_cost,
    );
    let grid = eff.grid;
    let passes = eff.passes;
    let attempts = eff.attempts;
    let via_cost = eff.via_cost;
    let soft_penalty = eff.soft_penalty;
    let seed = eff.seed;
    if eff.neck_down_all && eff.neck_down_width.is_none() {
        return Err("--neck-down-all requires --neck-down-width W".into());
    }

    // Unified placement + routing (`--joint`): placement candidates scored by actual routing,
    // then routing-driven incremental refinement of movable footprints.
    if args.joint {
        let cfg = joint::JointConfig {
            routing_bin: routing_bin.clone(),
            work_dir: work_dir.clone(),
            plans_dir: plans_dir.clone(),
            stem: stem.clone(),
            grid,
            passes,
            attempts,
            seed,
            place_candidates: args.place_candidates.unwrap_or(2).max(1),
            place_iterations: args.place_iterations,
            refine_budget: args.refine.unwrap_or(6),
            via_cost,
            soft_penalty,
            net_weights: net_weights.clone(),
            fixed: merged.fixed.clone(),
            plane_layers: merged.plane_layers.clone(),
            auto_neck_down: eff.auto_neck_down,
            auto_neck_down_all: eff.auto_neck_down_all,
            microvias: eff.microvias,
            microvia_diameter: eff.microvia_diameter,
            microvia_drill: eff.microvia_drill,
            via_pairs: eff.via_pairs.clone(),
            soft_pad_escape: eff.soft_pad_escape,
            no_stitch_vias: eff.no_stitch_vias,
            no_avoid_plane_voids: eff.no_avoid_plane_voids,
            skip_zone_nets: eff.skip_zone_nets,
            objective: eff.objective.clone(),
            allow_via_in_pad,
        };
        let (mut report, joint_ok) = joint::run_joint(&mut ctx, &library, &cfg)?;
        let mut ok = joint_ok;
        let mut kicad_drc = Value::Null;
        if args.drc {
            if let Some(cli) = find_kicad_cli() {
                let pcb = ctx.dir.join(format!("{stem}.kicad_pcb"));
                match run_kicad_drc(&cli, &pcb) {
                    Ok(v) => {
                        ok = ok && v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                        kicad_drc = v;
                    }
                    Err(e) => {
                        ok = false;
                        kicad_drc = json!({"error": e});
                    }
                }
            } else {
                kicad_drc = json!({"skipped": "kicad-cli not found"});
            }
        }
        let final_metrics = report
            .get("final")
            .and_then(|f| f.get("metrics"))
            .cloned()
            .unwrap_or(Value::Null);
        let best_candidate = report
            .get("placement")
            .and_then(|p| p.get("best_candidate"))
            .cloned()
            .unwrap_or(Value::Null);
        let final_details: Vec<Value> = report
            .get("final")
            .and_then(|f| f.get("unrouted_details"))
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let final_unrouted: Vec<String> = final_details
            .iter()
            .filter_map(|d| d.get("net").and_then(|n| n.as_str()).map(|s| s.to_string()))
            .collect();
        let joint_summary = json!({
            "mode": "joint",
            "tracks": final_metrics.get("tracks").cloned().unwrap_or(json!(0)),
            "vias": final_metrics.get("vias").cloned().unwrap_or(json!(0)),
            "length_mm": final_metrics.get("length_mm").cloned().unwrap_or(json!(0.0)),
            "unrouted_count": final_metrics.get("unrouted").cloned().unwrap_or(json!(0)),
            "unrouted_nets": final_unrouted,
            "unrouted_details": final_details,
            "best": best_candidate,
        });
        if let Some(o) = report.as_object_mut() {
            o.insert("ok".into(), json!(ok));
            o.insert("kicad_drc".into(), kicad_drc);
            o.insert("summary".into(), joint_summary);
        }
        print_route_result(&report, args.summary)?;
        return Ok(if ok { 0 } else { 2 });
    }

    // Incremental routing (`--incremental`): reroute only selected/footprint nets.
    if args.incremental {
        let nets: Vec<String> = if let Some(s) = &args.nets {
            incremental::parse_net_list(Some(s.as_str()))
        } else if let Some(r) = &args.footprint {
            let routed = incremental::routed_footprint_nets(&ctx.project, &library, r);
            if routed.is_empty() {
                incremental::footprint_net_names(&ctx.project, &library, r)
            } else {
                routed
            }
        } else {
            Vec::new()
        };
        if nets.is_empty() {
            return Err("route --incremental requires --nets \"A,B\" or --footprint REF with routed nets".into());
        }
        let cfg = incremental::IncrementalConfig {
            routing_bin: routing_bin.clone(),
            work_dir: work_dir.clone(),
            plans_dir: plans_dir.clone(),
            stem: stem.clone(),
            grid,
            passes,
            attempts,
            via_cost,
            soft_penalty,
            plane_layers: merged.plane_layers.clone(),
            objective: Some(eff.objective.clone()),
            rescue: eff.auto_neck_down,
            skip_zone_nets: eff.skip_zone_nets,
            auto_neck_down_all: eff.auto_neck_down_all,
            microvias: eff.microvias,
            microvia_diameter: eff.microvia_diameter,
            microvia_drill: eff.microvia_drill,
            via_pairs: eff.via_pairs.clone(),
            soft_pad_escape: eff.soft_pad_escape,
            no_stitch_vias: eff.no_stitch_vias,
            no_avoid_plane_voids: eff.no_avoid_plane_voids,
            allow_via_in_pad,
        };
        // Optional rip-up repair: when the incremental reroute is incomplete, find the nets
        // whose copper blocks the failed pads, add them to the reroute set and retry.
        let mut repair_rounds = 0usize;
        let mut repair_added: Vec<String> = Vec::new();
        let mut attempt_nets = nets.clone();
        let mut report =
            incremental::run_incremental_route(&mut ctx.project, &library, &cfg, &attempt_nets)?;
        if args.repair {
            for _round in 0..3 {
                let ok_now = report.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                if ok_now {
                    break;
                }
                let Some(plan) = report
                    .get("plan")
                    .and_then(|p| p.as_str())
                    .map(PathBuf::from)
                else {
                    break;
                };
                let exclude: std::collections::BTreeSet<String> =
                    attempt_nets.iter().cloned().collect();
                let blockers = incremental::blocking_nets_near_unrouted(&ctx.project, &plan, &exclude, 0.9);
                if blockers.is_empty() {
                    break;
                }
                for b in blockers {
                    if !attempt_nets.contains(&b) {
                        attempt_nets.push(b.clone());
                        repair_added.push(b);
                    }
                }
                repair_rounds += 1;
                report = incremental::run_incremental_route(
                    &mut ctx.project,
                    &library,
                    &cfg,
                    &attempt_nets,
                )?;
            }
        }
        progress::emit("import", "Saving and running DRC");
        progress::check_cancelled()?;
        let inc_ok = report.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        // Incomplete incremental plans are rejected before import; keep the project untouched.
        let save = if inc_ok {
            Some(save_project(&mut ctx)?)
        } else {
            None
        };
        let drc = run_drc(&ctx.project, &library);
        let mut ok = inc_ok && drc.ok;
        let mut kicad_drc = Value::Null;
        if args.drc {
            if let Some(cli) = find_kicad_cli() {
                let pcb = ctx.dir.join(format!("{stem}.kicad_pcb"));
                match run_kicad_drc(&cli, &pcb) {
                    Ok(v) => {
                        ok = ok && v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                        kicad_drc = v;
                    }
                    Err(e) => {
                        ok = false;
                        kicad_drc = json!({"error": e});
                    }
                }
            } else {
                kicad_drc = json!({"skipped": "kicad-cli not found"});
            }
        }
        let inc_details: Vec<Value> = report
            .get("unrouted_details")
            .and_then(|v| v.as_array().cloned())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                report
                    .get("plan")
                    .and_then(|p| p.as_str())
                    .map(PathBuf::from)
                    .and_then(|p| incremental::read_plan_unrouted_details(&p).ok())
            })
            .unwrap_or_default();
        let inc_unrouted: Vec<String> = report
            .get("imported")
            .and_then(|i| i.get("unrouted"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                inc_details
                    .iter()
                    .filter_map(|d| d.get("net").and_then(|n| n.as_str()).map(|s| s.to_string()))
                    .collect()
            });
        let inc_summary = json!({
            "mode": "incremental",
            "tracks": report.get("tracks").cloned().unwrap_or(json!(0)),
            "vias": report.get("vias").cloned().unwrap_or(json!(0)),
            "length_mm": report.get("length_mm").cloned().unwrap_or(json!(0.0)),
            "unrouted_count": report.get("unrouted").cloned().unwrap_or(json!(0)),
            "unrouted_nets": inc_unrouted,
            "unrouted_details": inc_details,
            "nets": report.get("nets").cloned().unwrap_or(json!([])),
        });
        if let Some(o) = report.as_object_mut() {
            o.insert("ok".into(), json!(ok));
            o.insert("mode".into(), json!("incremental"));
            o.insert("drc".into(), json!({"ok": drc.ok, "errors": drc.errors, "warnings": drc.warnings}));
            o.insert("kicad_drc".into(), kicad_drc);
            o.insert("save".into(), json!(save));
            o.insert("summary".into(), inc_summary);
            o.insert("repair_rounds".into(), json!(repair_rounds));
            o.insert("repair_nets_added".into(), json!(repair_added));
            o.insert("attempt_nets".into(), json!(attempt_nets));
        }
        print_route_result(&report, args.summary)?;
        return Ok(if ok { 0 } else { 2 });
    }

    // `--optimize --place`: run a placement-only sEDA-Routing plan first, import the
    // placement into the native board, re-export the work board and then run the
    // multi-strategy optimizer on the placed board.
    let mut placement_step: Option<Value> = None;
    if args.optimize && args.place {
        let place_dir = plans_dir.join("place");
        std::fs::create_dir_all(&place_dir)
            .map_err(|e| format!("cannot create {}: {e}", place_dir.display()))?;
        let place_plan = place_dir.join(format!("{stem}.placement.json"));
        if place_plan.is_file() {
            let _ = std::fs::remove_file(&place_plan);
        }
        let mut pargs: Vec<String> = vec![
            "plan".into(),
            work_pcb.to_string_lossy().to_string(),
            "--out-dir".into(),
            place_dir.to_string_lossy().to_string(),
            "--stage".into(),
            "place".into(),
            "--seed".into(),
            seed.to_string(),
        ];
        if let Some(g) = grid {
            pargs.extend(["--grid".into(), g.to_string()]);
        }
        if !merged.fixed.is_empty() {
            pargs.extend(["--fixed".into(), merged.fixed.join(",")]);
        }
        if !merged.plane_layers.is_empty() {
            pargs.extend(["--plane-layers".into(), merged.plane_layers.join(",")]);
        }
        for (net, weight) in &net_weights {
            pargs.extend(["--net-weight".into(), format!("{net}={weight}")]);
        }
        if allow_via_in_pad {
            pargs.push("--allow-via-in-pad".into());
        }
        progress::emit("place", "Placement step");
        let mut pcmd = Command::new(&routing_bin);
        pcmd.args(&pargs);
        let pout = progress::run_command(&mut pcmd)
            .map_err(|e| format!("failed to run seda-routing placement {}: {e}", routing_bin.display()))?;
        let pexit = pout.status.code().unwrap_or(1);
        let pstdout = String::from_utf8_lossy(&pout.stdout).to_string();
        let pstderr = String::from_utf8_lossy(&pout.stderr).trim().to_string();
        let psum: Option<Value> = serde_json::from_str(pstdout.trim()).ok();
        let mut pimport: Option<seda_cad::PlanImportReport> = None;
        if place_plan.is_file() {
            progress::check_cancelled()?;
            let rep = import_routing_plans(&mut ctx.project, Some(&place_plan), None)?;
            for w in &rep.warnings {
                warnings.push(format!("placement step: {w}"));
            }
            pimport = Some(rep);
            // Re-export the placed work board for the optimizer.
            warnings.extend(write_kicad_pcb(&ctx.project, &library, &work_pcb, false)?);
            write_kicad_pro(&ctx.project, &work_pro, &stem)?;
        }
        placement_step = Some(json!({
            "ok": place_plan.is_file(),
            "routing_exit_code": pexit,
            "routing_args": pargs,
            "routing_stderr": if pstderr.is_empty() { Value::Null } else { json!(pstderr) },
            "routing_summary": psum,
            "placement_plan": if place_plan.is_file() { Some(place_plan.clone()) } else { None },
            "import": pimport,
        }));
    }

    let mut routing_args: Vec<String> = Vec::new();
    let mut mode = "plan";
    if args.optimize {
        mode = if args.place { "optimize+place" } else { "optimize" };
        routing_args.push("optimize".into());
        routing_args.push(work_pcb.to_string_lossy().to_string());
        routing_args.extend(["--out-dir".into(), plans_dir.to_string_lossy().to_string()]);
        routing_args.extend(["--seed".into(), seed.to_string()]);
        routing_args.extend(["--objective".into(), eff.objective.clone()]);
        if let Some(g) = grid {
            routing_args.extend(["--grid".into(), g.to_string()]);
        }
        if let Some(p) = passes {
            routing_args.extend(["--passes".into(), p.to_string()]);
        }
        if let Some(a) = attempts {
            routing_args.extend(["--attempts".into(), a.to_string()]);
        }
        if let Some(nc) = &eff.neck_caps {
            routing_args.extend(["--neck-caps".into(), nc.clone()]);
        }
        if let Some(sp) = soft_penalty {
            routing_args.extend(["--soft-penalty".into(), sp.to_string()]);
        }
        if let Some(vcs) = &eff.via_costs {
            routing_args.extend(["--via-costs".into(), vcs.clone()]);
        } else if let Some(vc) = via_cost {
            routing_args.extend(["--via-cost".into(), vc.to_string()]);
        }
        eff.push_optimize_flags(&mut routing_args);
    } else {
        routing_args.push("plan".into());
        routing_args.push(work_pcb.to_string_lossy().to_string());
        routing_args.extend(["--out-dir".into(), plans_dir.to_string_lossy().to_string()]);
        routing_args.extend(["--stage".into(), if args.place { "all".into() } else { "route".into() }]);
        routing_args.extend(["--seed".into(), seed.to_string()]);
        if let Some(g) = grid {
            routing_args.extend(["--grid".into(), g.to_string()]);
        }
        if let Some(p) = passes {
            routing_args.extend(["--route-passes".into(), p.to_string()]);
        }
        if let Some(a) = attempts {
            routing_args.extend(["--attempts".into(), a.to_string()]);
        }
        if let Some(vc) = via_cost {
            routing_args.extend(["--via-cost".into(), vc.to_string()]);
        }
        if let Some(sp) = soft_penalty {
            routing_args.extend(["--soft-penalty".into(), sp.to_string()]);
        }
        eff.push_plan_flags(&mut routing_args);
    }
    if !merged.fixed.is_empty() {
        routing_args.extend(["--fixed".into(), merged.fixed.join(",")]);
    }
    if !merged.plane_layers.is_empty() {
        routing_args.extend(["--plane-layers".into(), merged.plane_layers.join(",")]);
    }
    if allow_via_in_pad {
        routing_args.push("--allow-via-in-pad".into());
    }
    routing_args.extend(["--requirements".into(), req_path.to_string_lossy().to_string()]);
    // `seda-routing optimize` is routing-only and does not take placement net weights.
    if !args.optimize {
        for (net, weight) in &net_weights {
            routing_args.extend(["--net-weight".into(), format!("{net}={weight}")]);
        }
    }

    progress::emit("route", "Routing board");
    let mut rcmd = Command::new(&routing_bin);
    rcmd.args(&routing_args);
    let output = progress::run_command(&mut rcmd)
        .map_err(|e| format!("failed to run seda-routing {}: {e}", routing_bin.display()))?;
    let mut routing_exit = output.status.code().unwrap_or(1);
    let mut stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let mut stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let mut routing_summary: Option<Value> = serde_json::from_str(stdout.trim()).ok();
    let mut auto_retry: Vec<Value> = Vec::new();
    // Plan-mode auto retry: when only 1-2 nets remain unrouted, try alternate seeds and a
    // slightly finer grid automatically unless --no-auto-retry or --optimize is used.
    if !args.optimize && !args.no_auto_retry {
        let plan_path = plans_dir.join(format!("{stem}.route.json"));
        for attempt in 0..2usize {
            let unrouted_now = if plan_path.is_file() {
                incremental::read_plan_metrics(&plan_path)
                    .map(|m| m.unrouted)
                    .unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            if unrouted_now == 0 || unrouted_now > 2 {
                break;
            }
            let retry_seed = seed + attempt as u64 + 1;
            let retry_grid = if attempt == 1 {
                grid.map(|g| ((g * 0.75) * 1000.0).round() / 1000.0)
            } else {
                grid
            };
            let detail = format!(
                "Auto-retry {}/2: {} unrouted net(s), seed {}, grid {:?}",
                attempt + 1,
                unrouted_now,
                retry_seed,
                retry_grid
            );
            progress::emit("retry", &detail);
            set_route_arg(&mut routing_args, "--seed", &retry_seed.to_string());
            if let Some(g) = retry_grid {
                set_route_arg(&mut routing_args, "--grid", &g.to_string());
            }
            let _ = std::fs::remove_file(&plan_path);
            let mut retry_cmd = Command::new(&routing_bin);
            retry_cmd.args(&routing_args);
            let retry_out = progress::run_command(&mut retry_cmd)
                .map_err(|e| format!("failed to run seda-routing retry {}: {e}", routing_bin.display()))?;
            routing_exit = retry_out.status.code().unwrap_or(1);
            stdout = String::from_utf8_lossy(&retry_out.stdout).to_string();
            stderr = String::from_utf8_lossy(&retry_out.stderr).trim().to_string();
            routing_summary = serde_json::from_str(stdout.trim()).ok();
            let after = if plan_path.is_file() {
                incremental::read_plan_metrics(&plan_path)
                    .map(|m| m.unrouted)
                    .unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            auto_retry.push(json!({
                "attempt": attempt + 1,
                "before_unrouted": unrouted_now,
                "after_unrouted": after,
                "seed": retry_seed,
                "grid": retry_grid,
                "exit_code": routing_exit,
            }));
            if after == 0 {
                break;
            }
        }
    }

    progress::check_cancelled()?;
    progress::emit("import", "Importing route and running DRC");
    let route_path = plans_dir.join(format!("{stem}.route.json"));
    let placement_path = plans_dir.join(format!("{stem}.placement.json"));
    let mut import_report: Option<seda_cad::PlanImportReport> = None;
    if route_path.is_file() || placement_path.is_file() {
        let p = if placement_path.is_file() {
            Some(placement_path.as_path())
        } else {
            None
        };
        let r = if route_path.is_file() {
            Some(route_path.as_path())
        } else {
            None
        };
        progress::check_cancelled()?;
        let rep = import_routing_plans(&mut ctx.project, p, r)?;
        for w in &rep.warnings {
            warnings.push(w.clone());
        }
        import_report = Some(rep);
    }

    // Save native + KiCad with the imported placement/routes.
    progress::check_cancelled()?;
    let save = if route_path.is_file() || placement_path.is_file() {
        Some(save_project(&mut ctx)?)
    } else {
        None
    };
    let native_drc = if save.is_some() {
        let d = run_drc(&ctx.project, &library);
        Some(json!({
            "ok": d.ok,
            "errors": d.errors,
            "checks": d.checks.iter().map(|c| json!({"name": c.name, "ok": c.ok, "detail": c.detail})).collect::<Vec<_>>(),
            "warnings": d.warnings,
        }))
    } else {
        None
    };
    let mut kicad_drc = Value::Null;
    let mut kicad_ok = true;
    if args.drc {
        if let Some(cli) = find_kicad_cli() {
            let pcb = ctx.dir.join(format!("{stem}.kicad_pcb"));
            match run_kicad_drc(&cli, &pcb) {
                Ok(v) => {
                    kicad_ok = v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false);
                    kicad_drc = v;
                }
                Err(e) => {
                    kicad_drc = json!({"error": e});
                    kicad_ok = false;
                }
            }
        } else {
            kicad_drc = json!({"skipped": "kicad-cli not found"});
        }
    }

    let route_ok = route_path.is_file();
    let unrouted_empty = import_report
        .as_ref()
        .map(|r| r.unrouted.is_empty())
        .unwrap_or(false);
    let native_ok = native_drc
        .as_ref()
        .and_then(|d| d.get("ok").and_then(|x| x.as_bool()))
        .unwrap_or(false);
    let placement_ok = placement_step
        .as_ref()
        .map(|v| v.get("placement_plan").and_then(|x| x.as_str()).is_some())
        .unwrap_or(true);
    let ok = routing_exit == 0 && route_ok && unrouted_empty && native_ok && kicad_ok && placement_ok;
    let plan_metrics = if route_path.is_file() {
        incremental::read_plan_metrics(&route_path).ok()
    } else {
        None
    };
    let unrouted_nets: Vec<String> = import_report
        .as_ref()
        .map(|r| r.unrouted.clone())
        .unwrap_or_default();
    let unrouted_details: Vec<Value> = if route_path.is_file() {
        incremental::read_plan_unrouted_details(&route_path).unwrap_or_default()
    } else {
        Vec::new()
    };
    let best_name = routing_summary
        .as_ref()
        .and_then(|s| s.get("best"))
        .cloned()
        .unwrap_or(Value::Null);
    let summary = json!({
        "mode": mode,
        "tracks": plan_metrics.as_ref().map(|m| m.tracks).unwrap_or(0),
        "vias": plan_metrics.as_ref().map(|m| m.vias).unwrap_or(0),
        "length_mm": plan_metrics.as_ref().map(|m| (m.length_mm * 1000.0).round() / 1000.0).unwrap_or(0.0),
        "unrouted_count": plan_metrics.as_ref().map(|m| m.unrouted).unwrap_or(unrouted_nets.len()),
        "unrouted_nets": unrouted_nets,
        "unrouted_details": unrouted_details,
        "best": best_name,
    });
    let report = json!({
        "ok": ok,
        "mode": mode,
        "summary": summary,
        "routing_bin": routing_bin,
        "routing_args": routing_args,
        "routing_exit_code": routing_exit,
        "routing_stderr": if stderr.is_empty() { Value::Null } else { json!(stderr) },
        "routing_summary": routing_summary,
        "requirements": req_path,
        "requirements_summary": req_summary,
        "plans_dir": plans_dir,
        "route_plan": if route_path.is_file() { Some(route_path.clone()) } else { None },
        "placement_plan": if placement_path.is_file() { Some(placement_path.clone()) } else { None },
        "placement_step": placement_step,
        "import": import_report,
        "drc": native_drc,
        "kicad_drc": kicad_drc,
        "save": save,
        "warnings": warnings,
        "auto_retry": auto_retry,
    });
    print_route_result(&report, args.summary)?;
    Ok(if ok { 0 } else { 2 })
}

fn generate_connector_part(
    project_path: &Path,
    pitch: f64,
    rows: usize,
    pins: usize,
    kind: &str,
    id_arg: Option<&str>,
    out_arg: Option<&Path>,
) -> Result<Value, String> {
    if !(pitch.is_finite() && pitch >= 0.8 && pitch <= 3.0) {
        return Err("--pitch must be between 0.8 and 3.0 mm".into());
    }
    if rows != 1 && rows != 2 {
        return Err("--rows must be 1 or 2".into());
    }
    if pins < rows || pins % rows != 0 {
        return Err(format!("--pins {pins} must be a positive multiple of --rows {rows}"));
    }
    let cols = pins / rows;
    let kind_l = kind.trim().to_ascii_lowercase();
    if !matches!(kind_l.as_str(), "header" | "socket" | "generic") {
        return Err("--kind must be header, socket or generic".into());
    }
    let pitch_s = format!("{pitch:.2}");
    let default_id = format!("CONN_{}x{}_{}P_THT", rows, cols, pitch_s.replace('.', "p"));
    let id = id_arg.map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&default_id).to_string();
    let (pad_d, drill) = if pitch < 1.15 {
        (0.75, 0.45)
    } else if pitch < 1.8 {
        (0.95, 0.65)
    } else if pitch < 2.35 {
        (1.30, 0.90)
    } else {
        (1.70, 1.00)
    };
    let mut pads = Vec::new();
    let mut sym_pins = Vec::new();
    let row_dx = if rows == 2 { pick_pitch_offset(pitch) } else { 0.0 };
    let y0_sym = ((cols.saturating_sub(1)) as f64) * 2.54 / 2.0;
    for c in 0..cols {
        let y_pad = (c as f64 - (cols.saturating_sub(1) as f64) / 2.0) * pitch;
        let y_sym = y0_sym - c as f64 * 2.54;
        for r in 0..rows {
            let pin_no = if rows == 1 { c + 1 } else { c * 2 + r + 1 };
            let x_pad = if rows == 2 {
                if r == 0 { -row_dx } else { row_dx }
            } else {
                0.0
            };
            pads.push(json!({
                "number": pin_no.to_string(),
                "name": pin_no.to_string(),
                "x": x_pad,
                "y": y_pad,
                "width": pad_d,
                "height": pad_d,
                "shape": if pin_no == 1 { "round_rect" } else { "oval" },
                "smd": false,
                "drill_mm": drill,
                "plated": true,
                "layer": "top",
                "rotation": 0.0
            }));
            let (px, orient) = if rows == 2 {
                if r == 0 { (-12.7, 0.0) } else { (12.7, 180.0) }
            } else {
                (-10.16, 0.0)
            };
            sym_pins.push(json!({
                "number": pin_no.to_string(),
                "name": pin_no.to_string(),
                "electrical_type": "passive",
                "x": px,
                "y": y_sym,
                "length": 3.81,
                "orientation": orient
            }));
        }
    }
    let margin = 0.465;
    let half_x = if rows == 2 { row_dx } else { 0.0 } + pad_d / 2.0 + margin;
    let half_y = (cols.saturating_sub(1) as f64) / 2.0 * pitch + pad_d / 2.0 + margin;
    let body_w = if rows == 2 { pitch + pad_d } else { pad_d + 0.35 };
    let body_l = (cols.saturating_sub(1) as f64) * pitch + pad_d + 0.5;
    let sym_half_h = ((cols.saturating_sub(1) as f64) * 2.54 / 2.0 + 2.54).max(5.08);
    let sym_half_w = if rows == 2 { 6.35 } else { 5.08 };
    let footprint_id = format!("THT_{}x{}_{}mm", rows, cols, pitch_s);
    let package = format!("THT-{}x{}-P{}mm", rows, cols, pitch_s);
    let mut model = Value::Null;
    if (pitch - 1.25).abs() < 1e-6 && matches!(kind_l.as_str(), "header" | "socket") {
        if rows == 1 && cols == 6 {
            model = json!(format!("libs/3dmodels/b2b_1x6_p1.25mm_{kind_l}.step"));
        } else if rows == 2 && cols == 3 {
            model = json!(format!("libs/3dmodels/b2b_2x3_p1.25mm_{kind_l}.step"));
        }
    }
    let name = if kind_l == "generic" {
        format!("THT connector {}x{} P{}mm", rows, cols, pitch_s)
    } else {
        format!("THT {} {}x{} P{}mm", kind_l, rows, cols, pitch_s)
    };
    let part = json!({
        "schema": "seda-part/1",
        "id": id,
        "name": name,
        "category": "Connector",
        "description": format!("Parametric {} THT connector, {}x{}, {} mm pitch, {}-pin generated by `seda lib gen-connector`", kind_l, rows, cols, pitch_s, pins),
        "mpn": "",
        "manufacturer": "",
        "datasheet": "",
        "lifecycle": "",
        "ref_prefix": "J",
        "in_bom": true,
        "on_board": true,
        "tags": ["connector", "tht", format!("{}x{}", rows, cols), format!("{}mm", pitch_s), kind_l],
        "symbol": {
            "body_rect": [-sym_half_w, -sym_half_h, sym_half_w, sym_half_h],
            "units": 1,
            "pins": sym_pins
        },
        "footprints": [{
            "id": footprint_id,
            "package": package,
            "description": format!("{}x{} THT {} mm pitch, {:.2} mm pad / {:.2} mm drill", rows, cols, pitch_s, pad_d, drill),
            "default": true,
            "pads": pads,
            "courtyard": [
                {"x": -half_x, "y": -half_y}, {"x": half_x, "y": -half_y},
                {"x": half_x, "y": half_y}, {"x": -half_x, "y": half_y}
            ],
            "pin_map": {},
            "height_mm": 4.0,
            "body": {
                "kind": "header",
                "size_mm": [body_w, body_l, 4.0],
                "offset_mm": [0.0, 0.0],
                "pins": pins as u32
            },
            "model": model,
            "model_scale": null,
            "model_scale_xyz": null,
            "model_offset": [0.0, 0.0, 0.0],
            "model_rotation": [0.0, 0.0, 0.0],
            "placeholder": false
        }],
        "default_footprint": footprint_id,
        "electrical": {"voltage_max_v": null, "current_max_a": null, "power_w": null, "notes": []},
        "sourcing": [{
            "distributor": "TBD", "sku": "", "url": "", "stock": null, "unit_price": null,
            "currency": "", "verified": false,
            "note": format!("{}x{} {} mm THT connector - verify exact MPN, stock and price", rows, cols, pitch_s)
        }],
        "alternates": [],
        "notes": []
    });
    // Validate the generated part against the library schema parser via PartDef.
    let part_def: seda_core::PartDef = serde_json::from_value(part.clone())
        .map_err(|e| format!("generated connector part is invalid: {e}"))?;
    let issues = seda_library::lint_part(&part_def);
    let out_path = if let Some(p) = out_arg {
        p.to_path_buf()
    } else {
        let ctx = load_project(project_path)?;
        ctx.dir.join("library").join(format!("{}.json", part_def.id))
    };
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(&part).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&out_path, text).map_err(|e| format!("cannot write {}: {e}", out_path.display()))?;
    Ok(json!({
        "ok": true,
        "id": part_def.id,
        "out": out_path,
        "rows": rows,
        "cols": cols,
        "pins": pins,
        "pitch": pitch,
        "pad_mm": pad_d,
        "drill_mm": drill,
        "model": model,
        "lint": issues,
    }))
}

fn pick_pitch_offset(pitch: f64) -> f64 {
    pitch / 2.0
}

fn parse_isolated_zone_item(item: &str) -> Option<(String, String, usize, f64, f64)> {
    let rest = item.strip_prefix("zone '")?;
    let (net, rest) = rest.split_once("' on ")?;
    let (layer, rest) = rest.split_once(" region ")?;
    let (region_s, rest) = rest.split_once(" is isolated")?;
    let region = region_s.trim().parse::<usize>().ok()?;
    let (_, near) = rest.split_once(" near (")?;
    let xy = near.trim_end_matches(')');
    let (xs, ys) = xy.split_once(", ")?;
    Some((
        net.to_string(),
        layer.to_string(),
        region,
        xs.trim().parse().ok()?,
        ys.trim().parse().ok()?,
    ))
}

fn isolated_items_for_net(report: &seda_cad::DrcReport, net: &str) -> Vec<String> {
    report
        .checks
        .iter()
        .find(|c| c.name == "isolated_copper")
        .map(|c| {
            c.items
                .iter()
                .filter(|it| {
                    parse_isolated_zone_item(it)
                        .map(|(n, _, _, _, _)| n == net)
                        .unwrap_or(false)
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn failed_check_names(report: &seda_cad::DrcReport) -> std::collections::BTreeSet<String> {
    report
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.name.clone())
        .collect()
}

/// Repair isolated copper zone islands of `net`: search candidate via positions around each
/// island sample point, validate each candidate with native DRC, then connect the accepted
/// via to the nearest same-net copper with the first DRC-clean track found.
#[allow(clippy::too_many_arguments)]
fn repair_isolated_islands(
    project: &mut Project,
    library: &Library,
    net: &str,
    via_diameter: Option<f64>,
    via_drill: Option<f64>,
    width: Option<f64>,
    max_islands: Option<usize>,
) -> Result<Value, String> {
    let net = net.trim();
    if net.is_empty() {
        return Err("--net must not be empty".into());
    }
    let via_d = via_diameter.unwrap_or(0.4);
    let via_dr = via_drill.unwrap_or(0.2);
    let track_w = width.unwrap_or(0.15);
    let rules = project.design_rules.clone();
    if !(via_d.is_finite() && via_d > 0.0 && via_dr.is_finite() && via_dr > 0.0) {
        return Err("via diameter and drill must be positive numbers".into());
    }
    if via_d + 1e-9 < rules.min_via_diameter || via_dr + 1e-9 < rules.min_via_drill {
        return Err(format!(
            "via {:.2}/{:.2} mm is below design rules (min {:.2}/{:.2} mm)",
            via_d, via_dr, rules.min_via_diameter, rules.min_via_drill
        ));
    }
    if via_d - via_dr + 1e-9 < 2.0 * rules.min_annular_ring {
        return Err(format!(
            "via {:.2}/{:.2} mm violates min annular ring {:.3} mm",
            via_d, via_dr, rules.min_annular_ring
        ));
    }
    if track_w + 1e-9 < rules.min_track_width {
        return Err(format!(
            "track width {:.2} mm is below min track width {:.2} mm",
            track_w, rules.min_track_width
        ));
    }
    let max = max_islands.unwrap_or(20).max(1);
    let initial = seda_cad::run_drc(project, library);
    let initial_items = isolated_items_for_net(&initial, net);
    let mut repaired: Vec<Value> = Vec::new();
    let copper_count = project.board.copper_count();

    for _ in 0..max {
        let drc = seda_cad::run_drc(project, library);
        let items = isolated_items_for_net(&drc, net);
        if items.is_empty() {
            break;
        }
        let item = items[0].clone();
        let Some((_, layer, region, sx, sy)) = parse_isolated_zone_item(&item) else {
            break;
        };
        let baseline_fail = failed_check_names(&drc);
        let base_errors = drc.errors;
        let base_count = items.len();
        // Candidate via offsets around the island sample, nearest first.
        let mut offsets: Vec<(f64, f64, f64)> = Vec::new();
        let mut fy = -1.6f64;
        while fy <= 1.6001 {
            let mut fx = -1.6f64;
            while fx <= 1.6001 {
                offsets.push((fx, fy, (fx * fx + fy * fy).sqrt()));
                fx += 0.2;
            }
            fy += 0.2;
        }
        offsets.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
        let mut chosen_via: Option<(f64, f64, String)> = None;
        let mut trials = 0usize;
        for (dx, dy, _) in &offsets {
            if trials >= 60 {
                break;
            }
            let x = ((sx + dx) * 1000.0).round() / 1000.0;
            let y = ((sy + dy) * 1000.0).round() / 1000.0;
            let mut trial = project.clone();
            let Ok(via_id) = seda_cad::add_via(&mut trial, net, x, y, Some(via_d), Some(via_dr)) else {
                continue;
            };
            trials += 1;
            let r = seda_cad::run_drc(&trial, library);
            let now_items = isolated_items_for_net(&r, net);
            let fail = failed_check_names(&r);
            let new_fail = fail.difference(&baseline_fail).next().is_some();
            if now_items.len() < base_count && !new_fail && r.errors <= base_errors {
                chosen_via = Some((x, y, via_id));
                break;
            }
        }
        let Some((vx, vy, via_id)) = chosen_via else {
            return Err(format!(
                "could not find a DRC-clean stitching via for isolated {} island on {} near ({:.2}, {:.2})",
                net, layer, sx, sy
            ));
        };
        let via_pt = seda_core::Point2::new(vx, vy);
        // Find nearest same-net copper targets before adding the track.
        let mut targets: Vec<(f64, seda_core::Point2, Vec<usize>)> = Vec::new();
        for p in seda_cad::collect_pads(project, library) {
            if p.net != net {
                continue;
            }
            let d = seda_core::dist(via_pt, p.center);
            let layers = if p.smd { p.layers.clone() } else { (0..copper_count).collect() };
            targets.push((d, p.center, layers));
        }
        for v in &project.board.vias {
            if v.net != net || v.id == via_id {
                continue;
            }
            let c = seda_core::Point2::new(v.x, v.y);
            targets.push((seda_core::dist(via_pt, c), c, (0..copper_count).collect()));
        }
        for t in &project.board.tracks {
            if t.net != net {
                continue;
            }
            let pts = &t.points;
            for i in 0..pts.len() {
                let c = pts[i];
                targets.push((seda_core::dist(via_pt, c), c, vec![t.layer]));
                if i + 1 < pts.len() {
                    let mid = seda_core::Point2::new((pts[i].x + pts[i + 1].x) / 2.0, (pts[i].y + pts[i + 1].y) / 2.0);
                    targets.push((seda_core::dist(via_pt, mid), mid, vec![t.layer]));
                }
            }
        }
        targets.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        // Commit the via.
        seda_cad::add_via(project, net, vx, vy, Some(via_d), Some(via_dr))?;
        let after_via = seda_cad::run_drc(project, library);
        let after_via_fail = failed_check_names(&after_via);
        let after_via_items = isolated_items_for_net(&after_via, net).len();
        let mut chosen_track: Option<(String, String)> = None;
        if !after_via.ok {
            'targets: for (_, target, layers) in targets.iter().take(16) {
                for &li in layers {
                    let Some(lname) = project.board.layer_name(li).map(str::to_string) else {
                        continue;
                    };
                    let mut trial = project.clone();
                    if seda_cad::add_track(
                        &mut trial,
                        net,
                        &lname,
                        Some(track_w),
                        vec![via_pt, *target],
                    )
                    .is_err()
                    {
                        continue;
                    }
                    let r = seda_cad::run_drc(&trial, library);
                    let fail = failed_check_names(&r);
                    let new_fail = fail.difference(&after_via_fail).next().is_some();
                    let now_items = isolated_items_for_net(&r, net).len();
                    if !new_fail && r.errors <= after_via.errors && now_items <= after_via_items {
                        let tid = seda_cad::add_track(
                            project,
                            net,
                            &lname,
                            Some(track_w),
                            vec![via_pt, *target],
                        )?;
                        chosen_track = Some((tid, lname));
                        break 'targets;
                    }
                }
            }
        }
        repaired.push(json!({
            "item": item,
            "layer": layer,
            "region": region,
            "via_id": via_id,
            "via": [vx, vy],
            "track_id": chosen_track.as_ref().map(|t| t.0.clone()),
            "connected_track_layer": chosen_track.as_ref().map(|t| t.1.clone()),
        }));
    }
    let final_drc = seda_cad::run_drc(project, library);
    let remaining = isolated_items_for_net(&final_drc, net).len();
    Ok(json!({
        "ok": remaining == 0,
        "net": net,
        "islands_found": initial_items.len(),
        "repaired": repaired,
        "remaining": remaining,
    }))
}

/// Add dog-bone vias + short stubs next to SMD pads of `net` so pads can connect to inner or
/// bottom plane pours through the via. Candidate via positions are searched in rings around
/// each pad and validated against pads, tracks, vias, drilled holes, board edge, via-in-pad
/// (no overlap with any pad copper) and hole-clearance rules.
#[allow(clippy::too_many_arguments)]
fn stitch_plane_vias(
    project: &mut Project,
    library: &Library,
    net: &str,
    via_diameter: Option<f64>,
    via_drill: Option<f64>,
    width: Option<f64>,
    clearance: Option<f64>,
    max_vias: Option<usize>,
) -> Result<Value, String> {
    use seda_core::{
        dist, point_in_polygon, point_polygon_distance, point_seg_distance, seg_polygon_distance,
        seg_seg_distance, Point2,
    };
    let net = net.trim();
    if net.is_empty() {
        return Err("--net must not be empty".into());
    }
    let via_d = via_diameter.unwrap_or(0.4);
    let via_dr = via_drill.unwrap_or(0.2);
    let rules = project.design_rules.clone();
    if !(via_d.is_finite() && via_d > 0.0 && via_dr.is_finite() && via_dr > 0.0) {
        return Err("via diameter and drill must be positive numbers".into());
    }
    if via_d + 1e-9 < rules.min_via_diameter || via_dr + 1e-9 < rules.min_via_drill {
        return Err(format!(
            "via {:.2}/{:.2} mm is below design rules (min {:.2}/{:.2} mm)",
            via_d, via_dr, rules.min_via_diameter, rules.min_via_drill
        ));
    }
    if via_d - via_dr + 1e-9 < 2.0 * rules.min_annular_ring {
        return Err(format!(
            "via {:.2}/{:.2} mm violates min annular ring {:.3} mm",
            via_d, via_dr, rules.min_annular_ring
        ));
    }
    let stub_w = width.unwrap_or(0.2);
    if stub_w + 1e-9 < rules.min_track_width {
        return Err(format!(
            "stub width {:.2} mm is below min track width {:.2} mm",
            stub_w, rules.min_track_width
        ));
    }
    let clearance_for = |project: &Project, other: &str| -> f64 {
        clearance
            .unwrap_or(0.0)
            .max(project.netclass_for(net).clearance)
            .max(project.netclass_for(other).clearance)
            .max(project.design_rules.min_clearance)
    };
    let hole_clr = rules.hole_clearance.max(0.0);
    let edge_clr = rules.copper_edge_clearance.max(0.0);
    let bb = project.board.outline_bbox().unwrap_or([0.0, 0.0, 100.0, 100.0]);
    let copper_count = project.board.copper_count();
    let bottom_layer = copper_count.saturating_sub(1);
    let pads = seda_cad::collect_pads(project, library);
    let via_r = via_d / 2.0;
    let drill_r = via_dr / 2.0;
    let stub_hw = stub_w / 2.0;
    let seg_pad_distance = |a: Point2, b: Point2, p: &seda_cad::PadCopper| -> f64 {
        if p.is_circle {
            (point_seg_distance(p.center, a, b) - p.radius).max(0.0)
        } else if p.polygon.len() >= 3 {
            if point_in_polygon(a, &p.polygon) || point_in_polygon(b, &p.polygon) {
                0.0
            } else {
                seg_polygon_distance(a, b, &p.polygon)
            }
        } else {
            f64::INFINITY
        }
    };
    let targets: Vec<seda_cad::PadCopper> = pads
        .iter()
        .filter(|p| {
            p.smd
                && p.net == net
                && (p.layers.contains(&0) || p.layers.contains(&bottom_layer))
        })
        .cloned()
        .collect();
    let limit = max_vias.unwrap_or(0);
    let mut created: Vec<Value> = Vec::new();
    let mut skipped_existing = 0usize;
    let mut skipped_blocked = 0usize;
    for pad in &targets {
        if limit > 0 && created.len() >= limit {
            break;
        }
        let layer = if pad.layers.contains(&0) { 0usize } else { bottom_layer };
        if project
            .board
            .vias
            .iter()
            .any(|v| v.net == net && dist(Point2::new(v.x, v.y), pad.center) <= 0.9)
        {
            skipped_existing += 1;
            continue;
        }
        let pad_r = 0.5 * pad.width.max(pad.height);
        let mut chosen: Option<Point2> = None;
        'rings: for ring in 0..16 {
            let r = pad_r + 0.35 + ring as f64 * 0.08;
            for k in 0..24 {
                let ang = (k as f64) * std::f64::consts::TAU / 24.0;
                let x = ((pad.center.x + r * ang.cos()) / 0.05).round() * 0.05;
                let y = ((pad.center.y + r * ang.sin()) / 0.05).round() * 0.05;
                if x - via_r < bb[0] + edge_clr - 1e-9
                    || x + via_r > bb[2] - edge_clr + 1e-9
                    || y - via_r < bb[1] + edge_clr - 1e-9
                    || y + via_r > bb[3] - edge_clr + 1e-9
                {
                    continue;
                }
                let c = Point2::new(x, y);
                let mut ok = true;
                // Pads: no overlap with any pad copper (via-in-pad forbidden), clearances to other nets.
                for p in &pads {
                    let d = if p.is_circle {
                        (dist(c, p.center) - p.radius).max(0.0)
                    } else if p.polygon.len() >= 3 {
                        if point_in_polygon(c, &p.polygon) {
                            0.0
                        } else {
                            point_polygon_distance(c, &p.polygon)
                        }
                    } else {
                        continue;
                    };
                    if d < via_r + 0.03 {
                        ok = false;
                        break;
                    }
                    if p.net != net {
                        if d < via_r + clearance_for(project, &p.net)
                            || d < drill_r + hole_clr
                        {
                            ok = false;
                            break;
                        }
                    }
                    if !p.smd && p.drill_mm > 0.0 && p.net != net {
                        if dist(c, p.center) < drill_r + p.drill_mm / 2.0 + hole_clr {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                for t in &project.board.tracks {
                    if t.net == net {
                        continue;
                    }
                    let clr = clearance_for(project, &t.net);
                    let hw = t.width / 2.0;
                    for (a, b) in t.segments() {
                        let d = point_seg_distance(c, a, b) - hw;
                        if d < via_r + clr || d < drill_r + hole_clr {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                for v in &project.board.vias {
                    if v.net == net {
                        continue;
                    }
                    let d = dist(c, Point2::new(v.x, v.y));
                    if d < via_r + v.diameter / 2.0 + clearance_for(project, &v.net)
                        || d < drill_r + v.drill / 2.0 + hole_clr
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                // Stub track from pad centre to via.
                for p in &pads {
                    if p.net == net {
                        continue;
                    }
                    if seg_pad_distance(pad.center, c, p)
                        < stub_hw + clearance_for(project, &p.net)
                    {
                        ok = false;
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                for t in &project.board.tracks {
                    if t.net == net || t.layer != layer {
                        continue;
                    }
                    let clr = clearance_for(project, &t.net) + stub_hw + t.width / 2.0;
                    for (a, b) in t.segments() {
                        if seg_seg_distance(pad.center, c, a, b) < clr {
                            ok = false;
                            break;
                        }
                    }
                    if !ok {
                        break;
                    }
                }
                if !ok {
                    continue;
                }
                for v in &project.board.vias {
                    if v.net == net {
                        continue;
                    }
                    if point_seg_distance(Point2::new(v.x, v.y), pad.center, c)
                        < stub_hw + v.diameter / 2.0 + clearance_for(project, &v.net)
                    {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    chosen = Some(c);
                    break 'rings;
                }
            }
        }
        let Some(vc) = chosen else {
            skipped_blocked += 1;
            continue;
        };
        let layer_name = project
            .board
            .layer_name(layer)
            .unwrap_or("F.Cu")
            .to_string();
        let via_id = seda_cad::add_via(project, net, vc.x, vc.y, Some(via_d), Some(via_dr))?;
        let track_id = seda_cad::add_track(
            project,
            net,
            &layer_name,
            Some(stub_w),
            vec![pad.center, vc],
        )?;
        created.push(json!({
            "reference": pad.reference,
            "pad": pad.number,
            "via": via_id,
            "track": track_id,
            "x": vc.x,
            "y": vc.y,
            "layer": layer_name,
        }));
    }
    Ok(json!({
        "ok": true,
        "net": net,
        "via_diameter": via_d,
        "via_drill": via_dr,
        "stub_width": stub_w,
        "target_pads": targets.len(),
        "created_count": created.len(),
        "skipped_existing_via": skipped_existing,
        "skipped_blocked": skipped_blocked,
        "created": created,
    }))
}

// ---------------------------------------------------------------------------
// Firmware / behavior logic
// ---------------------------------------------------------------------------

fn cmd_firmware(project_path: &Path, args: FirmwareArgs, no_save: bool) -> Result<i32, String> {
    let mut ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    match args.cmd {
        FirmwareCmd::Describe => {
            let info = firmware::describe(&ctx.project, &library);
            print_json(&info)?;
            return Ok(0);
        }
        FirmwareCmd::Validate => {
            let v = firmware::validate_doc(&ctx.project, &library);
            let mut out = v.to_json();
            if let Some(o) = out.as_object_mut() {
                o.insert("firmware".into(), serde_json::to_value(&ctx.project.firmware).map_err(|e| e.to_string())?);
            }
            print_json(&out)?;
            return Ok(if v.ok() { 0 } else { 2 });
        }
        FirmwareCmd::Generate(a) => {
            let out_dir = a.out.unwrap_or_else(|| ctx.dir.join("firmware"));
            let report = firmware::generate(&ctx.project, &library, &ctx.project.firmware, &out_dir)?;
            print_json(&report)?;
            return Ok(0);
        }
        FirmwareCmd::Simulate(a) => {
            let mut inputs: std::collections::BTreeMap<String, Vec<u8>> = std::collections::BTreeMap::new();
            let mut steps = a.steps;
            if let Some(path) = &a.stimulus {
                let text = seda_core::read_text_bom(path)?;
                let v: Value = serde_json::from_str(&text).map_err(|e| format!("invalid stimulus file {}: {e}", path.display()))?;
                let (map_val, file_steps) = match v.get("inputs") {
                    Some(inner) => (inner.clone(), v.get("steps").and_then(|x| x.as_u64()).map(|x| x as usize)),
                    None => (v, None),
                };
                if steps.is_none() {
                    steps = file_steps;
                }
                let obj = map_val.as_object().ok_or("stimulus inputs must be an object of NAME -> [0,1,...]")?;
                for (name, arr) in obj {
                    let Some(items) = arr.as_array() else {
                        return Err(format!("stimulus for '{name}' must be an array of 0/1 levels"));
                    };
                    let mut levels: Vec<u8> = Vec::new();
                    for item in items {
                        match item {
                            Value::Bool(b) => levels.push(if *b { 1 } else { 0 }),
                            Value::Number(n) => levels.push(if n.as_u64().unwrap_or(0) != 0 { 1 } else { 0 }),
                            Value::String(t) => {
                                let b = match t.trim().to_ascii_lowercase().as_str() {
                                    "1" | "high" | "true" | "on" => true,
                                    "0" | "low" | "false" | "off" => false,
                                    _ => return Err(format!("invalid stimulus level '{t}' for '{name}'")),
                                };
                                levels.push(if b { 1 } else { 0 });
                            }
                            _ => return Err(format!("invalid stimulus level for '{name}'")),
                        }
                    }
                    inputs.insert(name.clone(), levels);
                }
            }
            for spec in &a.inputs {
                for (k, v) in firmware::parse_input_specs(std::slice::from_ref(spec))? {
                    inputs.insert(k, v);
                }
            }
            let report = firmware::simulate(&ctx.project.firmware, steps, &inputs)?;
            print_json(&report)?;
            return Ok(0);
        }
        FirmwareCmd::SetTarget(a) => {
            if let Some(r) = &a.target_ref {
                let r = r.trim();
                if !ctx.project.schematic.symbols.iter().any(|s| s.reference.eq_ignore_ascii_case(r)) {
                    return Err(format!("target symbol '{r}' not found in the schematic"));
                }
                let canonical = ctx
                    .project
                    .schematic
                    .symbols
                    .iter()
                    .find(|s| s.reference.eq_ignore_ascii_case(r))
                    .map(|s| s.reference.clone())
                    .unwrap_or_else(|| r.to_string());
                ctx.project.firmware.target = Some(canonical);
            }
            if let Some(l) = &a.language {
                let l = l.trim().to_ascii_lowercase();
                if !firmware::LANGUAGES.contains(&l.as_str()) {
                    return Err(format!("unknown language '{l}' (use arduino, c or micropython)"));
                }
                ctx.project.firmware.language = Some(l);
            }
            if let Some(n) = &a.name {
                ctx.project.firmware.name = Some(n.trim().to_string()).filter(|s| !s.is_empty());
            }
        }
        FirmwareCmd::AddSignal(a) => {
            let doc = &ctx.project.firmware;
            let name = a.name.trim().to_string();
            if let Some(pos) = doc.signals.iter().position(|s| s.name == name) {
                if !a.replace {
                    return Err(format!("signal '{name}' already exists (use --replace)"));
                }
                ctx.project.firmware.signals.remove(pos);
            }
            let direction = a.direction.as_deref().unwrap_or("output").trim().to_ascii_lowercase();
            let pin = a.pin.trim().to_string();
            let mut net = a.net.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            if net.is_none() {
                // Auto-fill the schematic net of the target's pin when not given.
                if let Some(target) = ctx.project.firmware.target.clone() {
                    net = firmware::target_pin_net(&ctx.project, &library, &target, &pin);
                }
            }
            ctx.project.firmware.signals.push(seda_core::FirmwareSignal {
                name,
                pin,
                net,
                direction: Some(direction),
                active_low: a.active_low,
                initial: Some(a.initial_high),
                comment: a.comment.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            });
        }
        FirmwareCmd::RemoveSignal(a) => {
            let name = a.name.trim();
            let before = ctx.project.firmware.signals.len();
            ctx.project.firmware.signals.retain(|s| s.name != name);
            if ctx.project.firmware.signals.len() == before {
                return Err(format!("signal '{name}' not found"));
            }
        }
        FirmwareCmd::AddBehavior(a) => {
            let actions = firmware::split_action_spec(&a.actions);
            if actions.is_empty() {
                return Err("--do must contain at least one action (e.g. \"LED = toggle\")".into());
            }
            ctx.project.firmware.behaviors.push(seda_core::FirmwareBehavior {
                name: a.name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                when: a.when.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                actions,
                comment: a.comment.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            });
        }
        FirmwareCmd::RemoveBehavior(a) => {
            let list = &mut ctx.project.firmware.behaviors;
            let pos = if let Some(name) = a.name.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                list.iter().position(|b| b.name.as_deref().map(|n| n == name).unwrap_or(false))
                    .ok_or_else(|| format!("behavior named '{name}' not found"))?
            } else if let Some(idx) = a.index {
                if idx == 0 || idx > list.len() {
                    return Err(format!("behavior index {idx} out of range (1..={})", list.len()));
                }
                idx - 1
            } else {
                return Err("remove-behavior requires --name or --index".into());
            };
            list.remove(pos);
        }
        FirmwareCmd::SetCode(a) => {
            let modes = [a.file.is_some(), a.text.is_some(), a.clear].iter().filter(|b| **b).count();
            if modes != 1 {
                return Err("set-code requires exactly one of --file, --text or --clear".into());
            }
            if a.clear {
                ctx.project.firmware.custom_code = None;
            } else if let Some(path) = &a.file {
                let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                ctx.project.firmware.custom_code = Some(text).filter(|s| !s.trim().is_empty());
            } else if let Some(text) = &a.text {
                ctx.project.firmware.custom_code = Some(text.clone()).filter(|s| !s.trim().is_empty());
            }
        }
    }
    let validation = firmware::validate_doc(&ctx.project, &library);
    let mut out = serde_json::json!({
        "ok": true,
        "firmware": ctx.project.firmware,
        "validation": validation.to_json(),
    });
    if !no_save {
        let save = save_project(&mut ctx)?;
        if let Some(o) = out.as_object_mut() {
            o.insert("saved".into(), serde_json::json!(save.revision));
        }
    }
    print_json(&out)?;
    Ok(0)
}

// ---------------------------------------------------------------------------
// Gerber
// ---------------------------------------------------------------------------

fn cmd_step_import(args: StepImportArgs) -> Result<i32, String> {
    let mesh = load_step_mesh(&args.file)?;
    let stem = args
        .file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("step_mesh");
    let mut mesh_out: Option<Value> = None;
    if let Some(out) = &args.out {
        let ext = out
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let (format, bytes) = if ext == "obj" {
            ("obj", mesh_to_obj(&mesh.triangles).into_bytes())
        } else {
            ("stl", mesh_to_ascii_stl(&mesh.triangles, stem).into_bytes())
        };
        write_bytes_file(out, &bytes)?;
        mesh_out = Some(json!({"out": out, "format": format, "bytes": bytes.len()}));
    }
    print_json(&json!({
        "ok": true,
        "file": args.file,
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
    }))?;
    Ok(0)
}

fn cmd_gerber(project_path: &Path, args: GerberArgs) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;
    let out = args.out.unwrap_or_else(|| ctx.dir.join("out").join("gerbers"));
    let opts = GerberOptions {
        zone_step_mm: args.zone_step.unwrap_or(0.25),
    };
    let report = export_gerber_with_options(&ctx.project, &library, &out, &opts)?;
    print_json(&report)?;
    Ok(if report.ok { 0 } else { 2 })
}

fn cmd_package(project_path: &Path, args: PackageArgs) -> Result<i32, String> {
    let ctx = load_project(project_path)?;
    let library = load_library(&ctx)?;

    // Manufacturing quality gate: never emit a release package from a DRC-failing board unless
    // the caller explicitly opts in (`--allow-drc-errors`); the manifest always records DRC.
    let drc = run_drc(&ctx.project, &library);
    let model_check = model_check_report(&ctx.project, &library, ctx.dir.as_path());
    let failed_checks: Vec<Value> = drc
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| {
            json!({
                "name": c.name,
                "detail": c.detail,
                "items": c.items.len(),
            })
        })
        .collect();
    let failed_names: Vec<String> = drc
        .checks
        .iter()
        .filter(|c| !c.ok)
        .map(|c| c.name.clone())
        .collect();
    let drc_summary = json!({
        "ok": drc.ok,
        "errors": drc.errors,
        "total_checks": drc.checks.len(),
        "failed_checks": failed_checks,
    });
    if !drc.ok && !args.allow_drc_errors {
        print_json(&json!({
            "ok": false,
            "error": format!(
                "native DRC failed: {} error(s) on {}; fix the board (or pass --allow-drc-errors to package with recorded DRC failures)",
                drc.errors,
                failed_names.join(", ")
            ),
            "drc": drc_summary,
        }))?;
        return Ok(2);
    }

    let out = args.out.unwrap_or_else(|| ctx.dir.join("out").join("package"));
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    if !drc.ok {
        warnings.push(format!(
            "native DRC failed ({} error(s): {}); package generated with --allow-drc-errors",
            drc.errors,
            failed_names.join(", ")
        ));
    }

    // 1. Gerbers + Excellon drills
    let gerber_dir = out.join("gerbers");
    let gopts = GerberOptions {
        zone_step_mm: args.zone_step.unwrap_or(0.25),
    };
    let gerber_report = export_gerber_with_options(&ctx.project, &library, &gerber_dir, &gopts)?;
    warnings.extend(gerber_report.warnings.clone());
    for p in gerber_report.files.values() {
        files.push(PathBuf::from(p));
    }

    // 2. BOM (detailed CSV, Excel, JLC CSV)
    let bom = build_bom(&ctx.project, &library, &BomOptions::default());
    let bom_csv = out.join("bom.csv");
    write_bytes_file(&bom_csv, bom_to_csv(&bom).as_bytes())?;
    let bom_xlsx = out.join("bom.xlsx");
    let xlsx = bom_to_xlsx(&bom)?;
    write_bytes_file(&bom_xlsx, &xlsx)?;
    let bom_jlc = out.join("bom_jlc.csv");
    write_bytes_file(&bom_jlc, bom_to_jlc_csv(&bom).as_bytes())?;
    files.extend([bom_csv, bom_xlsx, bom_jlc]);

    // 3. CPL / pick-and-place (detailed + JLC SMT)
    let cpl_csv = out.join("cpl.csv");
    write_bytes_file(&cpl_csv, pos_to_csv(&ctx.project, &library, false, false).as_bytes())?;
    let cpl_jlc = out.join("cpl_jlc.csv");
    write_bytes_file(&cpl_jlc, pos_to_csv(&ctx.project, &library, true, true).as_bytes())?;
    files.extend([cpl_csv, cpl_jlc]);

    // 4. PDF drawings
    let sch_pdf = out.join("schematic.pdf");
    write_bytes_file(&sch_pdf, &schematic_pdf(&ctx.project, &library)?)?;
    let place_pdf = out.join("placement.pdf");
    write_bytes_file(&place_pdf, &placement_pdf(&ctx.project, &library)?)?;
    files.extend([sch_pdf, place_pdf]);

    // 5. 2D / 3D PNG images
    let png2 = out.join("board_2d.png");
    write_bytes_file(&png2, &board_png_2d(&ctx.project, &library, 1200, 900)?)?;
    let png3 = out.join("board_3d.png");
    write_bytes_file(
        &png3,
        &board_png_3d_with_base(&ctx.project, &library, Some(ctx.dir.as_path()), 1200, 900)?,
    )?;
    files.extend([png2, png3]);

    // 6. Gerber archive for direct fab upload (stored ZIP, flat file names).
    let mut gerber_paths: Vec<PathBuf> = gerber_report
        .files
        .values()
        .map(PathBuf::from)
        .collect();
    gerber_paths.sort();
    let mut gz_entries: Vec<(String, Vec<u8>)> = Vec::new();
    for p in &gerber_paths {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let bytes = std::fs::read(p).map_err(|e| format!("cannot read {}: {e}", p.display()))?;
        gz_entries.push((name, bytes));
    }
    let gerbers_zip = out.join("gerbers.zip");
    let gz_bytes = deflated_zip(&gz_entries)?;
    write_bytes_file(&gerbers_zip, &gz_bytes)?;
    files.push(gerbers_zip.clone());
    let gz_count = gz_entries.len();

    // 7. Manifest with SHA-256 checksums
    let mut entries: Vec<Value> = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&out)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.to_string_lossy().to_string());
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        entries.push(json!({
            "path": rel,
            "bytes": bytes.len(),
            "sha256": seda_core::sha256_hex(&bytes),
        }));
    }
    let manifest = json!({
        "schema": "seda-package/1",
        "tool_version": env!("CARGO_PKG_VERSION"),
        "generated_unix": seda_core::now_unix(),
        "project": ctx.project.name,
        "revision": ctx.project.revision,
        "archives": {
            "gerbers": "gerbers.zip",
            "package": "package.zip",
        },
        "board": {
            "layers": ctx.project.board.copper_count(),
            "footprints": ctx.project.board.footprints.len(),
            "tracks": ctx.project.board.tracks.len(),
            "vias": ctx.project.board.vias.len(),
            "zones": ctx.project.board.zones.len(),
        },
        "bom_rows": bom.rows.len(),
        "bom_errors": bom.errors,
        "bom_warnings": bom.warnings,
        "drc": drc_summary,
        "model_check": model_check.clone(),
        "gerber": {
            "files": gerber_report.files.len(),
            "drills": gerber_report.drills,
            "copper_features": gerber_report.copper_features,
            "zones_filled": gerber_report.zones_filled,
            "zone_features": gerber_report.zone_features,
            "zone_step_mm": gerber_report.zone_step_mm,
        },
        "warnings": warnings,
        "files": entries,
    });
    let manifest_path = out.join("manifest.json");
    let manifest_bytes = {
        let mut s = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
        s.push('\n');
        s.into_bytes()
    };
    write_bytes_file(&manifest_path, &manifest_bytes)?;

    // 8. Complete archive (`package.zip`): every listed file (incl. gerbers.zip) + manifest.
    //    package.zip itself is intentionally not listed inside manifest.json (no self-hash).
    let mut pkg_entries: Vec<(String, Vec<u8>)> = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&out)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| path.to_string_lossy().to_string());
        let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        pkg_entries.push((rel, bytes));
    }
    pkg_entries.push(("manifest.json".to_string(), manifest_bytes));
    let package_zip = out.join("package.zip");
    let pkg_bytes = deflated_zip(&pkg_entries)?;
    write_bytes_file(&package_zip, &pkg_bytes)?;
    let pkg_count = pkg_entries.len();

    print_json(&json!({
        "ok": true,
        "out": out,
        "manifest": manifest_path,
        "gerbers_zip": gerbers_zip,
        "gerbers_zip_entries": gz_count,
        "gerbers_zip_bytes": gz_bytes.len(),
        "package_zip": package_zip,
        "package_zip_entries": pkg_count,
        "package_zip_bytes": pkg_bytes.len(),
        "file_count": entries.len() + 1,
        "bom_rows": bom.rows.len(),
        "bom_warnings": bom.warnings,
        "drc_ok": drc.ok,
        "drc_errors": drc.errors,
        "drc_failed_checks": failed_names,
        "model_check": model_check,
        "zones_filled": gerber_report.zones_filled,
        "zone_features": gerber_report.zone_features,
        "warnings": warnings,
    }))?;
    Ok(0)
}
