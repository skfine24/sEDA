use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_seda");

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-cli-{tag}-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(project: Option<&std::path::Path>, args: &[&str]) -> (i32, Value, String) {
    let mut cmd = Command::new(BIN);
    if let Some(p) = project {
        cmd.arg("--project").arg(p);
    }
    cmd.args(args);
    let out = cmd.output().expect("run seda");
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    let value: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|_| json!({"raw": stdout}));
    (out.status.code().unwrap_or(-1), value, stderr)
}

#[test]
fn full_headless_workflow_from_schematic_to_gerber() {
    let dir = temp_dir("flow");
    let dir_s = dir.to_string_lossy().to_string();
    let project = dir.join("flowproj");
    let project_s = project.to_string_lossy().to_string();
    let (code, newv, err) = run(None, &["new", &project_s, "--name", "flow", "--width", "60", "--height", "40"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(newv["ok"], true);
    assert!(project.join("flow.seda.json").is_file());
    assert!(project.join("flow.kicad_pcb").is_file());
    assert!(project.join("flow.kicad_sch").is_file());
    assert!(project.join("flow.kicad_pro").is_file());

    // Schematic: R1 -> LED D1 with a named net LED, NC on the other pins.
    for args in [
        vec!["sch", "add-part", "--part", "R_0603", "--ref", "R1", "--value", "1k", "--x", "50", "--y", "50"],
        vec!["sch", "add-part", "--part", "LED_0603", "--ref", "D1", "--value", "Green", "--x", "70", "--y", "50"],
        vec!["sch", "add-label", "--name", "LED", "--at-pin", "R1.2", "--kind", "local"],
        vec!["sch", "add-label", "--name", "LED", "--at-pin", "D1.2", "--kind", "local"],
        vec!["sch", "add-nc", "--at", "R1.1"],
        vec!["sch", "add-nc", "--at", "D1.1"],
    ] {
        let (c, v, e) = run(Some(&project), &args);
        assert_eq!(c, 0, "{args:?} failed: {e} {v}");
    }
    let (code, erc, _) = run(Some(&project), &["erc"]);
    assert_eq!(code, 0, "{erc}");
    assert_eq!(erc["ok"], true);
    assert_eq!(erc["errors"], 0);
    let (code, netlist, _) = run(Some(&project), &["netlist"]);
    assert_eq!(code, 0);
    assert!(netlist["nets"].as_array().unwrap().iter().any(|n| n["name"] == "LED"));

    let (code, bom, _) = run(Some(&project), &["bom"]);
    assert_eq!(code, 0, "{bom}");
    assert_eq!(bom["rows"].as_array().unwrap().len(), 2);
    let bom_csv = project.join("out").join("bom_custom.csv");
    let (code, out, _) = run(
        Some(&project),
        &["bom", "--format", "csv", "--out", bom_csv.to_str().unwrap()],
    );
    assert_eq!(code, 0, "{out}");
    let csv = std::fs::read_to_string(&bom_csv).unwrap();
    assert!(csv.contains("RC0603FR-0710KL"));
    assert!(csv.contains("LTST-C191KGKT"));

    // Board sync + explicit placement + manual track around D1 pad 1.
    let (code, sync, _) = run(Some(&project), &["board", "sync"]);
    assert_eq!(code, 0, "{sync}");
    assert_eq!(sync["sync"]["added"].as_array().unwrap().len(), 2);
    let (code, _mv1, _) = run(Some(&project), &["board", "move", "R1", "--x", "10", "--y", "10"]);
    assert_eq!(code, 0);
    let (code, _mv2, _) = run(Some(&project), &["board", "move", "D1", "--x", "25", "--y", "10", "--lock"]);
    assert_eq!(code, 0);
    let (code, pre, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 2, "unrouted board should fail connectivity: {pre}");
    let (code, track, _) = run(
        Some(&project),
        &[
            "board", "add-track", "--net", "LED", "--layer", "F.Cu", "--width", "0.25",
            "--points", "10.8,10;10.8,8;25.8,8;25.8,10",
        ],
    );
    assert_eq!(code, 0, "{track}");
    let (code, drc, _) = run(Some(&project), &["board", "check"]);
    assert_eq!(code, 0, "native DRC should pass: {drc}");
    assert_eq!(drc["ok"], true);
    assert!(drc["checks"].as_array().unwrap().iter().any(|c| c["name"] == "keepout"));

    // Board-only NPTH mounting hole (no schematic symbol, survives save).
    let (code, hole, _) = run(
        Some(&project),
        &["board", "add-footprint", "--part", "MountingHole_3.2mm", "--ref", "H1", "--x", "55", "--y", "35", "--lock"],
    );
    assert_eq!(code, 0, "{hole}");
    assert_eq!(hole["board_only"], true);
    let (code, bd, _) = run(Some(&project), &["board", "describe"]);
    assert_eq!(code, 0);
    let h1 = bd["footprints"].as_array().unwrap().iter().find(|f| f["reference"] == "H1").unwrap();
    assert_eq!(h1["board_only"], true);
    assert_eq!(h1["pads"][0]["plated"], false);

    // Render + save + derived artifacts.
    let board_svg = project.join("out").join("board.svg");
    let (code, r, _) = run(Some(&project), &["board", "render", "--out", board_svg.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    assert!(std::fs::read_to_string(&board_svg).unwrap().contains("<svg"));
    let sch_svg = project.join("out").join("schematic.svg");
    let (code, r, _) = run(Some(&project), &["sch", "render", "--out", sch_svg.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let (code, save, _) = run(Some(&project), &["save"]);
    assert_eq!(code, 0, "{save}");
    assert_eq!(save["ok"], true);
    for f in [
        "flow.seda.json",
        "flow.kicad_pcb",
        "flow.kicad_sch",
        "flow.kicad_pro",
        "out/netlist.json",
        "out/erc.json",
        "out/bom.csv",
        "out/schematic.pdf",
        "out/placement.pdf",
        "out/bom.xlsx",
        "out/cpl.csv",
    ] {
        assert!(project.join(f).is_file(), "missing {f}");
    }
    // A4 landscape schematic PDF + placement PDF
    let sch_pdf = project.join("out").join("schematic.pdf");
    let pdf_bytes = std::fs::read(&sch_pdf).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-1.4"));
    assert!(String::from_utf8_lossy(&pdf_bytes).contains("/MediaBox [0 0 841.8898 595.2756]"));
    let place_pdf = project.join("out").join("placement.pdf");
    let place_bytes = std::fs::read(&place_pdf).unwrap();
    assert!(String::from_utf8_lossy(&place_bytes).contains("Component Placement Drawing"));
    let (code, r, _) = run(Some(&project), &["sch", "pdf", "--out", project.join("out").join("s.pdf").to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let (code, r, _) = run(Some(&project), &["board", "placement-pdf", "--out", project.join("out").join("pl.pdf").to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");

    // 2D and 3D PCB PNG images
    for view in ["2d", "3d"] {
        let out = project.join("out").join(format!("board_{view}.png"));
        let (code, r, _) = run(
            Some(&project),
            &["board", "image", "--view", view, "--width", "320", "--height", "240", "--out", out.to_str().unwrap()],
        );
        assert_eq!(code, 0, "{r}");
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(u32::from_be_bytes(bytes[16..20].try_into().unwrap()), 320);
    }

    // Excel BOM
    let xlsx = project.join("out").join("bom_cmd.xlsx");
    let (code, r, _) = run(Some(&project), &["bom", "--format", "xlsx", "--out", xlsx.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let xbytes = std::fs::read(&xlsx).unwrap();
    assert!(xbytes.starts_with(b"PK\x03\x04"));
    assert!(String::from_utf8_lossy(&xbytes).contains("<sheet name=\"BOM\""));
    let (code, r, _) = run(Some(&project), &["bom", "--format", "xlsx"]);
    assert_eq!(code, 0, "{r}");
    assert!(project.join("out").join("bom.xlsx").is_file());

    // Pick-and-place / CPL CSV (detailed + JLCPCB 5-column format)
    let cpl = project.join("out").join("cpl_cmd.csv");
    let (code, r, _) = run(Some(&project), &["pos", "--out", cpl.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let cpl_text = std::fs::read_to_string(&cpl).unwrap();
    assert!(cpl_text.starts_with("Designator,Mid X,Mid Y,Layer,Rotation,Value,Package,Footprint,MPN,LCSC,DNP"));
    assert!(cpl_text.contains("R1,"));
    assert!(cpl_text.contains("D1,"));
    let jlc_cpl = project.join("out").join("cpl_jlc.csv");
    let (code, r, _) = run(Some(&project), &["pos", "--format", "jlc", "--out", jlc_cpl.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let jlc_text = std::fs::read_to_string(&jlc_cpl).unwrap();
    assert!(jlc_text.starts_with("Designator,Mid X,Mid Y,Layer,Rotation\n"));
    assert_eq!(jlc_text.lines().count(), 3);
    let jlc_bom = project.join("out").join("bom_jlc.csv");
    let (code, r, _) = run(Some(&project), &["bom", "--format", "jlc", "--out", jlc_bom.to_str().unwrap()]);
    assert_eq!(code, 0, "{r}");
    let jlc_bom_text = std::fs::read_to_string(&jlc_bom).unwrap();
    assert!(jlc_bom_text.starts_with("Comment,Designator,Footprint,LCSC Part #"));
    assert!(jlc_bom_text.lines().count() == 3);
    let native: Value = serde_json::from_str(&std::fs::read_to_string(project.join("flow.seda.json")).unwrap()).unwrap();
    assert_eq!(native["schema"], "seda/1");
    assert_eq!(native["board"]["footprints"][1]["locked"], true);
    let flow_pcb = std::fs::read_to_string(project.join("flow.kicad_pcb")).unwrap();
    assert!(flow_pcb.contains("(locked yes)"));
    assert!(flow_pcb.contains("np_thru_hole"), "mounting hole must export as NPTH pad");

    // Gerber export
    let gerber_dir = project.join("out").join("gerbers");
    let (code, g, _) = run(Some(&project), &["gerber", "--out", gerber_dir.to_str().unwrap()]);
    assert_eq!(code, 0, "{g}");
    assert_eq!(g["ok"], true);
    assert!(gerber_dir.join("F_Cu.gtl").is_file());
    assert!(gerber_dir.join("B_Cu.gbl").is_file());
    assert!(gerber_dir.join("Edge_Cuts.gm1").is_file());
    assert!(gerber_dir.join("NPTH.drl").is_file());

    // Complete manufacturing package
    let pkg = project.join("out").join("package");
    let (code, pj, _) = run(Some(&project), &["package", "--out", pkg.to_str().unwrap()]);
    assert_eq!(code, 0, "{pj}");
    for f in [
        "manifest.json",
        "bom.csv",
        "bom.xlsx",
        "bom_jlc.csv",
        "cpl.csv",
        "cpl_jlc.csv",
        "schematic.pdf",
        "placement.pdf",
        "board_2d.png",
        "board_3d.png",
        "gerbers/F_Cu.gtl",
        "gerbers/Edge_Cuts.gm1",
    ] {
        assert!(pkg.join(f).is_file(), "package missing {f}");
    }
    let manifest: Value = serde_json::from_str(&std::fs::read_to_string(pkg.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["schema"], "seda-package/1");
    let pkg_files = manifest["files"].as_array().unwrap();
    assert!(pkg_files.len() >= 15, "package manifest files: {}", pkg_files.len());
    assert!(pkg_files.iter().all(|f| f["sha256"].as_str().unwrap().len() == 64));

    // Design skill: applying blinky-basics should fail its check (missing parts) but apply itself works.
    let (code, sk, _) = run(Some(&project), &["skill", "apply", "blinky-basics"]);
    assert_eq!(code, 0, "{sk}");
    assert_eq!(sk["applied_skills"].as_array().unwrap().len(), 1);
    let (code, skc, _) = run(Some(&project), &["skill", "check"]);
    assert_eq!(code, 2, "{skc}");
    assert_eq!(skc["ok"], false);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = dir_s;
}

#[test]
fn mcp_stdio_lists_tools_and_returns_structured_result() {
    let dir = temp_dir("mcp");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "mcp"]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(Some(&project), &["sch", "add-part", "--part", "R_0603", "--ref", "R1"]);
    assert_eq!(code, 0, "{err}");

    let mut child = Command::new(BIN)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda mcp");
    let mut stdin = child.stdin.take().unwrap();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seda_project_info","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"seda_board_describe","arguments":{"project": project_s}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"seda_no_such_tool","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"seda_render","arguments":{"project": project_s, "target": "placement_pdf"}}}),
    ];
    for req in &requests {
        writeln!(stdin, "{req}").unwrap();
    }
    drop(stdin);
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut responses = Vec::new();
    while let Some(Ok(line)) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        responses.push(serde_json::from_str::<Value>(&line).expect("valid JSON-RPC line"));
    }
    let status = child.wait().unwrap();
    assert!(status.success());
    assert_eq!(responses.len(), 6, "notification must not get a response");
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "seda");
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "seda_project_new",
        "seda_schematic_describe",
        "seda_schematic_add_part",
        "seda_bom",
        "seda_board_sync",
        "seda_board_add_track",
        "seda_board_add_zone",
        "seda_board_add_footprint",
        "seda_schematic_move",
        "seda_board_check",
        "seda_route",
        "seda_export_gerber",
        "seda_package",
        "seda_skill_apply",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    assert_eq!(responses[2]["result"]["isError"], false);
    assert_eq!(responses[2]["result"]["structuredContent"]["ok"], true);
    assert_eq!(responses[2]["result"]["structuredContent"]["output"]["name"], "mcp");
    assert_eq!(responses[3]["result"]["isError"], false);
    assert_eq!(responses[3]["result"]["structuredContent"]["output"]["footprints"].as_array().unwrap().len(), 0);
    // unknown tool -> tool error result
    assert_eq!(responses[4]["result"]["isError"], true);
    // render placement_pdf via MCP -> success
    assert_eq!(responses[5]["result"]["isError"], false);
    let render_out = responses[5]["result"]["structuredContent"]["output"]["out"].as_str().unwrap();
    assert!(std::path::Path::new(render_out).is_file());
    assert_eq!(responses[5]["result"]["structuredContent"]["output"]["target"], "placement_pdf");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn serve_http_health_state_and_save_command() {
    let dir = temp_dir("serve");
    let project = dir.join("p");
    let project_s = project.to_string_lossy().to_string();
    let (code, _, err) = run(None, &["new", &project_s, "--name", "web"]);
    assert_eq!(code, 0, "{err}");
    // Pick a free port.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let mut child = Command::new(BIN)
        .args(["--project", &project_s, "serve", "--host", "127.0.0.1", "--port", &port.to_string(), "--no-open"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda serve");
    let port_s = port.to_string();
    let mut body = String::new();
    let mut ok = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let req = format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port_s}\r\nConnection: close\r\n\r\n");
            if stream.write_all(req.as_bytes()).is_ok() {
                let mut resp = String::new();
                if stream.read_to_string(&mut resp).is_ok() {
                    body = resp;
                    ok = true;
                    break;
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    if !ok {
        let _ = std::fs::remove_dir_all(&dir);
        panic!("serve did not answer on port {port}");
    }
    assert!(body.contains("200 OK"), "{body}");
    assert!(body.contains("sEDA"), "{body}");
    assert!(body.contains("\"ok\":true"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}
