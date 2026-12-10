//! MCP tools generated from Liwan's dashboard API.
//!
//! Every dashboard operation becomes one tool. The input schema comes from the
//! OpenAPI document the dashboard router already produces, so tools stay in
//! sync with the API. Calling a tool replays the request through an in-process
//! clone of the dashboard router with a session cookie for the connected user;
//! the usual authentication, team permissions and validation still apply.

use std::collections::HashSet;

use anyhow::{Result, bail};
use axum::{
    body::{Body, to_bytes},
    extract::ConnectInfo,
    http::{HeaderValue, Method, Request, header},
};
use serde_json::{Map, Value, json};
use tower::Service;

use crate::web::{RouterState, session::SESSION_COOKIE_NAME};

const DASHBOARD_PREFIX: &str = "/api/dashboard/";

/// API routes that must stay in the browser: they create the login session
/// itself or hand off to an external identity provider.
const EXCLUDED: &[(&str, &str)] = &[
    ("post", "/api/dashboard/auth/login"),
    ("post", "/api/dashboard/auth/logout"),
    ("post", "/api/dashboard/auth/setup"),
    ("get", "/api/dashboard/auth/external/start"),
    ("get", "/api/dashboard/auth/external/callback"),
];

/// Tool name and description for each dashboard operation. An operation that
/// is not listed here gets a mechanical name derived from its path.
fn tool_info(method: &str, path: &str) -> (&'static str, &'static str) {
    match (method, path) {
        ("get", "/api/dashboard/auth/me") => {
            ("get_account", "Show your Liwan username, display name, role and password status.")
        }
        ("delete", "/api/dashboard/auth/me") => {
            ("delete_account", "Delete your own Liwan account. Cannot be used by the last administrator.")
        }
        ("put", "/api/dashboard/auth/me/profile") => ("update_profile", "Change your display name."),
        ("put", "/api/dashboard/auth/me/password") => {
            ("update_password", "Change your own password. Requires the current password and signs out other sessions.")
        }
        ("get", "/api/dashboard/auth/me/sessions") => {
            ("list_account_sessions", "List the browser and agent sessions signed in to your account.")
        }
        ("delete", "/api/dashboard/auth/me/sessions/{session_id}") => {
            ("revoke_account_session", "Sign out one other session of your account.")
        }
        ("get", "/api/dashboard/auth/external") => {
            ("get_external_auth_status", "Show whether single sign-on is enabled and its display name.")
        }
        ("get", "/api/dashboard/admin/auth") => {
            ("get_external_auth_settings", "Administrator only. Show single sign-on settings.")
        }
        ("put", "/api/dashboard/admin/auth") => {
            ("update_external_auth_settings", "Administrator only. Change single sign-on settings.")
        }

        ("get", "/api/dashboard/users") => ("list_users", "Administrator only. List accounts with their roles."),
        ("post", "/api/dashboard/user") => ("create_user", "Administrator only. Create a user account."),
        ("put", "/api/dashboard/user/{username}") => {
            ("update_user", "Administrator only. Change a user's role and teams.")
        }
        ("put", "/api/dashboard/user/{username}/password") => {
            ("reset_user_password", "Administrator only. Reset another user's password and sign out their sessions.")
        }
        ("delete", "/api/dashboard/user/{username}/sessions") => {
            ("revoke_user_sessions", "Administrator only. Sign out every session of a user.")
        }
        ("delete", "/api/dashboard/user/{username}") => ("delete_user", "Administrator only. Delete a user account."),
        ("get", "/api/dashboard/teams") => {
            ("list_teams", "Administrator only. List teams, their members and their access.")
        }
        ("post", "/api/dashboard/teams") => ("create_team", "Administrator only. Create an empty team."),
        ("put", "/api/dashboard/team/{team_id}") => {
            ("update_team", "Administrator only. Replace a team's name, members and access.")
        }
        ("delete", "/api/dashboard/team/{team_id}") => ("delete_team", "Administrator only. Delete a team."),

        ("get", "/api/dashboard/projects") => {
            ("list_projects", "List the projects you can see, with their entities and hidden metrics.")
        }
        ("get", "/api/dashboard/project/{project_id}") => ("get_project", "Show one project you can see."),
        ("post", "/api/dashboard/project/{project_id}") => {
            ("create_project", "Administrator only. Create a project with the given id, name, visibility and entities.")
        }
        ("put", "/api/dashboard/project/{project_id}") => {
            ("update_project", "Administrator only. Update a project's details and/or its entities.")
        }
        ("delete", "/api/dashboard/project/{project_id}") => {
            ("delete_project", "Administrator only. Delete a project and its settings.")
        }
        ("put", "/api/dashboard/projects/order") => {
            ("reorder_projects", "Administrator only. Set the order projects appear in.")
        }
        ("get", "/api/dashboard/project/{project_id}/settings") => {
            ("get_project_settings", "Administrator only. Show a project's hidden metrics and dimensions.")
        }
        ("put", "/api/dashboard/project/{project_id}/settings") => {
            ("update_project_settings", "Administrator only. Change what a project hides.")
        }
        ("get", "/api/dashboard/entities") => ("list_entities", "List entities and the projects they belong to."),
        ("post", "/api/dashboard/entity") => {
            ("create_entity", "Administrator only. Create an entity and assign it to projects.")
        }
        ("put", "/api/dashboard/entity/{entity_id}") => {
            ("update_entity", "Administrator only. Rename an entity and/or change its projects.")
        }
        ("delete", "/api/dashboard/entity/{entity_id}") => {
            ("delete_entity", "Administrator only. Delete an entity's metadata; recorded events are kept.")
        }
        ("get", "/api/dashboard/entity/{entity_id}/settings") => {
            ("get_entity_settings", "Administrator only. Show raw and resolved data collection settings for an entity.")
        }
        ("put", "/api/dashboard/entity/{entity_id}/settings") => {
            ("update_entity_settings", "Administrator only. Change data collection settings for an entity.")
        }

        ("get", "/api/dashboard/settings") => {
            ("get_settings", "Administrator only. Show the global data collection settings.")
        }
        ("put", "/api/dashboard/settings") => {
            ("update_settings", "Administrator only. Change the global data collection settings.")
        }
        ("post", "/api/dashboard/settings/prune") => {
            ("prune_events", "Administrator only. Delete old events and clear fields. Use dryRun true to preview.")
        }
        ("get", "/api/dashboard/api-keys") => {
            ("list_api_keys", "Administrator only. List API key metadata; secrets are never returned.")
        }
        ("post", "/api/dashboard/api-keys") => {
            ("create_api_key", "Administrator only. Create an API key. The plaintext secret is returned once.")
        }
        ("put", "/api/dashboard/api-keys/{key_id}") => {
            ("update_api_key", "Administrator only. Change an API key's name, scope and permissions.")
        }
        ("delete", "/api/dashboard/api-keys/{key_id}") => ("delete_api_key", "Administrator only. Delete an API key."),
        ("post", "/api/dashboard/api-keys/{key_id}/regenerate") => {
            ("regenerate_api_key", "Administrator only. Rotate an API key's secret. The new secret is returned once.")
        }

        ("get", "/api/dashboard/project/{project_id}/earliest") => {
            ("get_project_earliest_event", "Show when the project first recorded an event.")
        }
        ("post", "/api/dashboard/project/{project_id}/graph") => {
            ("get_graph_report", "Report a metric over time for one to four date ranges.")
        }
        ("post", "/api/dashboard/project/{project_id}/stats") => {
            ("get_summary_report", "Report summary metrics such as visitors, views and bounce rate.")
        }
        ("get", "/api/dashboard/project/{project_id}/current-visitors") => {
            ("get_current_visitors", "Count visitors active in the last five minutes, optionally by page.")
        }
        ("post", "/api/dashboard/project/{project_id}/dimension") => (
            "get_breakdown_report",
            "Break down a metric by pages, referrers, devices, locations or custom properties.",
        ),
        ("post", "/api/dashboard/project/{project_id}/custom-events") => {
            ("get_custom_events_report", "List the most common custom event names in a range.")
        }
        ("get", "/api/dashboard/project/{project_id}/funnels") => ("list_funnels", "List saved funnels for a project."),
        ("post", "/api/dashboard/project/{project_id}/funnels") => {
            ("create_funnel", "Administrator only. Save a funnel of pages and custom events.")
        }
        ("put", "/api/dashboard/project/{project_id}/funnels/{funnel_id}") => {
            ("update_funnel", "Administrator only. Replace a saved funnel.")
        }
        ("delete", "/api/dashboard/project/{project_id}/funnels/{funnel_id}") => {
            ("delete_funnel", "Administrator only. Delete a saved funnel.")
        }
        ("post", "/api/dashboard/project/{project_id}/funnels/{funnel_id}/report") => {
            ("get_funnel_report", "Report how many visitor groups completed each funnel step.")
        }
        ("get", "/api/dashboard/project/{project_id}/utm-tags") => {
            ("list_utm_tags", "List saved campaign links for a project.")
        }
        ("post", "/api/dashboard/project/{project_id}/utm-tags") => {
            ("create_utm_tag", "Administrator only. Save a UTM-tagged campaign link.")
        }
        ("put", "/api/dashboard/project/{project_id}/utm-tags/{tag_id}") => {
            ("update_utm_tag", "Administrator only. Change a saved campaign link.")
        }
        ("delete", "/api/dashboard/project/{project_id}/utm-tags/{tag_id}") => {
            ("delete_utm_tag", "Administrator only. Delete a saved campaign link.")
        }
        ("post", "/api/dashboard/project/{project_id}/utm-tags/summary") => {
            ("get_utm_tag_report", "Report views and visitors brought by each saved campaign link.")
        }
        _ => ("", ""),
    }
}

#[derive(Debug, Clone)]
pub struct Tool {
    pub name: String,
    pub description: String,
    method: Method,
    path: String,
    path_params: Vec<String>,
    query_params: Vec<String>,
    input_schema: Value,
}

#[derive(Debug, Clone, Default)]
pub struct ToolRegistry {
    tools: Vec<Tool>,
}

impl ToolRegistry {
    /// Build the tool list from an OpenAPI document produced by aide.
    pub fn from_openapi(spec: &Value) -> Result<Self> {
        let components = spec.get("components").and_then(|value| value.get("schemas"));
        let mut tools = Vec::new();
        let mut names = HashSet::new();
        let Some(paths) = spec.get("paths").and_then(Value::as_object) else {
            bail!("OpenAPI document has no paths");
        };

        for (path, item) in paths {
            if !path.starts_with(DASHBOARD_PREFIX) {
                continue;
            }
            let Some(item) = item.as_object() else { continue };
            for (method, operation) in item {
                let method_lower = method.to_ascii_lowercase();
                if !matches!(method_lower.as_str(), "get" | "post" | "put" | "delete") {
                    continue;
                }
                if EXCLUDED.contains(&(method_lower.as_str(), path.as_str())) {
                    continue;
                }
                let Some(operation) = operation.as_object() else { continue };

                let (known_name, known_description) = tool_info(&method_lower, path);
                let name =
                    if known_name.is_empty() { generated_name(&method_lower, path) } else { known_name.to_string() };
                if !names.insert(name.clone()) {
                    bail!("duplicate MCP tool name {name}");
                }

                let description = if known_description.is_empty() {
                    operation
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("Liwan dashboard operation")
                        .to_string()
                } else {
                    known_description.to_string()
                };

                let path_params = path
                    .split('/')
                    .filter_map(|segment| segment.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')))
                    .map(str::to_string)
                    .collect::<Vec<_>>();

                let mut query_params = Vec::new();
                let mut properties = Map::new();
                let mut required = Vec::new();

                for param in path_params.iter() {
                    properties.insert(
                        param.clone(),
                        json!({ "type": "string", "description": format!("The {param} to operate on.") }),
                    );
                    required.push(Value::from(param.clone()));
                }

                if let Some(parameters) = operation.get("parameters").and_then(Value::as_array) {
                    for parameter in parameters {
                        if parameter.get("in").and_then(Value::as_str) != Some("query") {
                            continue;
                        }
                        let Some(param_name) = parameter.get("name").and_then(Value::as_str) else { continue };
                        query_params.push(param_name.to_string());
                        let mut schema =
                            parameter.get("schema").cloned().unwrap_or_else(|| json!({ "type": "string" }));
                        if let (Some(description), Some(object)) =
                            (parameter.get("description").and_then(Value::as_str), schema.as_object_mut())
                        {
                            object.entry("description").or_insert_with(|| Value::from(description));
                        }
                        properties.insert(param_name.to_string(), schema);
                        if parameter.get("required") == Some(&Value::Bool(true)) {
                            required.push(Value::from(param_name));
                        }
                    }
                }

                if let Some(body_schema) = operation
                    .get("requestBody")
                    .and_then(|body| body.get("content"))
                    .and_then(|content| content.get("application/json"))
                    .and_then(|media| media.get("schema"))
                {
                    let resolved = resolve_refs(body_schema, components, 0);
                    if resolved.get("type").and_then(Value::as_str) == Some("object")
                        && let Some(body_properties) = resolved.get("properties").and_then(Value::as_object)
                    {
                        for (key, value) in body_properties {
                            properties.insert(key.clone(), value.clone());
                        }
                        if let Some(body_required) = resolved.get("required").and_then(Value::as_array) {
                            required.extend(body_required.iter().cloned());
                        }
                    } else {
                        properties.insert("body".to_string(), resolved);
                        required.push(Value::from("body"));
                    }
                }

                let mut input_schema = Map::new();
                input_schema.insert("type".to_string(), Value::from("object"));
                input_schema.insert("properties".to_string(), Value::Object(properties));
                if !required.is_empty() {
                    required.sort_by(|left, right| {
                        left.as_str().unwrap_or_default().cmp(right.as_str().unwrap_or_default())
                    });
                    required.dedup();
                    input_schema.insert("required".to_string(), Value::Array(required));
                }

                tools.push(Tool {
                    name,
                    description,
                    method: Method::from_bytes(method_lower.to_ascii_uppercase().as_bytes())?,
                    path: path.clone(),
                    path_params,
                    query_params,
                    input_schema: Value::Object(input_schema),
                });
            }
        }

        tools.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(Self { tools })
    }

    pub fn list(&self) -> Value {
        Value::Array(
            self.tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "inputSchema": tool.input_schema,
                    })
                })
                .collect(),
        )
    }

    pub fn get(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }
}

/// Inline local `$ref`s so an MCP client sees a self-contained JSON Schema.
/// A depth guard keeps a malformed or recursive schema from looping forever.
fn resolve_refs(schema: &Value, components: Option<&Value>, depth: usize) -> Value {
    if depth > 12 {
        return json!({});
    }
    match schema {
        Value::Object(object) => {
            if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                let Some(name) = reference.strip_prefix("#/components/schemas/") else {
                    return schema.clone();
                };
                let Some(target) = components.and_then(|components| components.get(name)) else {
                    return json!({});
                };
                return resolve_refs(target, components, depth + 1);
            }
            let mut resolved = Map::new();
            for (key, value) in object {
                resolved.insert(key.clone(), resolve_refs(value, components, depth + 1));
            }
            Value::Object(resolved)
        }
        Value::Array(values) => {
            Value::Array(values.iter().map(|value| resolve_refs(value, components, depth + 1)).collect())
        }
        value => value.clone(),
    }
}

fn generated_name(method: &str, path: &str) -> String {
    let verb = match method {
        "get" => "get",
        "post" => "create",
        "put" => "update",
        "delete" => "delete",
        other => other,
    };
    let segments = path
        .trim_start_matches(DASHBOARD_PREFIX)
        .split('/')
        .filter(|segment| !segment.starts_with('{'))
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>();
    let mut parts = vec![verb.to_string()];
    parts.extend(segments.into_iter().map(|segment| segment.replace('-', "_")));
    parts.join("_")
}

/// Result of replaying a tool call through the dashboard router.
pub struct ToolResult {
    pub text: String,
    pub structured: Option<Value>,
    pub is_error: bool,
}

/// Replay one tool call through the dashboard router using a session cookie for
/// the agent. This reuses the exact validation and permission code as the UI.
pub async fn call(state: &RouterState, session_id: &str, tool: &Tool, arguments: Option<Value>) -> ToolResult {
    let arguments = match arguments {
        Some(Value::Object(object)) => object,
        Some(_) => return error_result("Tool arguments must be a JSON object"),
        None => Map::new(),
    };

    let mut values = std::collections::HashMap::new();
    for param in &tool.path_params {
        let Some(value) = arguments.get(param) else {
            return error_result(&format!("Missing required argument `{param}`"));
        };
        let value = match value {
            Value::String(value) => value.clone(),
            Value::Number(value) => value.to_string(),
            _ => return error_result(&format!("Argument `{param}` must be a string")),
        };
        if value.is_empty() || value.contains('/') {
            return error_result(&format!("Invalid value for `{param}`"));
        }
        values.insert(param.clone(), value);
    }

    let mut url = url::Url::parse("http://liwan.local").expect("valid base URL");
    {
        let mut segments = url.path_segments_mut().expect("http URL has path segments");
        segments.pop_if_empty();
        for segment in tool.path.trim_start_matches('/').split('/') {
            let value = segment.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')).unwrap_or(segment);
            segments.push(values.get(value).map_or(value, String::as_str));
        }
    }
    {
        let mut query = url.query_pairs_mut();
        for param in &tool.query_params {
            if let Some(value) = arguments.get(param)
                && !value.is_null()
            {
                let value = match value {
                    Value::String(value) => value.clone(),
                    Value::Bool(value) => value.to_string(),
                    Value::Number(value) => value.to_string(),
                    _ => return error_result(&format!("Argument `{param}` must be a scalar")),
                };
                query.append_pair(param, &value);
            }
        }
    }
    let mut uri = url.path().to_string();
    if let Some(query) = url.query() {
        uri.push('?');
        uri.push_str(query);
    }

    let mut body = Map::new();
    for (key, value) in &arguments {
        if !tool.path_params.contains(key) && !tool.query_params.contains(key) && !value.is_null() {
            body.insert(key.clone(), value.clone());
        }
    }
    let has_body = !body.is_empty() || matches!(tool.method, Method::POST | Method::PUT | Method::PATCH);
    let bytes = serde_json::to_vec(&Value::Object(body)).unwrap_or_default();

    let mut request = Request::builder().method(tool.method.clone()).uri(uri);
    if has_body {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    let mut request = match request.body(if has_body { Body::from(bytes) } else { Body::empty() }) {
        Ok(request) => request,
        Err(error) => return error_result(&format!("Invalid tool request: {error}")),
    };
    request.headers_mut().insert(
        header::COOKIE,
        HeaderValue::from_str(&format!("{SESSION_COOKIE_NAME}={session_id}"))
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    request.extensions_mut().insert(ConnectInfo(std::net::SocketAddr::from(([127, 0, 0, 1], 0))));

    let Some(router) = state.internal_router.get().cloned() else {
        return error_result("The tool router is not available");
    };
    let mut service = router;
    let response = match service.call(request).await {
        Ok(response) => response,
        Err(error) => return error_result(&format!("Tool request failed: {error}")),
    };
    let status = response.status();
    let body = match to_bytes(response.into_body(), 8 * 1024 * 1024).await {
        Ok(body) => body,
        Err(error) => return error_result(&format!("Could not read tool response: {error}")),
    };
    let text = String::from_utf8_lossy(&body).into_owned();
    let structured = serde_json::from_slice::<Value>(&body).ok().filter(|value| value.is_object());
    let text = serde_json::to_string_pretty(&structured.clone().unwrap_or(Value::String(text.clone()))).unwrap_or(text);

    ToolResult {
        text: if status.is_success() { text } else { format!("Liwan API returned {}: {}", status.as_u16(), text) },
        structured: status.is_success().then_some(structured).flatten(),
        is_error: !status.is_success(),
    }
}

fn error_result(message: &str) -> ToolResult {
    ToolResult { text: message.to_string(), structured: None, is_error: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemas_are_self_contained_and_path_params_become_arguments() {
        let spec = json!({
            "paths": {
                "/api/dashboard/project/{project_id}/stats": {
                    "post": {
                        "requestBody": { "content": { "application/json": { "schema": { "$ref": "#/components/schemas/StatsRequest" } } } }
                    }
                },
                "/api/dashboard/project/{project_id}/current-visitors": {
                    "get": {
                        "parameters": [{ "in": "query", "name": "pages", "schema": { "type": "boolean" } }]
                    }
                }
            },
            "components": { "schemas": {
                "StatsRequest": {
                    "type": "object",
                    "properties": { "ranges": { "type": "array", "items": { "$ref": "#/components/schemas/DateRange" } } },
                    "required": ["ranges"]
                },
                "DateRange": { "type": "object", "properties": { "start": { "type": "string" } } }
            }}
        });
        let tools = ToolRegistry::from_openapi(&spec).unwrap();
        let stats = tools.get("get_summary_report").unwrap();
        assert_eq!(stats.method, Method::POST);
        assert_eq!(stats.path_params, vec!["project_id"]);
        let schema = stats.input_schema.get("properties").unwrap();
        assert!(schema.get("project_id").is_some());
        assert!(schema["ranges"]["items"].get("$ref").is_none());
        assert_eq!(schema["ranges"]["items"]["properties"]["start"]["type"], "string");
        assert_eq!(stats.input_schema["required"], json!(["project_id", "ranges"]));

        let visitors = tools.get("get_current_visitors").unwrap();
        assert_eq!(visitors.query_params, vec!["pages"]);
    }

    #[test]
    fn browser_only_routes_are_not_tools() {
        let spec = json!({
            "paths": {
                "/api/dashboard/auth/login": { "post": {} },
                "/api/dashboard/users": { "get": {} }
            }
        });
        let tools = ToolRegistry::from_openapi(&spec).unwrap();
        assert!(tools.get("post_api_dashboard_auth_login").is_none());
        assert!(tools.get("list_users").is_some());
    }
}
