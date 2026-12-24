use crate::tools::{execute_tool, tool_definitions, McpContext};
use serde_json::{json, Value};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "terracraft-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Handle a single newline-delimited JSON-RPC 2.0 request or notification.
/// Returns `None` for notifications (messages without an `id` field or `notifications/*`).
pub fn handle_json_line(line: &str, ctx: &McpContext) -> Option<String> {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("terracraft-mcp: invalid JSON input: {e}");
            let err = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32700,
                    "message": format!("Parse error: {e}")
                }
            });
            return Some(err.to_string());
        }
    };

    let Some(obj) = req.as_object() else {
        let err = json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": {
                "code": -32600,
                "message": "Invalid Request: expected JSON object"
            }
        });
        return Some(err.to_string());
    };

    let id = obj.get("id").cloned();
    let method = obj.get("method").and_then(Value::as_str).unwrap_or("");
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    if method == "notifications/initialized" || method.starts_with("notifications/") || id.is_none()
    {
        return None;
    }
    let id = id.unwrap();

    let resp = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": SERVER_NAME,
                    "version": SERVER_VERSION
                }
            }
        }),
        "ping" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": tool_definitions()
            }
        }),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {
                            "code": -32602,
                            "message": "Invalid params: missing tool 'name'"
                        }
                    })
                    .to_string(),
                );
            };
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Some(
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": "Invalid tool arguments: expected JSON object"
                            }],
                            "isError": true
                        }
                    })
                    .to_string(),
                );
            }

            let call_res = execute_tool(name, &args, ctx);
            match call_res {
                Ok(val) => {
                    let text = serde_json::to_string_pretty(&val)
                        .unwrap_or_else(|_| val.to_string());
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": text
                            }],
                            "isError": false
                        }
                    })
                }
                Err(msg) => {
                    eprintln!("terracraft-mcp: tool '{name}' failed: {msg}");
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": msg
                            }],
                            "isError": true
                        }
                    })
                }
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {other}")
            }
        }),
    };

    Some(resp.to_string())
}
