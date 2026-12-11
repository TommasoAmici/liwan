use crate::app::SqlitePool;
use crate::utils::timestamp::SqlTimestamp;
use anyhow::Result;
use rusqlite::OptionalExtension;

#[derive(Debug, Clone)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uris: Vec<String>,
    pub created_at: jiff::Timestamp,
}

#[derive(Debug, Clone)]
pub struct AuthorizationCode {
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub scope: String,
    pub resource: String,
    pub username: String,
}

#[derive(Debug, Clone)]
pub struct PendingAuthorization {
    pub session_id: String,
    pub username: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub scope: String,
    pub resource: String,
    pub state: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Access,
    Refresh,
}

#[derive(Debug, Clone)]
pub struct OAuthToken {
    pub kind: TokenKind,
    pub client_id: String,
    pub username: String,
    pub session_id: String,
    pub scope: String,
    pub resource: String,
    pub expires_at: jiff::Timestamp,
}

#[derive(Clone)]
pub struct LiwanOAuth {
    pool: SqlitePool,
}

impl LiwanOAuth {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn register_client(
        &self,
        client_id: &str,
        client_name: &str,
        redirect_uris: &[String],
        created_at: jiff::Timestamp,
    ) -> Result<OAuthClient> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "insert into oauth_clients (client_id, client_name, redirect_uris_json, created_at)
             values (?1, ?2, ?3, ?4)",
        )?;
        stmt.execute(rusqlite::params![
            client_id,
            client_name,
            serde_json::to_string(redirect_uris)?,
            SqlTimestamp(created_at)
        ])?;
        Ok(OAuthClient {
            client_id: client_id.to_owned(),
            client_name: client_name.to_owned(),
            redirect_uris: redirect_uris.to_vec(),
            created_at,
        })
    }

    pub fn get_client(&self, client_id: &str) -> Result<Option<OAuthClient>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select client_id, client_name, redirect_uris_json, created_at
             from oauth_clients where client_id = ?1",
        )?;
        stmt.query_row([client_id], |row| {
            let redirect_uris_json: String = row.get(2)?;
            let redirect_uris = serde_json::from_str(&redirect_uris_json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(error))
            })?;
            Ok(OAuthClient {
                client_id: row.get(0)?,
                client_name: row.get(1)?,
                redirect_uris,
                created_at: row.get::<_, SqlTimestamp>(3)?.0,
            })
        })
        .optional()
        .map_err(Into::into)
    }

    /// Insert an authorization code keyed by a hash of the plaintext code.
    pub fn create_code(
        &self,
        code_hash: &str,
        client_id: &str,
        redirect_uri: &str,
        code_challenge: &str,
        scope: &str,
        resource: &str,
        username: &str,
        expires_at: jiff::Timestamp,
    ) -> Result<()> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "insert into oauth_codes
             (code_hash, client_id, redirect_uri, code_challenge, scope, resource, username, expires_at)
             values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        stmt.execute(rusqlite::params![
            code_hash,
            client_id,
            redirect_uri,
            code_challenge,
            scope,
            resource,
            username,
            SqlTimestamp(expires_at)
        ])?;
        Ok(())
    }

    /// Store a browser-initiated authorization request. Only its opaque id is
    /// sent to the consent form; every other parameter stays on the server.
    pub fn create_authorization_request(
        &self,
        request_hash: &str,
        session_id: &str,
        username: &str,
        client_id: &str,
        redirect_uri: &str,
        code_challenge: &str,
        scope: &str,
        resource: &str,
        state: &str,
        expires_at: jiff::Timestamp,
    ) -> Result<()> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "insert into oauth_authorization_requests
             (request_hash, session_id, username, client_id, redirect_uri, code_challenge, scope, resource, state, expires_at)
             values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        stmt.execute(rusqlite::params![
            request_hash,
            session_id,
            username,
            client_id,
            redirect_uri,
            code_challenge,
            scope,
            resource,
            state,
            SqlTimestamp(expires_at)
        ])?;
        Ok(())
    }

    /// Atomically claim a pending request so a consent form can only be used once.
    pub fn consume_authorization_request(
        &self,
        request_hash: &str,
        now: jiff::Timestamp,
    ) -> Result<Option<PendingAuthorization>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "delete from oauth_authorization_requests
             where request_hash = ?1 and expires_at > ?2
             returning session_id, username, client_id, redirect_uri, code_challenge, scope, resource, state",
        )?;
        stmt.query_row(rusqlite::params![request_hash, SqlTimestamp(now)], |row| {
            Ok(PendingAuthorization {
                session_id: row.get(0)?,
                username: row.get(1)?,
                client_id: row.get(2)?,
                redirect_uri: row.get(3)?,
                code_challenge: row.get(4)?,
                scope: row.get(5)?,
                resource: row.get(6)?,
                state: row.get(7)?,
            })
        })
        .optional()
        .map_err(Into::into)
    }

    /// Read a code without consuming it, so the client and PKCE can be checked
    /// before the code is burned.
    pub fn get_code(&self, code_hash: &str, now: jiff::Timestamp) -> Result<Option<AuthorizationCode>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select client_id, redirect_uri, code_challenge, scope, resource, username
             from oauth_codes where code_hash = ?1 and used_at is null and expires_at > ?2",
        )?;
        stmt.query_row(rusqlite::params![code_hash, SqlTimestamp(now)], |row| {
            Ok(AuthorizationCode {
                client_id: row.get(0)?,
                redirect_uri: row.get(1)?,
                code_challenge: row.get(2)?,
                scope: row.get(3)?,
                resource: row.get(4)?,
                username: row.get(5)?,
            })
        })
        .optional()
        .map_err(Into::into)
    }

    /// Atomically mark an unexpired, unused code as used and return its details. Single-use, even under concurrency.
    pub fn consume_code(&self, code_hash: &str, now: jiff::Timestamp) -> Result<Option<AuthorizationCode>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "update oauth_codes set used_at = ?2
             where code_hash = ?1 and used_at is null and expires_at > ?3
             returning client_id, redirect_uri, code_challenge, scope, resource, username",
        )?;
        stmt.query_row(rusqlite::params![code_hash, SqlTimestamp(now), SqlTimestamp(now)], |row| {
            Ok(AuthorizationCode {
                client_id: row.get(0)?,
                redirect_uri: row.get(1)?,
                code_challenge: row.get(2)?,
                scope: row.get(3)?,
                resource: row.get(4)?,
                username: row.get(5)?,
            })
        })
        .optional()
        .map_err(Into::into)
    }

    pub fn create_token(
        &self,
        token_hash: &str,
        kind: TokenKind,
        client_id: &str,
        username: &str,
        session_id: &str,
        scope: &str,
        resource: &str,
        expires_at: jiff::Timestamp,
    ) -> Result<()> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "insert into oauth_tokens
             (token_hash, kind, client_id, username, session_id, scope, resource, expires_at)
             values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        stmt.execute(rusqlite::params![
            token_hash,
            kind_str(kind),
            client_id,
            username,
            session_id,
            scope,
            resource,
            SqlTimestamp(expires_at)
        ])?;
        Ok(())
    }

    /// Return the token only when it exists, matches `kind`, is not revoked and has not expired.
    pub fn get_token(&self, token_hash: &str, kind: TokenKind, now: jiff::Timestamp) -> Result<Option<OAuthToken>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select kind, client_id, username, session_id, scope, resource, expires_at
             from oauth_tokens
             where token_hash = ?1 and kind = ?2 and revoked_at is null and expires_at > ?3",
        )?;
        stmt.query_row(rusqlite::params![token_hash, kind_str(kind), SqlTimestamp(now)], |row| {
            Ok(OAuthToken {
                kind: kind_from_db(&row.get::<_, String>(0)?)?,
                client_id: row.get(1)?,
                username: row.get(2)?,
                session_id: row.get(3)?,
                scope: row.get(4)?,
                resource: row.get(5)?,
                expires_at: row.get::<_, SqlTimestamp>(6)?.0,
            })
        })
        .optional()
        .map_err(Into::into)
    }

    /// Claim a refresh token for rotation in one statement. A token can only be
    /// claimed once, even when two token requests arrive at the same time.
    pub fn rotate_refresh_token(
        &self,
        token_hash: &str,
        client_id: Option<&str>,
        resource: &str,
        now: jiff::Timestamp,
    ) -> Result<Option<OAuthToken>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "update oauth_tokens set revoked_at = ?2
             where token_hash = ?1 and kind = 'refresh' and revoked_at is null and expires_at > ?3
               and client_id = ?4 and resource = ?5
             returning kind, client_id, username, session_id, scope, resource, expires_at",
        )?;
        stmt.query_row(
            rusqlite::params![token_hash, SqlTimestamp(now), SqlTimestamp(now), client_id, resource],
            |row| {
                Ok(OAuthToken {
                    kind: kind_from_db(&row.get::<_, String>(0)?)?,
                    client_id: row.get(1)?,
                    username: row.get(2)?,
                    session_id: row.get(3)?,
                    scope: row.get(4)?,
                    resource: row.get(5)?,
                    expires_at: row.get::<_, SqlTimestamp>(6)?.0,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    /// Find a refresh token that was revoked but has not expired. Only such a
    /// token can be a genuine replay: rotation, revocation or session end has
    /// consumed it, yet it was presented again. A live, expired or access token
    /// is an ordinary invalid request, not evidence of theft.
    pub fn revoked_refresh_owner(&self, token_hash: &str, now: jiff::Timestamp) -> Result<Option<OAuthToken>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select kind, client_id, username, session_id, scope, resource, expires_at
             from oauth_tokens
             where token_hash = ?1 and kind = 'refresh' and revoked_at is not null and expires_at > ?2",
        )?;
        stmt.query_row(rusqlite::params![token_hash, SqlTimestamp(now)], |row| {
            Ok(OAuthToken {
                kind: kind_from_db(&row.get::<_, String>(0)?)?,
                client_id: row.get(1)?,
                username: row.get(2)?,
                session_id: row.get(3)?,
                scope: row.get(4)?,
                resource: row.get(5)?,
                expires_at: row.get::<_, SqlTimestamp>(6)?.0,
            })
        })
        .optional()
        .map_err(Into::into)
    }

    /// Revoke a token by hash (access or refresh). Returns the kind when a live token was revoked.
    pub fn revoke_token(&self, token_hash: &str, now: jiff::Timestamp) -> Result<Option<TokenKind>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "update oauth_tokens set revoked_at = ?2
             where token_hash = ?1 and revoked_at is null and expires_at > ?3
             returning kind",
        )?;
        stmt.query_row(rusqlite::params![token_hash, SqlTimestamp(now), SqlTimestamp(now)], |row| {
            kind_from_db(&row.get::<_, String>(0)?)
        })
        .optional()
        .map_err(Into::into)
    }

    /// Revoke every token tied to a Liwan session (used when the browser session ends).
    pub fn revoke_session_tokens(&self, session_id: &str, now: jiff::Timestamp) -> Result<()> {
        self.pool.get()?.execute(
            "update oauth_tokens set revoked_at = ?1 where session_id = ?2 and revoked_at is null",
            rusqlite::params![SqlTimestamp(now), session_id],
        )?;
        Ok(())
    }

    /// Revoke every agent token belonging to a user, returning the sessions to
    /// expire. Used when the user signs out of the dashboard.
    pub fn revoke_user_tokens(&self, username: &str, now: jiff::Timestamp) -> Result<Vec<String>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select distinct session_id from oauth_tokens where lower(username) = lower(?1) and revoked_at is null",
        )?;
        let sessions =
            stmt.query_map([username], |row| row.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        conn.execute(
            "update oauth_tokens set revoked_at = ?1 where lower(username) = lower(?2) and revoked_at is null",
            rusqlite::params![SqlTimestamp(now), username],
        )?;
        Ok(sessions)
    }

    /// Delete expired records. Kept as a method for service callers.
    pub fn cleanup(&self, now: jiff::Timestamp) -> Result<()> {
        cleanup(&self.pool, now)
    }
}

/// Invalidate pending grants when a credential or account changes, so a code
/// approved before a password reset cannot create a session afterwards.
/// Uses the same SQLite pool as users and sessions.
pub(crate) fn invalidate_pending_for_user(conn: &rusqlite::Connection, username: &str) -> Result<()> {
    conn.execute("delete from oauth_codes where lower(username) = lower(?1)", [username])?;
    conn.execute("delete from oauth_authorization_requests where lower(username) = lower(?1)", [username])?;
    Ok(())
}

/// Delete expired codes and tokens older than `now`. Revoked tokens are kept
/// until expiry so replay of a rotated refresh token can still be detected.
pub fn cleanup(pool: &SqlitePool, now: jiff::Timestamp) -> Result<()> {
    let conn = pool.get()?;
    conn.execute("delete from oauth_codes where expires_at <= ?1", [SqlTimestamp(now)])?;
    conn.execute("delete from oauth_authorization_requests where expires_at <= ?1", [SqlTimestamp(now)])?;
    conn.execute("delete from oauth_tokens where expires_at <= ?1", [SqlTimestamp(now)])?;
    Ok(())
}

fn kind_str(kind: TokenKind) -> &'static str {
    match kind {
        TokenKind::Access => "access",
        TokenKind::Refresh => "refresh",
    }
}

fn kind_from_db(value: &str) -> rusqlite::Result<TokenKind> {
    match value {
        "access" => Ok(TokenKind::Access),
        "refresh" => Ok(TokenKind::Refresh),
        other => Err(rusqlite::Error::InvalidColumnType(
            0,
            format!("unknown oauth token kind: {other}"),
            rusqlite::types::Type::Text,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::r2d2_sqlite::SqliteConnectionManager;
    use jiff::Timestamp;

    fn oauth() -> LiwanOAuth {
        let pool = r2d2::Pool::new(SqliteConnectionManager::memory()).unwrap();
        pool.get().unwrap().execute_batch(include_str!("../../migrations/app/V14__mcp_oauth.sql")).unwrap();
        LiwanOAuth::new(pool)
    }

    fn ts(value: &str) -> Timestamp {
        value.parse().unwrap()
    }

    #[test]
    fn client_registration_round_trip() {
        let oauth = oauth();
        let created_at = ts("2026-01-01T00:00:00Z");
        let redirect_uris = vec!["http://localhost:3000/callback".to_owned(), "https://example.com/cb".to_owned()];
        let client = oauth.register_client("client-1", "Test client", &redirect_uris, created_at).unwrap();
        assert_eq!(client.client_id, "client-1");
        assert_eq!(client.client_name, "Test client");
        assert_eq!(client.redirect_uris, redirect_uris);
        assert_eq!(client.created_at, created_at);

        let stored = oauth.get_client("client-1").unwrap().unwrap();
        assert_eq!(stored.client_id, client.client_id);
        assert_eq!(stored.client_name, client.client_name);
        assert_eq!(stored.redirect_uris, redirect_uris);
        assert_eq!(stored.created_at, created_at);
        assert!(oauth.get_client("missing").unwrap().is_none());
    }

    #[test]
    fn codes_are_single_use_and_rejected_after_expiry() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let expires_at = ts("2026-01-01T01:00:00Z");
        oauth
            .create_code(
                "code-hash",
                "client-1",
                "http://localhost:3000/callback",
                "challenge",
                "openid profile",
                "https://example.com",
                "alice",
                expires_at,
            )
            .unwrap();

        let code = oauth.consume_code("code-hash", now).unwrap().unwrap();
        assert_eq!(code.client_id, "client-1");
        assert_eq!(code.redirect_uri, "http://localhost:3000/callback");
        assert_eq!(code.code_challenge, "challenge");
        assert_eq!(code.scope, "openid profile");
        assert_eq!(code.resource, "https://example.com");
        assert_eq!(code.username, "alice");
        assert!(oauth.consume_code("code-hash", now).unwrap().is_none());

        oauth
            .create_code(
                "expired-hash",
                "client-1",
                "http://localhost:3000/callback",
                "challenge",
                "openid",
                "https://example.com",
                "alice",
                now,
            )
            .unwrap();
        assert!(oauth.consume_code("expired-hash", now).unwrap().is_none());
    }

    #[test]
    fn tokens_reject_expired_revoked_and_wrong_kind() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let expires_at = ts("2026-01-01T01:00:00Z");
        oauth
            .create_token(
                "access-hash",
                TokenKind::Access,
                "client-1",
                "alice",
                "session-1",
                "openid",
                "https://example.com",
                expires_at,
            )
            .unwrap();

        let token = oauth.get_token("access-hash", TokenKind::Access, now).unwrap().unwrap();
        assert_eq!(token.kind, TokenKind::Access);
        assert_eq!(token.client_id, "client-1");
        assert_eq!(token.username, "alice");
        assert_eq!(token.session_id, "session-1");
        assert_eq!(token.scope, "openid");
        assert_eq!(token.resource, "https://example.com");
        assert_eq!(token.expires_at, expires_at);
        assert!(oauth.get_token("access-hash", TokenKind::Refresh, now).unwrap().is_none());

        oauth
            .create_token(
                "expired-hash",
                TokenKind::Access,
                "client-1",
                "alice",
                "session-1",
                "openid",
                "https://example.com",
                now,
            )
            .unwrap();
        assert!(oauth.get_token("expired-hash", TokenKind::Access, now).unwrap().is_none());

        assert_eq!(oauth.revoke_token("access-hash", now).unwrap(), Some(TokenKind::Access));
        assert!(oauth.get_token("access-hash", TokenKind::Access, now).unwrap().is_none());
        assert!(oauth.revoke_token("access-hash", now).unwrap().is_none());
        assert!(oauth.get_token("missing", TokenKind::Access, now).unwrap().is_none());
    }

    #[test]
    fn session_revocation_revokes_both_tokens() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let expires_at = ts("2026-01-01T01:00:00Z");
        for (hash, kind) in [("access-hash", TokenKind::Access), ("refresh-hash", TokenKind::Refresh)] {
            oauth
                .create_token(hash, kind, "client-1", "alice", "session-1", "openid", "https://example.com", expires_at)
                .unwrap();
        }
        oauth
            .create_token(
                "other-hash",
                TokenKind::Access,
                "client-1",
                "alice",
                "session-2",
                "openid",
                "https://example.com",
                expires_at,
            )
            .unwrap();

        oauth.revoke_session_tokens("session-1", now).unwrap();
        assert!(oauth.get_token("access-hash", TokenKind::Access, now).unwrap().is_none());
        assert!(oauth.get_token("refresh-hash", TokenKind::Refresh, now).unwrap().is_none());
        assert!(oauth.get_token("other-hash", TokenKind::Access, now).unwrap().is_some());
    }

    #[test]
    fn revoked_refresh_owner_only_finds_genuine_replays() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let later = ts("2026-01-01T01:00:00Z");

        // A rotated refresh token has been consumed but is still within its
        // lifetime: presenting it again is a genuine replay.
        oauth
            .create_token(
                "replayed",
                TokenKind::Refresh,
                "client-1",
                "alice",
                "session-1",
                "openid",
                "https://example.com",
                later,
            )
            .unwrap();
        assert!(
            oauth.rotate_refresh_token("replayed", Some("client-1"), "https://example.com", now).unwrap().is_some()
        );
        assert_eq!(oauth.revoked_refresh_owner("replayed", now).unwrap().unwrap().session_id, "session-1");

        // A live refresh was never consumed, so it is not a replay.
        oauth
            .create_token(
                "live",
                TokenKind::Refresh,
                "client-1",
                "alice",
                "session-2",
                "openid",
                "https://example.com",
                later,
            )
            .unwrap();
        assert!(oauth.revoked_refresh_owner("live", now).unwrap().is_none());

        // An expired refresh is an ordinary invalid request, not a replay.
        oauth
            .create_token(
                "expired",
                TokenKind::Refresh,
                "client-1",
                "alice",
                "session-3",
                "openid",
                "https://example.com",
                now,
            )
            .unwrap();
        assert!(oauth.revoked_refresh_owner("expired", now).unwrap().is_none());

        // Even an explicitly revoked refresh stops being a replay once it expires.
        oauth
            .create_token(
                "revoked-then-expired",
                TokenKind::Refresh,
                "client-1",
                "alice",
                "session-4",
                "openid",
                "https://example.com",
                ts("2026-01-01T00:30:00Z"),
            )
            .unwrap();
        assert_eq!(oauth.revoke_token("revoked-then-expired", now).unwrap(), Some(TokenKind::Refresh));
        assert!(oauth.revoked_refresh_owner("revoked-then-expired", later).unwrap().is_none());

        // A revoked access token is not a refresh replay either.
        oauth
            .create_token(
                "revoked-access",
                TokenKind::Access,
                "client-1",
                "alice",
                "session-5",
                "openid",
                "https://example.com",
                later,
            )
            .unwrap();
        assert_eq!(oauth.revoke_token("revoked-access", now).unwrap(), Some(TokenKind::Access));
        assert!(oauth.revoked_refresh_owner("revoked-access", now).unwrap().is_none());
    }

    #[test]
    fn cleanup_removes_expired_rows() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let expires_at = ts("2026-01-01T01:00:00Z");
        oauth
            .create_code("expired-code", "client-1", "https://example.com/cb", "c", "openid", "r", "alice", now)
            .unwrap();
        oauth.create_token("expired", TokenKind::Access, "client-1", "alice", "s", "openid", "r", now).unwrap();
        oauth.create_token("live", TokenKind::Access, "client-1", "alice", "s", "openid", "r", expires_at).unwrap();

        oauth.cleanup(now).unwrap();
        assert!(oauth.consume_code("expired-code", now).unwrap().is_none());
        assert!(oauth.get_token("expired", TokenKind::Access, now).unwrap().is_none());
        assert!(oauth.get_token("live", TokenKind::Access, now).unwrap().is_some());
        oauth.cleanup(now).unwrap();
    }

    #[test]
    fn refresh_rotation_requires_matching_client_id() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let expires_at = ts("2026-01-01T01:00:00Z");
        oauth
            .create_token(
                "refresh-hash",
                TokenKind::Refresh,
                "client-1",
                "alice",
                "session-1",
                "openid",
                "https://example.com",
                expires_at,
            )
            .unwrap();

        // Public clients must identify themselves: a refresh token issued to
        // client-1 must not rotate when the client id is omitted or wrong.
        assert!(oauth.rotate_refresh_token("refresh-hash", None, "https://example.com", now).unwrap().is_none());
        assert!(
            oauth.rotate_refresh_token("refresh-hash", Some("client-2"), "https://example.com", now).unwrap().is_none()
        );

        // The failed attempts did not consume the token; its real client can still rotate it.
        let rotated =
            oauth.rotate_refresh_token("refresh-hash", Some("client-1"), "https://example.com", now).unwrap().unwrap();
        assert_eq!(rotated.client_id, "client-1");
        assert_eq!(rotated.kind, TokenKind::Refresh);
    }

    #[test]
    fn cleanup_keeps_rotated_refresh_tokens_for_replay_detection() {
        let oauth = oauth();
        let now = ts("2026-01-01T00:00:00Z");
        let expires_at = ts("2026-01-01T01:00:00Z");
        oauth
            .create_token(
                "old-hash",
                TokenKind::Refresh,
                "client-1",
                "alice",
                "session-1",
                "openid",
                "https://example.com",
                expires_at,
            )
            .unwrap();

        assert!(
            oauth.rotate_refresh_token("old-hash", Some("client-1"), "https://example.com", now).unwrap().is_some()
        );
        assert!(oauth.get_token("old-hash", TokenKind::Refresh, now).unwrap().is_none());

        oauth.cleanup(now).unwrap();

        assert!(
            oauth.revoked_refresh_owner("old-hash", now).unwrap().is_some(),
            "a rotated but unexpired refresh token must remain discoverable to detect replay"
        );
    }
}
