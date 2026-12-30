//! MCP (Model Context Protocol) HTTP connectors: persisted server registry,
//! JSON-RPC handshake, `tools/list` and `tools/call` over streamable HTTP.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use wor_model::now_ms;

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub added_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
}

pub fn validate_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 40
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(
            "invalid MCP server name: use 1-40 ascii letters, digits, '_' or '-'".to_string(),
        );
    }
    Ok(())
}

pub fn validate_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if url.is_empty() || url.len() > 2048 {
        return Err("MCP server url must be 1-2048 characters".to_string());
    }
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err("MCP server url must start with http:// or https://".to_string());
    }
    Ok(())
}

pub fn config_for(
    name: &str,
    url: &str,
    api_key_env: Option<&str>,
) -> Result<McpServerConfig, String> {
    validate_name(name)?;
    validate_url(url)?;
    Ok(McpServerConfig {
        name: name.trim().to_string(),
        url: url.trim().to_string(),
        api_key_env: api_key_env
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        enabled: true,
        added_at_ms: now_ms(),
    })
}

fn auth_header(config: &McpServerConfig) -> Result<Option<String>, String> {
    let Some(env_name) = config
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(None);
    };
    let token = std::env::var(env_name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            format!(
                "environment variable '{env_name}' is not set (api_key_env for MCP server '{}')",
                config.name
            )
        })?;
    Ok(Some(format!("Bearer {token}")))
}

fn rpc(
    url: &str,
    token: Option<&str>,
    session: Option<&str>,
    payload: &Value,
    expect_response: bool,
) -> Result<(Option<Value>, Option<String>), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let mut request = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream");
    if let Some(token) = token {
        request = request.set("Authorization", token);
    }
    if let Some(session) = session {
        request = request.set("Mcp-Session-Id", session);
    }
    let response = match request.send_string(&payload.to_string()) {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let body = response.into_string().unwrap_or_default();
            let body: String = body.chars().take(300).collect();
            return Err(format!("MCP endpoint returned HTTP {code}: {body}"));
        }
        Err(err) => return Err(format!("MCP request failed: {err}")),
    };
    let session_id = response.header("mcp-session-id").map(str::to_string);
    if !expect_response {
        return Ok((None, session_id));
    }
    let status = response.status();
    let content_type = response
        .header("content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = response
        .into_string()
        .map_err(|err| format!("failed to read MCP response: {err}"))?;
    if text.trim().is_empty() {
        return Err(format!(
            "MCP endpoint returned HTTP {status} with an empty body"
        ));
    }
    let value: Value = if content_type.contains("text/event-stream")
        || text.trim_start().starts_with("data:")
    {
        let data_line = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("data:"))
            .map(str::trim)
            .find(|line| !line.is_empty())
            .ok_or_else(|| "MCP SSE response contained no data line".to_string())?;
        serde_json::from_str(data_line).map_err(|err| format!("invalid MCP SSE JSON: {err}"))?
    } else {
        serde_json::from_str(&text).map_err(|err| format!("invalid MCP JSON response: {err}"))?
    };
    if let Some(error) = value.get("error") {
        return Err(format!("MCP error: {error}"));
    }
    Ok((Some(value), session_id))
}

/// Perform the MCP initialize handshake; returns an optional session header id.
pub fn initialize(config: &McpServerConfig) -> Result<Option<String>, String> {
    let auth = auth_header(config)?;
    let init = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "wor", "version": env!("CARGO_PKG_VERSION")}
        }
    });
    let (response, session) = rpc(&config.url, auth.as_deref(), None, &init, true)?;
    let value = response.ok_or_else(|| "MCP initialize returned no response".to_string())?;
    if value.get("result").is_none() {
        return Err(format!("MCP initialize response had no result: {value}"));
    }
    let notify = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let _ = rpc(
        &config.url,
        auth.as_deref(),
        session.as_deref(),
        &notify,
        false,
    );
    Ok(session)
}

/// Fetch the tool list from an MCP server (`tools/list`).
pub fn list_tools(config: &McpServerConfig) -> Result<Vec<McpTool>, String> {
    if !config.enabled {
        return Err(format!("MCP server '{}' is disabled", config.name));
    }
    let auth = auth_header(config)?;
    let session = initialize(config)?;
    let request = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}});
    let (response, _) = rpc(
        &config.url,
        auth.as_deref(),
        session.as_deref(),
        &request,
        true,
    )?;
    let value = response.unwrap_or(Value::Null);
    let result = value
        .get("result")
        .ok_or_else(|| format!("MCP tools/list response had no result: {value}"))?;
    let tools = result
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("MCP tools/list result had no tools array: {result}"))?;
    Ok(tools
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name")?.as_str()?.to_string();
            Some(McpTool {
                name,
                description: tool
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                input_schema: tool.get("inputSchema").cloned(),
            })
        })
        .collect())
}

/// Call a tool on an MCP server (`tools/call`) and return its `result`.
pub fn call_tool(config: &McpServerConfig, tool: &str, arguments: Value) -> Result<Value, String> {
    if !config.enabled {
        return Err(format!("MCP server '{}' is disabled", config.name));
    }
    let auth = auth_header(config)?;
    let session = initialize(config)?;
    let request = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {"name": tool, "arguments": arguments}
    });
    let (response, _) = rpc(
        &config.url,
        auth.as_deref(),
        session.as_deref(),
        &request,
        true,
    )?;
    let value = response.unwrap_or(Value::Null);
    let result = value
        .get("result")
        .cloned()
        .ok_or_else(|| format!("MCP tools/call response had no result: {value}"))?;
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        return Err(format!("MCP tool '{tool}' returned an error: {result}"));
    }
    Ok(result)
}

/// Concatenate text content items from an MCP tool result.
pub fn content_text(result: &Value) -> String {
    result
        .get("content")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}
