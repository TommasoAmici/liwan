create table oauth_clients (
    client_id text primary key not null,
    client_name text not null,
    redirect_uris_json text not null,
    created_at timestamp not null
);

create table oauth_codes (
    code_hash text primary key not null,
    client_id text not null,
    redirect_uri text not null,
    code_challenge text not null,
    scope text not null,
    resource text not null,
    username text not null,
    expires_at timestamp not null,
    used_at timestamp
);

-- A browser-initiated authorization request. The consent form carries only
-- the opaque request id, bound to the signing-in browser session.
create table oauth_authorization_requests (
    request_hash text primary key not null,
    session_id text not null,
    username text not null,
    client_id text not null,
    redirect_uri text not null,
    code_challenge text not null,
    scope text not null,
    resource text not null,
    state text not null,
    expires_at timestamp not null
);

create table oauth_tokens (
    token_hash text primary key not null,
    kind text not null,          -- 'access' or 'refresh'
    client_id text not null,
    username text not null,
    session_id text not null,
    scope text not null,
    resource text not null,
    expires_at timestamp not null,
    revoked_at timestamp
);

create index oauth_tokens_session_id on oauth_tokens (session_id);
