//! Exercise the same stdio transport and CLI an MCP client uses.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_throughline");
const TRACE: &str = "tests/fixtures/claude_code.jsonl";

struct Client {
    child: Child,
    output: BufReader<ChildStdout>,
    id: u32,
}

impl Client {
    fn start() -> Self {
        let mut child = Command::new(BIN)
            .args(["--mcp", TRACE])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            output,
            id: 0,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "clientInfo": {"name": "throughline-test", "version": "1"},
                "capabilities": {}
            }),
        );
        assert_eq!(init["serverInfo"]["name"], "throughline");
        assert!(init["capabilities"]["tools"].is_object());
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{message}").unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let mut response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], self.id, "{response}");
        assert!(response["result"].is_object(), "{response}");
        response["result"].take()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let mut result = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(result["isError"], false, "{result}");
        result["structuredContent"].take()
    }
}

#[test]
fn inspect_trace_over_stdio() {
    let mut client = Client::start();
    let tools = client.request("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 5);
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["inputSchema"]["type"], "object");
    }

    let summary = client.call("session_summary", json!({}));
    assert_eq!(summary["id"], "claude-fixture-1");
    assert_eq!(summary["steps"], 6);
    assert_eq!(summary["file_change_count"], 1);
    let page = client.call("list_events", json!({"query": "READ", "limit": 1}));
    assert_eq!(page["items"][0]["index"], 1);
    assert_eq!(page["next_offset"], 1);
    let next = client.call(
        "list_events",
        json!({"query": "READ", "offset": page["next_offset"]}),
    );
    assert_eq!(next["items"][0]["index"], 2);
    assert_eq!(next["next_offset"], Value::Null);
    let event = client.call("get_event", json!({"index": next["items"][0]["index"]}));
    assert_eq!(event["tool"], "Read");
    assert!(event["text"].as_str().unwrap().contains("session.jsonl"));
    let errors = client.call("list_events", json!({"errors_only": true}));
    assert_eq!(errors["items"], json!([]));

    let changes = client.call("list_file_changes", json!({}));
    assert_eq!(changes["items"][0]["additions"], 1);
    let diff = client.call(
        "get_file_diff",
        json!({"index": changes["items"][0]["index"]}),
    );
    assert!(diff["diff"].as_str().unwrap().contains("+let a = 2;"));

    for (name, arguments) in [
        ("get_event", json!({"index": 6})),
        ("list_events", json!({"limit": 101})),
    ] {
        let error = client.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert_eq!(error["isError"], true);
    }
    // Closing stdin signals shutdown to the server.
    assert!(client.child.wait().unwrap().success());
}

#[test]
fn mcp_requires_a_trace_and_exclusive_stdout() {
    for args in [
        vec!["--mcp"],
        vec!["--mcp", TRACE, "--json"],
        vec!["--mcp", TRACE, "--follow"],
    ] {
        let output = Command::new(BIN).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}
