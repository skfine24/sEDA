//! Integration test for the dedicated MCP server (`seda-routing mcp`): JSON-RPC stdio
//! initialize, tools/list and tools/call round-trips.

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const BOARD: &str = r#"(kicad_pcb
  (version 20241229)
  (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (net 1 "N1")
  (gr_rect (start 0 0) (end 10 10) (layer "Edge.Cuts"))
  (footprint "T:X" (layer "F.Cu") (at 5 5) (property "Reference" "U1")
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "N1"))
  )
)"#;

#[test]
fn mcp_stdio_lists_tools_and_calls_inspect() {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("seda-routing-mcp-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let board = dir.join("board.kicad_pcb");
    std::fs::write(&board, BOARD).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_seda-routing"))
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn seda-routing mcp");
    let mut stdin = child.stdin.take().unwrap();
    let board_str = board.to_string_lossy().to_string();
    let requests = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"seda_routing_inspect","arguments":{"board_path": board_str}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"seda_routing_apply","arguments":{"board_path": board_str, "confirm": false}}}),
    ];
    for req in &requests {
        writeln!(stdin, "{}", req).unwrap();
    }
    drop(stdin); // close stdin so the server exits after answering

    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut responses: Vec<Value> = Vec::new();
    while let Some(Ok(line)) = lines.next() {
        if line.trim().is_empty() {
            continue;
        }
        responses.push(serde_json::from_str(&line).expect("valid JSON-RPC line"));
    }
    let status = child.wait().unwrap();
    assert!(status.success(), "mcp server exit status: {status:?}");
    assert_eq!(responses.len(), 4, "notification must not get a response: {responses:?}");

    // initialize
    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "seda-routing");
    assert!(responses[0]["result"]["capabilities"]["tools"].is_object());

    // tools/list
    let tools = responses[1]["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    for expected in [
        "seda_routing_inspect",
        "seda_routing_rules",
        "seda_routing_plan",
        "seda_routing_optimize",
        "seda_routing_verify",
        "seda_routing_apply",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    let plan_tool = tools.iter().find(|t| t["name"] == "seda_routing_plan").unwrap();
    assert!(plan_tool["inputSchema"]["properties"]["net_weights"].is_object());
    let opt_tool = tools.iter().find(|t| t["name"] == "seda_routing_optimize").unwrap();
    assert!(opt_tool["inputSchema"]["properties"]["via_costs"].is_object());
    assert!(opt_tool["inputSchema"]["properties"]["via_cost"].is_object());

    // tools/call seda_routing_inspect -> success with board summary text
    assert_eq!(responses[2]["id"], 3);
    assert_eq!(responses[2]["result"]["isError"], false);
    let text = responses[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("copper_layers"), "{text:.200}");
    assert!(text.contains("revision"), "{text:.200}");

    // tools/call seda_routing_apply without confirm -> tool error, board untouched
    assert_eq!(responses[3]["id"], 4);
    assert_eq!(responses[3]["result"]["isError"], true);
    let text = responses[3]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("confirm=true"), "{text}");

    let _ = std::fs::remove_dir_all(&dir);
}
