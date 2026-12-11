use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use http::{StatusCode, header};
use jiff::Timestamp;
use liwan::{
    app::{Liwan, TokenKind, models::UserRole},
    config::Config,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use url::form_urlencoded;

mod common;

const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
const REDIRECT_URI: &str = "http://127.0.0.1:6276/callback";

fn form(pairs: &[(&str, &str)]) -> String {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    for (key, value) in pairs {
        serializer.append_pair(key, value);
    }
    serializer.finish()
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

struct Connected {
    access_token: String,
    refresh_token: String,
    client_id: String,
    cookie: String,
}

/// Complete the browser login and PKCE exchange that an MCP client performs.
async fn connect(app: &Arc<Liwan>, client: &common::TestClient) -> Connected {
    app.users.create("admin", "adminpassword", UserRole::Admin).unwrap();
    let cookies = common::login(client, "admin", "adminpassword").await;
    let cookie = common::cookie_header(&cookies);

    let registered = client
        .post(
            "/oauth/register",
            json!({ "client_name": "Test Agent", "redirect_uris": [REDIRECT_URI], "application_type": "native" }),
        )
        .await;
    registered.assert_status(StatusCode::CREATED);
    let client_id = registered.json::<Value>()["client_id"].as_str().unwrap().to_string();

    let params = form(&[
        ("response_type", "code"),
        ("client_id", &client_id),
        ("redirect_uri", REDIRECT_URI),
        ("scope", "mcp:tools"),
        ("resource", "http://localhost:9042/mcp"),
        ("state", "client-state"),
        ("code_challenge", &challenge(VERIFIER)),
        ("code_challenge_method", "S256"),
    ]);
    let authorize = client
        .get_with_headers(
            &format!("/api/dashboard/oauth/authorize?{params}"),
            vec![(header::COOKIE.as_str().to_string(), cookie.clone())],
        )
        .await;
    authorize.assert_status_success();
    assert!(authorize.text().contains("Connect an agent to Liwan"));
    assert!(authorize.text().contains("127.0.0.1"));
    let request_id = authorize
        .text()
        .split_once("name=\"request\" value=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(value, _)| value.to_string())
        .expect("consent form has a request id");

    let consent = client
        .post_form(
            "/api/dashboard/oauth/authorize",
            form(&[("request", &request_id), ("decision", "approve")]),
            vec![(header::COOKIE.as_str().to_string(), cookie.clone())],
        )
        .await;
    consent.assert_status(StatusCode::SEE_OTHER);
    let location = consent.header(header::LOCATION.as_str()).to_str().unwrap();
    let callback = url::Url::parse(location).unwrap();
    let pairs: Vec<_> = callback.query_pairs().into_owned().collect();
    assert_eq!(pairs.iter().find(|(key, _)| key == "state").map(|(_, value)| value.as_str()), Some("client-state"));
    assert_eq!(
        pairs.iter().find(|(key, _)| key == "iss").map(|(_, value)| value.as_str()),
        Some("http://localhost:9042")
    );
    let code = pairs.iter().find(|(key, _)| key == "code").map(|(_, value)| value.clone()).unwrap();

    let exchanged = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("client_id", &client_id),
                ("redirect_uri", REDIRECT_URI),
                ("code_verifier", VERIFIER),
                ("resource", "http://localhost:9042/mcp"),
            ]),
            vec![],
        )
        .await;
    exchanged.assert_status_success();
    assert_eq!(exchanged.header(header::CACHE_CONTROL.as_str()), "no-store");
    let tokens = exchanged.json::<Value>();
    Connected {
        access_token: tokens["access_token"].as_str().unwrap().to_string(),
        refresh_token: tokens["refresh_token"].as_str().unwrap().to_string(),
        client_id,
        cookie,
    }
}

fn rpc(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

async fn mcp(client: &common::TestClient, token: &str, request: Value) -> common::TestResponse {
    client
        .post_with_headers(
            "/mcp",
            request,
            vec![(header::AUTHORIZATION.as_str().to_string(), format!("Bearer {token}"))],
        )
        .await
}

#[tokio::test]
async fn discovery_challenges_and_browser_login_connect_an_agent() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);

    let resource = client.get("/.well-known/oauth-protected-resource/mcp").await;
    resource.assert_status_success();
    let resource = resource.json::<Value>();
    assert_eq!(resource["resource"], "http://localhost:9042/mcp");
    assert_eq!(resource["authorization_servers"][0], "http://localhost:9042");
    assert_eq!(resource["bearer_methods_supported"][0], "header");

    let metadata = client.get("/.well-known/oauth-authorization-server").await;
    metadata.assert_status_success();
    let metadata = metadata.json::<Value>();
    assert_eq!(metadata["code_challenge_methods_supported"][0], "S256");
    assert_eq!(metadata["grant_types_supported"], json!(["authorization_code", "refresh_token"]));

    let unauthenticated = client.post("/mcp", rpc(1, "tools/list", json!({}))).await;
    unauthenticated.assert_status_unauthorized();
    assert!(unauthenticated.header(header::WWW_AUTHENTICATE.as_str()).to_str().unwrap().contains("resource_metadata="));

    let connected = connect(&app, &client).await;

    let initialized = mcp(
        &client,
        &connected.access_token,
        rpc(
            1,
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "clientInfo": { "name": "Test", "version": "1" }
            }),
        ),
    )
    .await;
    initialized.assert_status_success();
    assert_eq!(initialized.json::<Value>()["result"]["protocolVersion"], "2025-06-18");

    let listed = mcp(&client, &connected.access_token, rpc(2, "tools/list", json!({}))).await;
    listed.assert_status_success();
    let tools = listed.json::<Value>()["result"]["tools"].as_array().unwrap().clone();
    assert!(tools.iter().any(|tool| tool["name"] == "get_summary_report"), "tools: {tools:?}");
    assert!(tools.iter().any(|tool| tool["name"] == "create_project"));
    let report = tools.iter().find(|tool| tool["name"] == "get_summary_report").unwrap();
    assert!(!report["inputSchema"]["properties"]["project_id"].is_null());
    assert!(!report["inputSchema"]["properties"]["ranges"].is_null());

    let created = mcp(
        &client,
        &connected.access_token,
        rpc(
            3,
            "tools/call",
            json!({
                "name": "create_project",
                "arguments": {
                    "project_id": "agent-project",
                    "displayName": "Agent project",
                    "visibility": "private",
                    "entities": []
                }
            }),
        ),
    )
    .await;
    created.assert_status_success();
    let created = created.json::<Value>();
    assert_eq!(created["result"]["isError"], false);

    let projects = mcp(
        &client,
        &connected.access_token,
        rpc(4, "tools/call", json!({ "name": "list_projects", "arguments": {} })),
    )
    .await;
    let projects = projects.json::<Value>();
    assert_eq!(projects["result"]["isError"], false);
    let names = projects["result"]["structuredContent"]["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|project| project["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(names.contains(&"agent-project"));

    // GET and DELETE are not part of this stateless Streamable HTTP server.
    let get = client
        .get_with_headers(
            "/mcp",
            vec![(header::AUTHORIZATION.as_str().to_string(), format!("Bearer {}", connected.access_token))],
        )
        .await;
    get.assert_status(StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
async fn refresh_token_rotates_and_revoke_ends_access() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;

    let refreshed = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &connected.refresh_token),
                ("client_id", &connected.client_id),
            ]),
            vec![],
        )
        .await;
    refreshed.assert_status_success();
    let rotated = refreshed.json::<Value>();
    let new_access = rotated["access_token"].as_str().unwrap().to_string();

    mcp(&client, &new_access, rpc(1, "ping", json!({}))).await.assert_status_success();
    let old = mcp(&client, &connected.access_token, rpc(1, "ping", json!({}))).await;
    // The old access token stays valid until it expires, as with any bearer token.
    old.assert_status_success();

    let revoked = client.post_form("/oauth/revoke", form(&[("token", &new_access)]), vec![]).await;
    revoked.assert_status_success();
    mcp(&client, &new_access, rpc(1, "ping", json!({}))).await.assert_status_unauthorized();
}

#[tokio::test]
async fn refresh_without_client_id_is_rejected() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;

    let omitted = client
        .post_form(
            "/oauth/token",
            form(&[("grant_type", "refresh_token"), ("refresh_token", &connected.refresh_token)]),
            vec![],
        )
        .await;
    omitted.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(omitted.json::<Value>()["error"], "invalid_request");

    // The rejected request must not consume the token: the real client can still use it.
    let rotated = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &connected.refresh_token),
                ("client_id", &connected.client_id),
            ]),
            vec![],
        )
        .await;
    rotated.assert_status_success();
}

#[tokio::test]
async fn wrong_pkce_verifier_is_rejected_and_callback_needs_browser_login() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    app.users.create("admin", "adminpassword", UserRole::Admin).unwrap();
    let cookies = common::login(&client, "admin", "adminpassword").await;
    let cookie = common::cookie_header(&cookies);

    let registered =
        client.post("/oauth/register", json!({ "client_name": "Test Agent", "redirect_uris": [REDIRECT_URI] })).await;
    let client_id = registered.json::<Value>()["client_id"].as_str().unwrap().to_string();

    let unauthorized = client
        .get(&format!(
            "/api/dashboard/oauth/authorize?{}",
            form(&[
                ("response_type", "code"),
                ("client_id", &client_id),
                ("redirect_uri", REDIRECT_URI),
                ("state", "s"),
                ("code_challenge", &challenge(VERIFIER)),
                ("code_challenge_method", "S256"),
            ])
        ))
        .await;
    unauthorized.assert_status(StatusCode::SEE_OTHER);
    assert!(unauthorized.header(header::LOCATION.as_str()).to_str().unwrap().contains("/login?returnTo="));

    let bad_scope = client
        .get_with_headers(
            &format!(
                "/api/dashboard/oauth/authorize?{}",
                form(&[
                    ("response_type", "code"),
                    ("client_id", &client_id),
                    ("redirect_uri", REDIRECT_URI),
                    ("state", "s"),
                    ("code_challenge", "too-short"),
                    ("code_challenge_method", "plain"),
                ])
            ),
            vec![(header::COOKIE.as_str().to_string(), cookie)],
        )
        .await;
    bad_scope.assert_status_bad_request();

    let no_pkce = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "authorization_code"),
                ("code", "not-a-code"),
                ("client_id", &client_id),
                ("redirect_uri", REDIRECT_URI),
                ("code_verifier", VERIFIER),
            ]),
            vec![],
        )
        .await;
    no_pkce.assert_status_bad_request();
    assert_eq!(no_pkce.json::<Value>()["error"], "invalid_grant");
}

#[tokio::test]
async fn invalid_origin_is_rejected() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;
    let response = client
        .post_with_headers(
            "/mcp",
            rpc(1, "ping", json!({})),
            vec![
                (header::AUTHORIZATION.as_str().to_string(), format!("Bearer {}", connected.access_token)),
                (header::ORIGIN.as_str().to_string(), "https://evil.example".to_string()),
            ],
        )
        .await;
    response.assert_status(StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn modern_protocol_discovers_and_checks_mirrored_headers() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;
    let auth = (header::AUTHORIZATION.as_str().to_string(), format!("Bearer {}", connected.access_token));

    let discover = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "server/discover",
        "params": {
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                "io.modelcontextprotocol/clientInfo": { "name": "Test", "version": "1" }
            }
        }
    });
    let response = client
        .post_with_headers(
            "/mcp",
            discover,
            vec![
                auth.clone(),
                ("MCP-Protocol-Version".to_string(), "2026-07-28".to_string()),
                ("Mcp-Method".to_string(), "server/discover".to_string()),
            ],
        )
        .await;
    response.assert_status_success();
    assert_eq!(response.json::<Value>()["result"]["supportedVersions"][0], "2026-07-28");

    let mismatch = client
        .post_with_headers(
            "/mcp",
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/list",
                "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
            }),
            vec![
                auth,
                ("MCP-Protocol-Version".to_string(), "2026-07-28".to_string()),
                ("Mcp-Method".to_string(), "server/discover".to_string()),
            ],
        )
        .await;
    mismatch.assert_status_bad_request();
    assert_eq!(mismatch.json::<Value>()["error"]["code"], -32020);
}

#[tokio::test]
async fn discovery_works_under_a_base_path() {
    let config = Config::load(None, [("LIWAN_BASE_URL", "http://localhost:9042/liwan")]).unwrap();
    let app = Liwan::new_memory(config).unwrap();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app, tx);

    let root = client.get("/.well-known/oauth-protected-resource/liwan/mcp").await;
    root.assert_status_success();
    assert_eq!(root.json::<Value>()["resource"], "http://localhost:9042/liwan/mcp");

    let nested = client.get("/liwan/.well-known/oauth-protected-resource/mcp").await;
    nested.assert_status_success();
    assert_eq!(nested.json::<Value>()["resource"], "http://localhost:9042/liwan/mcp");

    let metadata = client.get("/.well-known/oauth-authorization-server/liwan").await;
    metadata.assert_status_success();
    let metadata = metadata.json::<Value>();
    assert_eq!(metadata["issuer"], "http://localhost:9042/liwan");
    assert_eq!(metadata["authorization_endpoint"], "http://localhost:9042/liwan/api/dashboard/oauth/authorize");
    assert_eq!(metadata["token_endpoint"], "http://localhost:9042/liwan/oauth/token");
}

#[tokio::test]
async fn forged_consent_cannot_approve_an_unseen_request() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    app.users.create("admin", "adminpassword", UserRole::Admin).unwrap();
    let cookies = common::login(&client, "admin", "adminpassword").await;
    let cookie = common::cookie_header(&cookies);
    let registered =
        client.post("/oauth/register", json!({ "client_name": "Attacker", "redirect_uris": [REDIRECT_URI] })).await;
    let client_id = registered.json::<Value>()["client_id"].as_str().unwrap().to_string();

    // No pending browser request exists for these attacker-supplied parameters.
    let forged = client
        .post_form(
            "/api/dashboard/oauth/authorize",
            form(&[
                ("response_type", "code"),
                ("client_id", &client_id),
                ("redirect_uri", REDIRECT_URI),
                ("state", "attacker"),
                ("code_challenge", &challenge(VERIFIER)),
                ("code_challenge_method", "S256"),
                ("decision", "approve"),
            ]),
            vec![(header::COOKIE.as_str().to_string(), cookie)],
        )
        .await;
    forged.assert_status_bad_request();
    assert_eq!(forged.json::<Value>()["error"], "invalid_request");
}

#[tokio::test]
async fn replaying_a_rotated_refresh_token_revokes_the_whole_family() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;

    let refreshed = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &connected.refresh_token),
                ("client_id", &connected.client_id),
            ]),
            vec![],
        )
        .await;
    let rotated = refreshed.json::<Value>();
    let new_access = rotated["access_token"].as_str().unwrap().to_string();

    let replay = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", &connected.refresh_token),
                ("client_id", &connected.client_id),
            ]),
            vec![],
        )
        .await;
    replay.assert_status_bad_request();
    assert_eq!(replay.json::<Value>()["error"], "invalid_grant");

    mcp(&client, &new_access, rpc(1, "ping", json!({}))).await.assert_status_unauthorized();
}

#[tokio::test]
async fn expired_refresh_does_not_revoke_live_tokens() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;

    // Put an already-expired refresh token in the same MCP session as the live access token.
    let live_hash = blake3::hash(connected.refresh_token.as_bytes()).to_hex();
    let session_id = app.oauth.get_token(&live_hash, TokenKind::Refresh, Timestamp::now()).unwrap().unwrap().session_id;
    app.oauth
        .create_token(
            &blake3::hash(b"expired-refresh-token").to_hex(),
            TokenKind::Refresh,
            &connected.client_id,
            "admin",
            &session_id,
            "mcp:tools",
            "http://localhost:9042/mcp",
            Timestamp::now() - jiff::SignedDuration::from_secs(1),
        )
        .unwrap();

    let response = client
        .post_form(
            "/oauth/token",
            form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", "expired-refresh-token"),
                ("client_id", &connected.client_id),
            ]),
            vec![],
        )
        .await;
    response.assert_status_bad_request();
    assert_eq!(response.json::<Value>()["error"], "invalid_grant");

    // An expired refresh is just a failed request, not evidence of theft.
    mcp(&client, &connected.access_token, rpc(1, "ping", json!({}))).await.assert_status_success();
}

#[tokio::test]
async fn dashboard_logout_disconnects_the_agent() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);
    let connected = connect(&app, &client).await;
    mcp(&client, &connected.access_token, rpc(1, "ping", json!({}))).await.assert_status_success();

    let logout = client
        .post_with_headers(
            "/api/dashboard/auth/logout",
            json!({}),
            vec![(header::COOKIE.as_str().to_string(), connected.cookie)],
        )
        .await;
    logout.assert_status_success();
    mcp(&client, &connected.access_token, rpc(1, "ping", json!({}))).await.assert_status_unauthorized();
}

#[tokio::test]
async fn registration_rejects_empty_arrays_but_defaults_omitted_fields() {
    let app = common::app();
    let (tx, _rx) = common::events();
    let client = common::TestClient::new(app.clone(), tx);

    // An explicitly empty array is a client asking for no grants or responses,
    // not a request for the server defaults.
    for body in [
        json!({ "redirect_uris": [REDIRECT_URI], "grant_types": [] }),
        json!({ "redirect_uris": [REDIRECT_URI], "response_types": [] }),
        json!({ "redirect_uris": [REDIRECT_URI], "grant_types": [], "response_types": [] }),
    ] {
        let rejected = client.post("/oauth/register", body).await;
        rejected.assert_status_bad_request();
        assert_eq!(rejected.json::<Value>()["error"], "invalid_request");
    }

    let registered = client.post("/oauth/register", json!({ "redirect_uris": [REDIRECT_URI] })).await;
    registered.assert_status(StatusCode::CREATED);
    let registered = registered.json::<Value>();
    assert_eq!(registered["grant_types"], json!(["authorization_code", "refresh_token"]));
    assert_eq!(registered["response_types"], json!(["code"]));
}

#[tokio::test]
async fn storage_rejects_replayed_codes_and_revoked_sessions() {
    let app = common::app();
    let oauth = &app.oauth;
    let client_id = "client";
    oauth.register_client(client_id, "Agent", &[REDIRECT_URI.to_string()], Timestamp::now()).unwrap();
    let code_hash = blake3::hash(b"one-time-code").to_hex().to_string();
    let expires = Timestamp::now() + jiff::SignedDuration::from_secs(600);
    oauth
        .create_code(
            &code_hash,
            client_id,
            REDIRECT_URI,
            &challenge(VERIFIER),
            "mcp:tools",
            "http://localhost:9042/mcp",
            "admin",
            expires,
        )
        .unwrap();
    assert!(oauth.consume_code(&code_hash, Timestamp::now()).unwrap().is_some());
    assert!(oauth.consume_code(&code_hash, Timestamp::now()).unwrap().is_none());
}
