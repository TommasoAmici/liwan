//! OAuth 2.1 authorization server for MCP clients.
//!
//! Liwan is both the protected resource (`/mcp`) and the authorization server.
//! An agent discovers these endpoints from the 401 challenge, registers itself,
//! then opens the browser at `/authorize`. The user signs in with the normal
//! dashboard session and approves the connection; the browser is redirected to
//! the agent's loopback callback with a code the agent exchanges for a bearer
//! token using PKCE. No key is copied by the user.

use std::time::Duration;

use axum::{
    Form, Json,
    extract::{OriginalUri, Query, State},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bottlecap_tower::Quota;
use http::{HeaderValue, StatusCode, header};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::task::spawn_blocking;
use url::Url;

use crate::{
    app::{Liwan, TokenKind},
    config::Config,
    utils::hash::session_token,
    web::{
        RouterState,
        session::{MaybeAuth, MaybeSessionId},
        webext::{ApiError, client_ip_limiter},
    },
};

const SCOPE: &str = "mcp:tools";
const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);
const ACCESS_TOKEN_LIFETIME: Duration = Duration::from_secs(60 * 60);

pub fn router(config: &Config) -> axum::Router<RouterState> {
    let limiter = client_ip_limiter(config, Quota::per(Duration::from_secs(1), 10).with_burst(30));
    axum::Router::new()
        .route("/.well-known/oauth-authorization-server", get(authorization_server_metadata))
        .route("/.well-known/openid-configuration", get(authorization_server_metadata))
        .route("/.well-known/oauth-protected-resource", get(protected_resource_metadata))
        .route("/.well-known/oauth-protected-resource/mcp", get(protected_resource_metadata))
        .route("/oauth/register", axum::routing::post(register).layer(limiter.clone()))
        .route("/oauth/token", axum::routing::post(token).layer(limiter.clone()))
        .route("/oauth/revoke", axum::routing::post(revoke).layer(limiter.clone()))
        .route("/api/dashboard/oauth/authorize", get(authorize).post(consent).layer(limiter))
}

/// RFC 8414 and RFC 9728 also allow discovery at the origin root with the
/// application's path inserted. Serve those aliases when Liwan runs under a
/// base path, so clients that try the root first still find the endpoints.
pub fn root_routes(state: &RouterState) -> axum::Router<()> {
    let base_path = state.config.base_path();
    if base_path.is_empty() {
        return axum::Router::new();
    }

    async fn respond(future: impl std::future::Future<Output = Result<Json<Value>, ApiError>>) -> Response {
        future.await.into_response()
    }

    let as_state = state.clone();
    let oidc_state = state.clone();
    let resource_state = state.clone();
    axum::Router::new()
        .route(
            &format!("/.well-known/oauth-authorization-server{base_path}"),
            axum::routing::get(move || {
                let state = as_state.clone();
                async move { respond(authorization_server_metadata(State(state))).await }
            }),
        )
        .route(
            &format!("/.well-known/openid-configuration{base_path}"),
            axum::routing::get(move || {
                let state = oidc_state.clone();
                async move { respond(authorization_server_metadata(State(state))).await }
            }),
        )
        .route(
            &format!("/.well-known/oauth-protected-resource{base_path}/mcp"),
            axum::routing::get(move || {
                let state = resource_state.clone();
                async move { respond(protected_resource_metadata(State(state))).await }
            }),
        )
}

/// Signing out of the dashboard also disconnects that user's agents. Without
/// this, a bearer token keeps working after the user logs out to contain a
/// suspected compromise.
pub(crate) async fn disconnect_user(app: &std::sync::Arc<Liwan>, username: &str) {
    let oauth = app.oauth.clone();
    let sessions = app.sessions.clone();
    let username = username.to_string();
    let result = spawn_blocking(move || {
        let session_ids = oauth.revoke_user_tokens(&username, Timestamp::now())?;
        for id in session_ids {
            sessions.delete(&id)?;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await;
    let result = match result {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "failed to disconnect MCP agents on logout");
            return;
        }
    };
    if let Err(error) = result {
        tracing::warn!(%error, "failed to disconnect MCP agents on logout");
    }
}

fn issuer(config: &Config) -> &str {
    config.base_url.trim_end_matches('/')
}

fn public_url(config: &Config, path: &str) -> Result<Url, ApiError> {
    config.public_url(path).map_err(|error| {
        tracing::error!(%error, "failed to build public MCP URL");
        ApiError::from(StatusCode::INTERNAL_SERVER_ERROR)
    })
}

fn mcp_url(config: &Config) -> Result<String, ApiError> {
    Ok(public_url(config, "/mcp")?.to_string())
}

pub(crate) async fn authorization_server_metadata(State(state): State<RouterState>) -> Result<Json<Value>, ApiError> {
    let config = &state.config;
    Ok(Json(json!({
        "issuer": issuer(config),
        "authorization_endpoint": public_url(config, "/api/dashboard/oauth/authorize")?.to_string(),
        "token_endpoint": public_url(config, "/oauth/token")?.to_string(),
        "revocation_endpoint": public_url(config, "/oauth/revoke")?.to_string(),
        "registration_endpoint": public_url(config, "/oauth/register")?.to_string(),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_methods_supported": ["none"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": [SCOPE],
        "authorization_response_iss_parameter_supported": true,
        "client_id_metadata_document_supported": false,
    })))
}

pub(crate) async fn protected_resource_metadata(State(state): State<RouterState>) -> Result<Json<Value>, ApiError> {
    let config = &state.config;
    Ok(Json(json!({
        "resource": mcp_url(config)?,
        "authorization_servers": [issuer(config)],
        "scopes_supported": [SCOPE],
        "bearer_methods_supported": ["header"],
        "resource_name": "Liwan analytics",
    })))
}

#[derive(Deserialize)]
struct RegistrationRequest {
    #[serde(default)]
    client_name: Option<String>,
    redirect_uris: Vec<String>,
    #[serde(default)]
    application_type: Option<String>,
    #[serde(default)]
    grant_types: Option<Vec<String>>,
    #[serde(default)]
    response_types: Option<Vec<String>>,
    #[serde(default)]
    token_endpoint_auth_method: Option<String>,
}

fn valid_redirect_uri(uri: &str) -> bool {
    let Ok(url) = Url::parse(uri) else { return false };
    if url.fragment().is_some() || !matches!(url.scheme(), "https" | "http") {
        return false;
    }
    url.scheme() == "https" || is_loopback(&url)
}

fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]" | "::1"))
}

/// Loopback clients register an ephemeral port. Match any port on the same host
/// and path, as required by RFC 8252 section 7.3.
fn redirect_matches(registered: &str, requested: &str) -> bool {
    if registered == requested {
        return true;
    }
    let (Ok(registered), Ok(requested)) = (Url::parse(registered), Url::parse(requested)) else {
        return false;
    };
    if !valid_redirect_uri(registered.as_str()) || !valid_redirect_uri(requested.as_str()) {
        return false;
    }
    is_loopback(&registered)
        && is_loopback(&requested)
        && registered.scheme() == requested.scheme()
        && registered.host_str() == requested.host_str()
        && registered.path() == requested.path()
        && registered.query() == requested.query()
}

fn oauth_error(error: &str, description: &str, status: StatusCode) -> Response {
    (
        status,
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::PRAGMA, HeaderValue::from_static("no-cache")),
        ],
        Json(json!({ "error": error, "error_description": description })),
    )
        .into_response()
}

async fn register(State(state): State<RouterState>, Json(request): Json<RegistrationRequest>) -> Response {
    if request.redirect_uris.is_empty() || request.redirect_uris.len() > 10 {
        return oauth_error(
            "invalid_client_metadata",
            "Provide between 1 and 10 redirect URIs",
            StatusCode::BAD_REQUEST,
        );
    }
    if request.redirect_uris.iter().any(|uri| !valid_redirect_uri(uri)) {
        return oauth_error(
            "invalid_client_metadata",
            "Redirect URIs must be HTTPS or a loopback URL, without a fragment",
            StatusCode::BAD_REQUEST,
        );
    }
    if request.token_endpoint_auth_method.as_deref().is_some_and(|method| method != "none") {
        return oauth_error("invalid_client_metadata", "Only public clients are supported", StatusCode::BAD_REQUEST);
    }
    if request.application_type.as_deref().is_some_and(|kind| kind != "native" && kind != "web") {
        return oauth_error("invalid_client_metadata", "Unknown application type", StatusCode::BAD_REQUEST);
    }
    if request.grant_types.as_ref().is_some_and(|grants| grants.is_empty()) {
        return oauth_error("invalid_request", "grant_types must not be empty", StatusCode::BAD_REQUEST);
    }
    if request.response_types.as_ref().is_some_and(|responses| responses.is_empty()) {
        return oauth_error("invalid_request", "response_types must not be empty", StatusCode::BAD_REQUEST);
    }
    if request.grant_types.iter().flatten().any(|grant| grant != "authorization_code" && grant != "refresh_token") {
        return oauth_error("invalid_client_metadata", "Unsupported grant type", StatusCode::BAD_REQUEST);
    }
    if request.response_types.iter().flatten().any(|response| response != "code") {
        return oauth_error("invalid_client_metadata", "Unsupported response type", StatusCode::BAD_REQUEST);
    }

    let client_id = format!("liwan_{}", session_token());
    let client_name = request.client_name.unwrap_or_default().chars().take(120).collect::<String>();
    let client_name = if client_name.is_empty() { "MCP client".to_string() } else { client_name };
    let redirect_uris = request.redirect_uris;
    let created_at = Timestamp::now();
    let oauth = state.app.oauth.clone();
    let client = spawn_blocking(move || {
        if let Err(error) = oauth.cleanup(Timestamp::now()) {
            tracing::warn!(%error, "failed to clean up expired MCP authorizations");
        }
        oauth.register_client(&client_id, &client_name, &redirect_uris, created_at)
    })
    .await
    .map_err(|_| ApiError::from(StatusCode::INTERNAL_SERVER_ERROR))
    .and_then(|result| result.map_err(|_| ApiError::from(StatusCode::INTERNAL_SERVER_ERROR)));
    let client = match client {
        Ok(client) => client,
        Err(error) => return error.into_response(),
    };

    (
        StatusCode::CREATED,
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::PRAGMA, HeaderValue::from_static("no-cache")),
        ],
        Json(json!({
            "client_id": client.client_id,
            "client_name": client.client_name,
            "redirect_uris": client.redirect_uris,
            "application_type": "native",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
            "scope": SCOPE,
            "client_id_issued_at": client.created_at.as_second(),
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize, Serialize)]
struct AuthorizationParams {
    #[serde(default)]
    response_type: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    code_challenge: Option<String>,
    #[serde(default)]
    code_challenge_method: Option<String>,
}

#[derive(Debug)]
struct ValidAuthorization {
    client_id: String,
    client_name: String,
    redirect_uri: String,
    state: String,
    code_challenge: String,
    scope: String,
    resource: String,
}

fn valid_pkce_challenge(challenge: &str) -> bool {
    (43..=128).contains(&challenge.len())
        && challenge.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
}

#[allow(clippy::result_large_err)]
async fn validate_authorization(
    state: &RouterState,
    params: &AuthorizationParams,
) -> Result<ValidAuthorization, Response> {
    if params.response_type.as_deref() != Some("code") {
        return Err(oauth_error(
            "unsupported_response_type",
            "Only response_type=code is supported",
            StatusCode::BAD_REQUEST,
        ));
    }
    let (Some(client_id), Some(redirect_uri), Some(state_param), Some(challenge)) = (
        params.client_id.as_deref(),
        params.redirect_uri.as_deref(),
        params.state.as_deref(),
        params.code_challenge.as_deref(),
    ) else {
        return Err(oauth_error("invalid_request", "Missing authorization parameters", StatusCode::BAD_REQUEST));
    };
    if !valid_pkce_challenge(challenge) || params.code_challenge_method.as_deref() != Some("S256") {
        return Err(oauth_error("invalid_request", "PKCE with the S256 method is required", StatusCode::BAD_REQUEST));
    }
    if state_param.is_empty() || state_param.len() > 512 {
        return Err(oauth_error("invalid_request", "Invalid state parameter", StatusCode::BAD_REQUEST));
    }
    let expected_resource = mcp_url(&state.config).map_err(IntoResponse::into_response)?;
    let resource = match params.resource.as_deref() {
        Some(resource) if resource == expected_resource => resource.to_string(),
        Some(_) => return Err(oauth_error("invalid_request", "Unknown resource", StatusCode::BAD_REQUEST)),
        None => expected_resource,
    };

    let oauth = state.app.oauth.clone();
    let client_id = client_id.to_string();
    let client = spawn_blocking(move || oauth.get_client(&client_id))
        .await
        .map_err(|_| ApiError::from(StatusCode::INTERNAL_SERVER_ERROR))
        .and_then(|result| result.map_err(|_| ApiError::from(StatusCode::INTERNAL_SERVER_ERROR)))
        .map_err(IntoResponse::into_response)?
        .ok_or_else(|| oauth_error("invalid_client", "Unknown client", StatusCode::BAD_REQUEST))?;
    if !client.redirect_uris.iter().any(|registered| redirect_matches(registered, redirect_uri)) {
        return Err(oauth_error("invalid_request", "Unregistered redirect URI", StatusCode::BAD_REQUEST));
    }

    Ok(ValidAuthorization {
        client_id: client.client_id,
        client_name: client.client_name,
        redirect_uri: redirect_uri.to_string(),
        state: state_param.to_string(),
        code_challenge: challenge.to_string(),
        scope: SCOPE.to_string(),
        resource,
    })
}

fn redirect_with(params: &ValidAuthorization, pairs: &[(&str, &str)], config: &Config) -> Response {
    let Ok(mut url) = Url::parse(&params.redirect_uri) else {
        return oauth_error("invalid_request", "Invalid redirect URI", StatusCode::BAD_REQUEST);
    };
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
        query.append_pair("state", &params.state);
        query.append_pair("iss", issuer(config));
    }
    Redirect::to(url.as_str()).into_response()
}

fn login_redirect(config: &Config, uri: &axum::http::Uri) -> Response {
    let mut return_to = uri.path().to_string();
    if let Some(query) = uri.query() {
        return_to.push('?');
        return_to.push_str(query);
    }
    let Ok(mut login) = public_url(config, "/login") else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    login.query_pairs_mut().append_pair("returnTo", &return_to);
    Redirect::to(login.as_str()).into_response()
}

async fn authorize(
    State(state): State<RouterState>,
    OriginalUri(uri): OriginalUri,
    MaybeAuth(user): MaybeAuth,
    MaybeSessionId(browser_session): MaybeSessionId,
    Query(params): Query<AuthorizationParams>,
) -> Response {
    let Some(user) = user else { return login_redirect(&state.config, &uri) };
    let Some(browser_session) = browser_session else { return StatusCode::UNAUTHORIZED.into_response() };
    let authorized = match validate_authorization(&state, &params).await {
        Ok(authorized) => authorized,
        Err(response) => return response,
    };

    // Keep every authorization parameter on the server. The browser only gets
    // an opaque id, bound to its own session, so a forged consent POST cannot
    // approve a request the user never saw.
    let request_id = session_token();
    let request_hash = blake3::hash(request_id.as_bytes()).to_hex().to_string();
    let oauth = state.app.oauth.clone();
    let (client_id, redirect_uri, challenge, scope, resource, state_param, username) = (
        authorized.client_id.clone(),
        authorized.redirect_uri.clone(),
        authorized.code_challenge.clone(),
        authorized.scope.clone(),
        authorized.resource.clone(),
        authorized.state.clone(),
        user.username.clone(),
    );
    let expires_at = Timestamp::now() + jiff::SignedDuration::from_secs(CODE_LIFETIME.as_secs() as i64);
    let stored = spawn_blocking(move || {
        oauth.create_authorization_request(
            &request_hash,
            &browser_session,
            &username,
            &client_id,
            &redirect_uri,
            &challenge,
            &scope,
            &resource,
            &state_param,
            expires_at,
        )
    })
    .await;
    match stored {
        Ok(Ok(())) => consent_page(&state, &authorized, &user.username, &request_id),
        Ok(Err(error)) => {
            tracing::error!(%error, "failed to store MCP authorization request");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(error) => {
            tracing::error!(%error, "failed to store MCP authorization request");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

fn consent_page(state: &RouterState, params: &ValidAuthorization, username: &str, request_id: &str) -> Response {
    let destination = Url::parse(&params.redirect_uri)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .unwrap_or_else(|| "an unknown destination".to_string());
    let hidden = format!(r#"<input type="hidden" name="request" value="{}">"#, escape_html(request_id));
    let action = state.config.path("/api/dashboard/oauth/authorize");
    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Connect an agent to Liwan</title></head>
<body style="font:16px/1.5 system-ui,sans-serif;max-width:34rem;margin:10vh auto;padding:0 1rem;color:#222">
<h1>Connect an agent to Liwan</h1>
<p><strong>{}</strong> asks to access your Liwan analytics as <strong>{}</strong>.</p>
<p>The approval code will be sent to <strong>{}</strong>. Only approve a connection you just started from an agent you trust. The agent can read your reports and, if you are an administrator, change Liwan's settings.</p>
<form method="post" action="{}">{hidden}
<button type="submit" name="decision" value="approve" style="padding:.6rem 1.2rem">Allow</button>
<button type="submit" name="decision" value="deny" style="padding:.6rem 1.2rem">Deny</button>
</form></body></html>"#,
        escape_html(&params.client_name),
        escape_html(username),
        escape_html(&destination),
        escape_html(&action),
    );
    Html(html).into_response()
}

#[derive(Deserialize)]
struct ConsentForm {
    #[serde(default)]
    request: String,
    #[serde(default)]
    decision: String,
}

async fn consent(
    State(state): State<RouterState>,
    MaybeAuth(user): MaybeAuth,
    MaybeSessionId(browser_session): MaybeSessionId,
    Form(form): Form<ConsentForm>,
) -> Response {
    let (Some(user), Some(browser_session)) = (user, browser_session) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let request_hash = blake3::hash(form.request.as_bytes()).to_hex().to_string();
    let oauth = state.app.oauth.clone();
    let claimed = spawn_blocking(move || oauth.consume_authorization_request(&request_hash, Timestamp::now())).await;
    let pending = match claimed {
        Ok(Ok(Some(pending))) => pending,
        Ok(Ok(None)) => {
            return oauth_error("invalid_request", "Unknown or expired approval request", StatusCode::BAD_REQUEST);
        }
        Ok(Err(error)) => {
            tracing::error!(%error, "failed to read MCP approval request");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        Err(error) => {
            tracing::error!(%error, "failed to read MCP approval request");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    // The request is bound to the browser session that saw the consent page.
    if pending.session_id != browser_session || pending.username.to_lowercase() != user.username.to_lowercase() {
        return StatusCode::UNAUTHORIZED.into_response();
    }

    let authorized = ValidAuthorization {
        client_id: pending.client_id,
        client_name: String::new(),
        redirect_uri: pending.redirect_uri,
        state: pending.state,
        code_challenge: pending.code_challenge,
        scope: pending.scope,
        resource: pending.resource,
    };
    if form.decision != "approve" {
        return redirect_with(&authorized, &[("error", "access_denied")], &state.config);
    }

    let code = session_token();
    let hash = blake3::hash(code.as_bytes()).to_hex().to_string();
    let oauth = state.app.oauth.clone();
    let client_id = authorized.client_id.clone();
    let redirect_uri = authorized.redirect_uri.clone();
    let challenge = authorized.code_challenge.clone();
    let scope = authorized.scope.clone();
    let resource = authorized.resource.clone();
    let username = user.username.clone();
    let expires_at = Timestamp::now() + jiff::SignedDuration::from_secs(CODE_LIFETIME.as_secs() as i64);
    let stored = spawn_blocking(move || {
        oauth.create_code(&hash, &client_id, &redirect_uri, &challenge, &scope, &resource, &username, expires_at)
    })
    .await;
    match stored {
        Ok(Ok(())) => redirect_with(&authorized, &[("code", &code)], &state.config),
        Ok(Err(error)) => {
            tracing::error!(%error, "failed to store MCP authorization code");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
        Err(error) => {
            tracing::error!(%error, "failed to store MCP authorization code");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Deserialize)]
struct TokenRequest {
    grant_type: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
    #[serde(default)]
    code_verifier: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    resource: Option<String>,
}

fn token_error(error: &str, description: &str) -> Response {
    oauth_error(error, description, StatusCode::BAD_REQUEST)
}

fn pkce_matches(challenge: &str, verifier: &str) -> bool {
    if verifier.len() < 43
        || verifier.len() > 128
        || !verifier.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~'))
    {
        return false;
    }
    let digest = Sha256::digest(verifier.as_bytes());
    let actual = URL_SAFE_NO_PAD.encode(digest);
    bool::from(actual.as_bytes().ct_eq(challenge.as_bytes()))
}

async fn create_session(app: &std::sync::Arc<Liwan>, username: &str) -> anyhow::Result<String> {
    let session_id = session_token();
    let sessions = app.sessions.clone();
    let username = username.to_string();
    let expires_at = Timestamp::now() + jiff::SignedDuration::from_secs(app.config.session_duration().as_secs() as i64);
    let id = session_id.clone();
    spawn_blocking(move || sessions.create(&id, &username, expires_at, None, None, None)).await??;
    Ok(session_id)
}

/// Issue a fresh access token and refresh token for one MCP session.
async fn issue_tokens(
    state: &RouterState,
    client_id: &str,
    username: &str,
    session_id: &str,
    scope: &str,
    resource: &str,
) -> anyhow::Result<(String, String, u64)> {
    let access_token = format!("mcp_at_{}", session_token());
    let refresh_token = format!("mcp_rt_{}", session_token());
    let now = Timestamp::now();
    let access_hash = blake3::hash(access_token.as_bytes()).to_hex().to_string();
    let refresh_hash = blake3::hash(refresh_token.as_bytes()).to_hex().to_string();
    let access_expires = now + jiff::SignedDuration::from_secs(ACCESS_TOKEN_LIFETIME.as_secs() as i64);
    let refresh_expires = now + jiff::SignedDuration::from_secs(state.config.session_duration().as_secs() as i64);
    let oauth = state.app.oauth.clone();
    let (client_id, username, session_id, scope, resource) =
        (client_id.to_string(), username.to_string(), session_id.to_string(), scope.to_string(), resource.to_string());
    spawn_blocking(move || {
        oauth.create_token(
            &access_hash,
            TokenKind::Access,
            &client_id,
            &username,
            &session_id,
            &scope,
            &resource,
            access_expires,
        )?;
        oauth.create_token(
            &refresh_hash,
            TokenKind::Refresh,
            &client_id,
            &username,
            &session_id,
            &scope,
            &resource,
            refresh_expires,
        )
    })
    .await??;
    Ok((access_token, refresh_token, ACCESS_TOKEN_LIFETIME.as_secs()))
}

fn token_response(access_token: &str, refresh_token: &str, expires_in: u64, scope: &str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (header::PRAGMA, HeaderValue::from_static("no-cache")),
        ],
        Json(json!({
            "access_token": access_token,
            "token_type": "Bearer",
            "expires_in": expires_in,
            "refresh_token": refresh_token,
            "scope": scope,
        })),
    )
        .into_response()
}

async fn token(State(state): State<RouterState>, Form(request): Form<TokenRequest>) -> Response {
    let expected_resource = match mcp_url(&state.config) {
        Ok(resource) => resource,
        Err(error) => return error.into_response(),
    };
    if let Some(resource) = request.resource.as_deref()
        && resource != expected_resource
    {
        return token_error("invalid_request", "Unknown resource");
    }

    match request.grant_type.as_str() {
        "authorization_code" => {
            let (Some(code), Some(client_id), Some(redirect_uri), Some(verifier)) = (
                request.code.as_deref(),
                request.client_id.as_deref(),
                request.redirect_uri.as_deref(),
                request.code_verifier.as_deref(),
            ) else {
                return token_error("invalid_request", "Missing authorization_code parameters");
            };
            let hash = blake3::hash(code.as_bytes()).to_hex().to_string();
            let oauth = state.app.oauth.clone();
            let lookup_hash = hash.clone();
            let candidate = spawn_blocking(move || oauth.get_code(&lookup_hash, Timestamp::now())).await;
            let candidate = match candidate {
                Ok(Ok(candidate)) => candidate,
                Ok(Err(error)) => {
                    tracing::error!(%error, "failed to read MCP authorization code");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                Err(error) => {
                    tracing::error!(%error, "failed to read MCP authorization code");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            let Some(candidate) = candidate else {
                return token_error("invalid_grant", "Invalid or expired authorization code");
            };
            // Validate before burning the code: a caller who only saw the code
            // cannot invalidate the real client's exchange.
            if candidate.client_id != client_id
                || !redirect_matches(&candidate.redirect_uri, redirect_uri)
                || !pkce_matches(&candidate.code_challenge, verifier)
                || candidate.resource != expected_resource
            {
                return token_error("invalid_grant", "Authorization code does not match the client or PKCE verifier");
            }
            let oauth = state.app.oauth.clone();
            let consume_hash = hash.clone();
            let consumed = spawn_blocking(move || oauth.consume_code(&consume_hash, Timestamp::now())).await;
            let consumed = match consumed {
                Ok(Ok(consumed)) => consumed,
                Ok(Err(error)) => {
                    tracing::error!(%error, "failed to consume MCP authorization code");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                Err(error) => {
                    tracing::error!(%error, "failed to consume MCP authorization code");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            let Some(consumed) = consumed else {
                return token_error("invalid_grant", "Authorization code was already used");
            };
            let session_id = match create_session(&state.app, &consumed.username).await {
                Ok(session_id) => session_id,
                Err(error) => {
                    tracing::error!(%error, "failed to create MCP session");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            match issue_tokens(
                &state,
                &consumed.client_id,
                &consumed.username,
                &session_id,
                &consumed.scope,
                &consumed.resource,
            )
            .await
            {
                Ok((access, refresh, expires_in)) => token_response(&access, &refresh, expires_in, &consumed.scope),
                Err(error) => {
                    tracing::error!(%error, "failed to issue MCP tokens");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
            }
        }
        "refresh_token" => {
            let Some(refresh_token) = request.refresh_token.as_deref() else {
                return token_error("invalid_request", "Missing refresh token");
            };
            // Refresh tokens are bound to the client they were issued to. Public
            // clients must identify themselves, just as on authorization_code.
            let Some(client_id) = request.client_id.clone() else {
                return token_error("invalid_request", "Missing client_id for refresh grant");
            };
            let hash = blake3::hash(refresh_token.as_bytes()).to_hex().to_string();
            let oauth = state.app.oauth.clone();
            let claim_hash = hash.clone();
            let resource = expected_resource.clone();
            let claimed = spawn_blocking(move || {
                oauth.rotate_refresh_token(&claim_hash, Some(&client_id), &resource, Timestamp::now())
            })
            .await;
            let stored = match claimed {
                Ok(Ok(stored)) => stored,
                Ok(Err(error)) => {
                    tracing::error!(%error, "failed to rotate MCP refresh token");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                Err(error) => {
                    tracing::error!(%error, "failed to rotate MCP refresh token");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            let Some(stored) = stored else {
                // Only a replay of a revoked, unexpired refresh token suggests
                // theft. Expired or otherwise invalid refreshes just fail the
                // request without revoking the whole token family.
                let oauth = state.app.oauth.clone();
                let owner_hash = hash.clone();
                let owner = spawn_blocking(move || oauth.revoked_refresh_owner(&owner_hash, Timestamp::now())).await;
                if let Ok(Ok(Some(owner))) = owner {
                    let sessions = state.app.sessions.clone();
                    let session_id = owner.session_id;
                    let revoke_session = session_id.clone();
                    let oauth = state.app.oauth.clone();
                    if let Err(error) = spawn_blocking(move || {
                        oauth.revoke_session_tokens(&revoke_session, Timestamp::now())?;
                        sessions.delete(&session_id)
                    })
                    .await
                    {
                        tracing::error!(%error, "failed to revoke replayed MCP token family");
                    }
                }
                return token_error("invalid_grant", "Invalid or expired refresh token");
            };
            let sessions = state.app.sessions.clone();
            let session_id = stored.session_id.clone();
            let user = match spawn_blocking(move || sessions.get(&session_id)).await {
                Ok(Ok(Some(user))) => user,
                Ok(Ok(None)) => return token_error("invalid_grant", "The signed-in session has ended"),
                Ok(Err(error)) => {
                    tracing::error!(%error, "failed to read MCP session");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                Err(error) => {
                    tracing::error!(%error, "failed to read MCP session");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            };
            match issue_tokens(
                &state,
                &stored.client_id,
                &user.username,
                &stored.session_id,
                &stored.scope,
                &stored.resource,
            )
            .await
            {
                Ok((access, refresh, expires_in)) => token_response(&access, &refresh, expires_in, &stored.scope),
                Err(error) => {
                    tracing::error!(%error, "failed to rotate MCP tokens");
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                }
            }
        }
        other => {
            let _ = other;
            token_error("unsupported_grant_type", "Only authorization_code and refresh_token are supported")
        }
    }
}

#[derive(Deserialize)]
struct RevokeRequest {
    token: String,
    #[serde(default)]
    token_type_hint: Option<String>,
}

async fn revoke(State(state): State<RouterState>, Form(request): Form<RevokeRequest>) -> Response {
    let hash = blake3::hash(request.token.as_bytes()).to_hex().to_string();
    let preferred = match request.token_type_hint.as_deref() {
        Some("refresh_token") => TokenKind::Refresh,
        _ => TokenKind::Access,
    };
    let oauth = state.app.oauth.clone();
    let lookup_hash = hash.clone();
    let stored = match spawn_blocking(move || oauth.get_token(&lookup_hash, preferred, Timestamp::now())).await {
        Ok(Ok(stored)) => stored,
        Ok(Err(error)) => {
            tracing::error!(%error, "failed to read MCP token");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        Err(error) => {
            tracing::error!(%error, "failed to read MCP token");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    let stored = match stored {
        Some(stored) => Some(stored),
        None => {
            let oauth = state.app.oauth.clone();
            let other = if preferred == TokenKind::Access { TokenKind::Refresh } else { TokenKind::Access };
            let lookup_hash = hash.clone();
            match spawn_blocking(move || oauth.get_token(&lookup_hash, other, Timestamp::now())).await {
                Ok(Ok(stored)) => stored,
                _ => None,
            }
        }
    };
    if let Some(stored) = stored {
        let oauth = state.app.oauth.clone();
        let session_id = stored.session_id.clone();
        let revoke_session = session_id.clone();
        let revoke_hash = hash.clone();
        let revoked = spawn_blocking(move || {
            let kind = oauth.revoke_token(&revoke_hash, Timestamp::now())?;
            oauth.revoke_session_tokens(&revoke_session, Timestamp::now())?;
            Ok::<_, anyhow::Error>(kind)
        })
        .await;
        match revoked {
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => {
                return oauth_error("invalid_request", "Token was already revoked", StatusCode::BAD_REQUEST);
            }
            Ok(Err(error)) => {
                tracing::error!(%error, "failed to revoke MCP token");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            Err(error) => {
                tracing::error!(%error, "failed to revoke MCP token");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
        let sessions = state.app.sessions.clone();
        if let Err(error) = spawn_blocking(move || sessions.delete(&session_id)).await {
            tracing::error!(%error, "failed to expire MCP session");
        }
    }
    StatusCode::OK.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_redirects_match_any_port() {
        assert!(redirect_matches("http://127.0.0.1:6276/oauth/callback", "http://127.0.0.1:53122/oauth/callback"));
        assert!(!redirect_matches("http://127.0.0.1:6276/oauth/callback", "http://127.0.0.1:53122/other"));
        assert!(!redirect_matches("https://example.com/cb", "https://evil.example/cb"));
        assert!(valid_redirect_uri("https://example.com/cb"));
        assert!(!valid_redirect_uri("javascript:alert(1)"));
    }

    #[test]
    fn pkce_uses_s256() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert!(pkce_matches(&challenge, verifier));
        assert!(!pkce_matches(&challenge, "a-different-verifier-that-is-long-enough-000000"));
    }
}
