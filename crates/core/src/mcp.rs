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

/// Persisted OAuth account/token for an MCP server. Access tokens are never
/// included in command responses or logs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpOAuthAccount {
    pub server: String,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub token_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default)]
    pub token_endpoint: String,
    pub created_at_ms: i64,
}

/// In-memory pending OAuth authorization-code flow (PKCE).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpOAuthPending {
    pub server: String,
    pub state: String,
    pub code_verifier: String,
    pub redirect_uri: String,
    pub authorization_url: String,
    pub token_url: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub created_at_ms: i64,
}

/// Non-secret summary of an OAuth account for UI/CLI output.
pub fn oauth_summary(account: &McpOAuthAccount) -> Value {
    let now = now_ms();
    json!({
        "type": "oauth",
        "scope": account.scope,
        "expires_at_ms": account.expires_at_ms,
        "expired": account.expires_at_ms.is_some_and(|expires| expires <= now),
        "has_refresh_token": account.refresh_token.is_some(),
        "created_at_ms": account.created_at_ms,
    })
}

/// Resolve the Authorization header: explicit OAuth bearer override first,
/// then the configured API-key environment variable.
fn auth_header(config: &McpServerConfig, bearer: Option<&str>) -> Result<Option<String>, String> {
    if let Some(token) = bearer.map(str::trim).filter(|value| !value.is_empty()) {
        return Ok(Some(format!("Bearer {token}")));
    }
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

fn origin_of(url: &str) -> String {
    let after_scheme = url.find("://").map(|index| index + 3).unwrap_or(0);
    match url[after_scheme..].find('/') {
        Some(index) => url[..after_scheme + index].to_string(),
        None => url.to_string(),
    }
}

fn get_json(url: &str) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    match agent.get(url).call() {
        Ok(response) => response
            .into_json()
            .map_err(|err| format!("invalid JSON from {url}: {err}")),
        Err(ureq::Error::Status(code, _)) => Err(format!("HTTP {code} from {url}")),
        Err(err) => Err(format!("request to {url} failed: {err}")),
    }
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    let encode = |value: &str| {
        let mut out = String::new();
        for byte in value.bytes() {
            let ch = byte as char;
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
                out.push(ch);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    };
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

fn post_form_json(url: &str, pairs: &[(&str, &str)]) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let body = form_encode(pairs);
    let response = agent
        .post(url)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Accept", "application/json")
        .send_string(&body);
    match response {
        Ok(response) => response
            .into_json()
            .map_err(|err| format!("invalid JSON from token endpoint {url}: {err}")),
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(300).collect();
            Err(format!("token endpoint returned HTTP {code}: {text}"))
        }
        Err(err) => Err(format!("token request failed: {err}")),
    }
}

fn post_json(url: &str, payload: &Value) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .build();
    let response = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_string(&payload.to_string());
    match response {
        Ok(response) => response
            .into_json()
            .map_err(|err| format!("invalid JSON from {url}: {err}")),
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(300).collect();
            Err(format!("HTTP {code} from {url}: {text}"))
        }
        Err(err) => Err(format!("request to {url} failed: {err}")),
    }
}

/// Begin MCP OAuth: discover authorization/token endpoints (protected-resource
/// plus authorization-server metadata, or direct origin metadata), dynamically
/// register a client when available, generate PKCE + state, and return a
/// pending flow containing the authorization URL to open in a browser.
pub fn oauth_start(
    config: &McpServerConfig,
    client_id_override: Option<&str>,
    client_secret_override: Option<&str>,
    scope_override: Option<&str>,
    redirect_uri_override: Option<&str>,
) -> Result<McpOAuthPending, String> {
    if !config.enabled {
        return Err(format!("MCP server '{}' is disabled", config.name));
    }
    let origin = origin_of(&config.url);
    let mut metadata: Option<Value> = None;
    if let Ok(protected) = get_json(&format!("{origin}/.well-known/oauth-protected-resource"))
        && let Some(issuer) = protected
            .get("authorization_servers")
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .and_then(Value::as_str)
    {
        let issuer = issuer.trim_end_matches('/');
        metadata = get_json(&format!("{issuer}/.well-known/oauth-authorization-server")).ok();
    }
    if metadata.is_none() {
        metadata = get_json(&format!("{origin}/.well-known/oauth-authorization-server")).ok();
    }
    let Some(meta) = metadata else {
        return Err(format!(
            "OAuth discovery failed for '{}': no authorization-server metadata at {}",
            config.name, origin
        ));
    };
    let Some(authorization_endpoint) = meta
        .get("authorization_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Err("OAuth metadata has no authorization_endpoint".to_string());
    };
    let Some(token_endpoint) = meta
        .get("token_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Err("OAuth metadata has no token_endpoint".to_string());
    };
    let redirect_uri = redirect_uri_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| "http://127.0.0.1:8787/oauth/callback".to_string());
    let mut client_id = client_id_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let mut client_secret = client_secret_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if client_id.is_none()
        && let Some(registration_endpoint) =
            meta.get("registration_endpoint").and_then(Value::as_str)
    {
        let registration = post_json(
            registration_endpoint,
            &json!({
                "client_name": "WOR",
                "redirect_uris": [redirect_uri],
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            }),
        )?;
        client_id = registration
            .get("client_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        client_secret = registration
            .get("client_secret")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    let Some(client_id) = client_id else {
        return Err("OAuth server has no registration_endpoint; pass --client-id=<id>".to_string());
    };
    let state = uuid::Uuid::new_v4().simple().to_string();
    let verifier_source = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let code_verifier = verifier_source;
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    let scope = scope_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            meta.get("scopes_supported").and_then(|value| {
                value
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .filter(|text| !text.is_empty())
            })
        });
    let mut query_pairs: Vec<(&str, &str)> = vec![
        ("response_type", "code"),
        ("client_id", client_id.as_str()),
        ("redirect_uri", redirect_uri.as_str()),
        ("state", state.as_str()),
        ("code_challenge", code_challenge.as_str()),
        ("code_challenge_method", "S256"),
    ];
    if let Some(scope) = &scope {
        query_pairs.push(("scope", scope.as_str()));
    }
    let separator = if authorization_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    let authorization_url = format!(
        "{authorization_endpoint}{separator}{}",
        form_encode(&query_pairs)
    );
    Ok(McpOAuthPending {
        server: config.name.clone(),
        state,
        code_verifier,
        redirect_uri,
        authorization_url,
        token_url: token_endpoint,
        client_id,
        client_secret,
        scope,
        created_at_ms: now_ms(),
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = &value[index + 1..index + 3];
                match u8::from_str_radix(hex, 16) {
                    Ok(byte) => {
                        out.push(byte);
                        index += 3;
                    }
                    Err(_) => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse either a bare authorization code or a full redirect URL returned to
/// the loopback callback (`...?code=...&state=...`).
pub fn parse_redirect(input: &str) -> (Option<String>, Option<String>) {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return (None, None);
    }
    let query = if let Some((_, rest)) = trimmed.split_once('?') {
        rest
    } else if trimmed.starts_with("code=") || trimmed.starts_with("error=") {
        trimmed
    } else {
        return (Some(trimmed.to_string()), None);
    };
    let mut code = None;
    let mut state = None;
    for pair in query.split('&') {
        if let Some((key, value)) = pair.split_once('=') {
            let decoded = percent_decode(value);
            match key {
                "code" => code = Some(decoded),
                "state" => state = Some(decoded),
                _ => {}
            }
        }
    }
    (code, state)
}

/// Exchange an authorization code for tokens (PKCE) and build the account.
pub fn oauth_complete(pending: &McpOAuthPending, code: &str) -> Result<McpOAuthAccount, String> {
    let code = code.trim();
    if code.is_empty() {
        return Err("authorization code must not be empty".to_string());
    }
    let mut pairs: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", pending.redirect_uri.as_str()),
        ("client_id", pending.client_id.as_str()),
        ("code_verifier", pending.code_verifier.as_str()),
    ];
    if let Some(secret) = pending.client_secret.as_deref() {
        pairs.push(("client_secret", secret));
    }
    let token = post_form_json(&pending.token_url, &pairs)?;
    let Some(access_token) = token
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Err(format!("token response had no access_token: {token}"));
    };
    let expires_in = token.get("expires_in").and_then(Value::as_u64);
    Ok(McpOAuthAccount {
        server: pending.server.clone(),
        access_token,
        refresh_token: token
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_string),
        token_type: token
            .get("token_type")
            .and_then(Value::as_str)
            .unwrap_or("Bearer")
            .to_string(),
        scope: token
            .get("scope")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| pending.scope.clone()),
        expires_at_ms: expires_in.map(|secs| now_ms() + (secs as i64) * 1000),
        client_id: Some(pending.client_id.clone()),
        client_secret: pending.client_secret.clone(),
        token_endpoint: pending.token_url.clone(),
        created_at_ms: now_ms(),
    })
}

/// Refresh an expired OAuth account using its refresh token.
pub fn oauth_refresh(account: &McpOAuthAccount) -> Result<McpOAuthAccount, String> {
    let Some(refresh_token) = account
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Err(format!(
            "OAuth token for MCP server '{}' expired and has no refresh_token; run mcp login again",
            account.server
        ));
    };
    let mut pairs: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ];
    if let Some(client_id) = account.client_id.as_deref() {
        pairs.push(("client_id", client_id));
    }
    if let Some(secret) = account.client_secret.as_deref() {
        pairs.push(("client_secret", secret));
    }
    let token = post_form_json(&account.token_endpoint, &pairs)?;
    let Some(access_token) = token
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Err(format!("refresh response had no access_token: {token}"));
    };
    let mut updated = account.clone();
    updated.access_token = access_token;
    if let Some(refresh) = token.get("refresh_token").and_then(Value::as_str) {
        updated.refresh_token = Some(refresh.to_string());
    }
    if let Some(expires_in) = token.get("expires_in").and_then(Value::as_u64) {
        updated.expires_at_ms = Some(now_ms() + (expires_in as i64) * 1000);
    }
    Ok(updated)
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
    initialize_with_token(config, None)
}

/// Initialize using an explicit OAuth access token (falls back to api_key_env).
pub fn initialize_with_token(
    config: &McpServerConfig,
    bearer: Option<&str>,
) -> Result<Option<String>, String> {
    let auth = auth_header(config, bearer)?;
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
    list_tools_with_token(config, None)
}

/// Fetch the tool list using an explicit OAuth access token.
pub fn list_tools_with_token(
    config: &McpServerConfig,
    bearer: Option<&str>,
) -> Result<Vec<McpTool>, String> {
    if !config.enabled {
        return Err(format!("MCP server '{}' is disabled", config.name));
    }
    let auth = auth_header(config, bearer)?;
    let session = initialize_with_token(config, bearer)?;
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
    call_tool_with_token(config, tool, arguments, None)
}

/// Call a tool using an explicit OAuth access token.
pub fn call_tool_with_token(
    config: &McpServerConfig,
    tool: &str,
    arguments: Value,
    bearer: Option<&str>,
) -> Result<Value, String> {
    if !config.enabled {
        return Err(format!("MCP server '{}' is disabled", config.name));
    }
    let auth = auth_header(config, bearer)?;
    let session = initialize_with_token(config, bearer)?;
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
