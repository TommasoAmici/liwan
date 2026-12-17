mod common;

use anyhow::Result;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use liwan::{app::Liwan, config::Config};
use sha2::{Digest, Sha256};

fn inline_script_hashes(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut hashes = Vec::new();
    let mut cursor = 0;

    while let Some(offset) = lower[cursor..].find("<script") {
        let start = cursor + offset;
        let Some(tag_end_offset) = lower[start..].find('>') else { break };
        let tag_end = start + tag_end_offset;
        let attrs = &lower[start + "<script".len()..tag_end];
        let body_start = tag_end + 1;
        let Some(body_end_offset) = lower[body_start..].find("</script") else { break };
        let body_end = body_start + body_end_offset;

        if !attrs.split_ascii_whitespace().any(|attr| attr.split('=').next().is_some_and(|name| name == "src")) {
            let digest = Sha256::digest(&bytes[body_start..body_end]);
            hashes.push(format!("'sha256-{}'", BASE64.encode(digest)));
        }
        cursor = body_end + "</script".len();
    }

    hashes
}

#[tokio::test]
async fn pages_render_once_with_a_stable_etag() -> Result<()> {
    let client = common::TestClient::new(common::app(), common::events().0);

    let first = client.get("/").await;
    first.assert_status_success();
    let etag = first.header("etag").to_str()?.to_string();
    let body = first.text();
    assert!(body.contains("baseUrl"), "the config placeholder was not replaced");
    assert!(!body.contains("__LIWAN_CONFIG__"));

    let csp = first.header("content-security-policy").to_str()?;
    let script_src = csp.split(';').map(str::trim).find(|directive| directive.starts_with("script-src")).unwrap();
    assert!(script_src.contains("'sha256-"), "inline scripts need a CSP hash: {script_src}");
    assert!(!script_src.contains("'unsafe-inline'"), "scripts must not allow unsafe-inline: {script_src}");
    assert!(csp.contains("object-src 'none'"));
    assert!(csp.contains("frame-ancestors 'none'"));
    assert!(first.headers().get("x-xss-protection").is_none());

    let second = client.get("/").await;
    assert_eq!(second.header("etag").to_str()?, etag);
    assert_eq!(second.text(), body);

    let revalidated = client.get_with_headers("/", vec![("if-none-match".to_string(), etag)]).await;
    revalidated.assert_status(http::StatusCode::NOT_MODIFIED);

    Ok(())
}

#[tokio::test]
async fn pages_allow_inline_scripts_run_after_client_navigation() -> Result<()> {
    let client = common::TestClient::new(common::app(), common::events().0);

    let root = client.get("/").await;
    root.assert_status_success();
    let csp = root.header("content-security-policy").to_str()?.to_string();

    let login = client.get("/login").await;
    login.assert_status_success();
    let login_hashes = inline_script_hashes(login.text());
    assert!(!login_hashes.is_empty(), "sanity: the login page has inline scripts");

    for hash in login_hashes {
        assert!(csp.contains(&hash), "the root CSP does not allow an inline script from /login: {hash}");
    }

    Ok(())
}

#[tokio::test]
async fn rendered_pages_follow_a_base_path() -> Result<()> {
    let config = Config::load(None, [("LIWAN_BASE_URL", "https://example.com/liwan")])?;
    let app = Liwan::new_memory(config)?;
    let client = common::TestClient::new(app, common::events().0);

    let page = client.get("/liwan/").await;
    page.assert_status_success();
    assert!(page.text().contains("/liwan/_assets/"), "the base path was not applied to the embedded assets");

    Ok(())
}
