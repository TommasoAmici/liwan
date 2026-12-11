# Bugs found by Tear models

Tracking table. Each bug is confirmed by a Tear failure/replay before a fix is
attempted. Fixes are made in their own git-twig worktree and rebased (never
merged) into this one.

| # | Bug | File | Status | Replay / proof |
|---|---|---|---|---|
| 1 | `LiwanUsers::update` does not lowercase the username, so a mixed-case spelling of an existing account silently changes nothing | `crates/liwan/src/app/core/users.rs` | fixed in `10f8cb3` (rebased) | `tear test tear-bugs/Cargo.toml --test user-case --replay tpbt1_VFBCVAEBsxiADk5zZUMCAAACAAAAAAABAgAAAACRIAv8` |
| 2 | `LiwanTeams::update` checks member usernames case-sensitively, so an existing user spelled with different case is reported as missing | `crates/liwan/src/app/core/teams.rs` | fixed in `547ac36` (rebased) | `tear test tear-bugs/Cargo.toml --test team-case --replay tpbt1_VFBCVAEB1vbgYTnIFL8CAAADAAAAAAACAwAAAAC6kQkC` |
| 3 | `LiwanSessions::revoke_user` deletes OAuth tokens with `lower(username) = ?` using the raw argument, so a mixed-case revoke leaves agent tokens active | `crates/liwan/src/app/core/sessions.rs` | fixed in `12f71a7` (rebased) |
| 4 | `validate_display_name` counts UTF-8 bytes instead of characters, rejecting a 60-character API key name | `crates/liwan/src/app/core/api_keys.rs` | fixed in `fde13df` (rebased) |

## Confirmed by the CRUD hunter (Rust repro tests in `liwan-hunt-crud`)

| # | Bug | File | Status |
|---|---|---|---|
| 5 | `entities.create` rejects duplicate ids in `initial_projects` with an opaque UNIQUE error | `core/entities.rs` | fixed in `0e251ca` (rebased) |
| 6 | `entities.update_projects` rejects duplicate project ids | `core/entities.rs` | fixed in `25374ab` (rebased; conflict resolved keeping both regression tests) |
| 7 | `projects.create` rejects duplicate ids in `initial_entities` | `core/projects.rs` | fixed in `d3eb239` (rebased) |
| 8 | `projects.update_entities` rejects duplicate entity ids | `core/projects.rs` | fixed in `1a6ca2f` (rebased) |
| 9 | `entities.update` reports success for a missing id | `core/entities.rs` | fixed in `0989acd` (rebased) |
| 10 | `projects.update` reports success for a missing id | `core/projects.rs` | fixed in `17923f7` (rebased) |
| 11 | `entities.delete` / `projects.delete` report success for missing ids | `core/entities.rs`, `core/projects.rs` | fixed in `a4f0a2e` (rebased) |
| 12 | `users.update` can demote the last admin, bypassing the delete guard | `core/users.rs` | fixed in `030e683` (rebased) |
| 13 | `entities.delete` leaves per-entity settings in the cache, resurrected on recreation | `core/entities.rs`, `core/settings.rs` | fixed in `d018847` (rebased; test conflict resolved) |
| 14 | `users.update_password` leaves existing OAuth/MCP tokens valid | `core/users.rs` | fixed in `20d1197` (rebased) |
| 15 | onboarding token stays valid after an account is created by another path | `core/onboarding.rs` | fixed in `3395e95` (rebased; merged with reentrancy fix) |
| 16 | `onboarding.complete_setup` holds the mutex across the caller's callback (reentrant deadlock) | `core/onboarding.rs` | fixed in `d9d6c74` (rebased) |

## Confirmed by the auth and reports hunters

| # | Bug | File | Status |
|---|---|---|---|
| 17 | Refresh-token rotation allows the client id to be omitted, bypassing client binding | `core/oauth.rs`, `web/mcp/oauth.rs` | fixed in `54a762f` (rebased) |
| 18 | An expired or invalid refresh token is treated as replay theft and revokes the live token family | `web/mcp/oauth.rs`, `core/oauth.rs` | fixed in `bd1863a` (rebased) |
| 19 | `oauth.cleanup` deletes rotated tokens, destroying replay evidence before expiry | `core/oauth.rs` | fixed in `c3461d8` (rebased; merged with client-id and replay fixes) |
| 20 | A deleted team in an unrelated external-auth group mapping blocks all new accounts | `core/external_auth/mod.rs` | fixed in `a194a65` (rebased; worktree reused) |
| 21 | The 256-flow cap evicts a live unexpired login flow | `core/external_auth/mod.rs` | fixed in `7cebfc1` (rebased; worktree reused) |
| 22 | Funnel `Page` matching treats `%` and `_` as SQL wildcards | `core/reports/funnels.rs` | fixed in `f0ebdf5` (rebased; worktree reused) |
| 23 | Inversed value filters drop rows whose column is NULL | `core/reports/shared.rs` | fixed in `849c83c` (rebased; worktree reused) |
| 24 | Inversed property filters drop events missing the property key | `core/reports/shared.rs` | fixed in `44d29f5` (rebased; worktree reused) |
| 25 | `strict: true` filters still apply LIKE wildcards | `core/reports/shared.rs` | fixed in `ca4c92c` (rebased; worktree reused) |
| 26 | Empty graph buckets report 0% bounce instead of the no-data default | `core/reports/graph.rs` | fixed in `da37a74` (rebased; worktree reused) |
| 27 | Empty entity list and entity-with-no-events disagree on session metric defaults | `core/reports/stats.rs` | fixed in `1e8f79f` (rebased; worktree reused) |

## Confirmed by the web/admin hunter (second pass)

| # | Bug | File | Status |
|---|---|---|---|
| 28 | `PUT /project/{id}` partially commits the rename when the entity update fails | `web/routes/admin.rs` | fixed in `0aecece` (rebased; worktree reused) |
| 29 | `PUT /entity/{id}` partially commits the rename when membership update fails | `web/routes/admin.rs` | fixed in `326eec9` (rebased; worktree reused) |
| 30 | Invalid username on `POST /user` returns 500 instead of 400 | `web/routes/admin.rs` | fixed in `7e16d15` (rebased; worktree reused) |
| 31 | Invalid username on `POST /auth/setup` returns 500 instead of 400 | `web/routes/auth.rs` | fixed in `8513de1` (rebased; worktree reused) |
| 32 | Revoking sessions of a missing user returns 200 instead of 404 | `web/routes/admin.rs` | fixed in `131354c` (rebased; worktree reused) |
| 33 | Deleting a missing team returns 200 instead of 404 | `web/routes/admin.rs` | fixed in `2687e44` (rebased; worktree reused) |
| 34 | `POST /entity` response drops the memberships just created | `web/routes/admin.rs` | fixed in `e18863d` (rebased; worktree reused) |
| 35 | Password reset for a missing user returns 400 instead of 404 | `web/routes/admin.rs` | fixed in `b5e9d17` (rebased; worktree reused) |

## Confirmed by the auth hunter (second pass)

| # | Bug | File | Status |
|---|---|---|---|
| 36 | OIDC discovery accepts IPv6 link-local JWKS endpoints (SSRF) | `core/external_auth/provider.rs` | fixed in `b7b3361` (rebased; worktree reused) |
| 37 | OIDC discovery accepts IPv4-mapped loopback endpoints | `core/external_auth/provider.rs` | fixed in `ef8b7c4` (rebased; worktree reused) |
| 38 | OIDC discovery accepts `localhost` by name for a public issuer | `core/external_auth/provider.rs` | fixed in `7499f79` (rebased; worktree reused) |
| 39 | IPv4-mapped IPv6 visitor is split into a second visitor group | `utils/hash.rs` | fixed in `bfb57cf` (rebased; worktree reused) |
| 40 | CIDR masking ignores `ipv4_prefix` for mapped IPv6 peers | `utils/hash.rs` | fixed by `bfb57cf` (canonicalization in `visitor_group_id_cidr`) |
| 41 | Valid `Forwarded`/XFF values with ports are discarded | `utils/ip_headers.rs` | fixed in `43fba7a` (rebased; worktree reused) |
| 42 | One unparsable XFF hop erases the whole trusted chain | `utils/ip_headers.rs` | fixed in `12313b0` (rebased; worktree reused) |
| 43 | IPv4-mapped loopback peer recorded as a public client IP | `web/webext.rs` | fixed in `4dd28be` (rebased; worktree reused) |
| 44 | Client registration accepts explicitly empty grant/response types | `web/mcp/oauth.rs` | fixed in `54e0dbb` (rebased; worktree reused) |

## Confirmed by the reports hunter (second pass) — reaches 50

| # | Bug | File | Status |
|---|---|---|---|
| 45 | `prune_entity` dry-run counts differ from applied counts | `core/events.rs` | fixed in `a6dad59` (rebased; worktree reused) |
| 46 | Exits older than 30 minutes are dropped instead of capped | `core/events.rs` | fixed in `2e929e9` (rebased; worktree reused) |
| 47 | A tracked pageview reintroduces session intervals on untracked events | `core/events.rs` | fixed in `69efc8d` (rebased; new `events/V9__track_sessions.sql`, catalog-only ADD COLUMN ~26 ms on 5M rows) |
| 48 | Retention deletion leaves stale `time_from_last_event` on survivors | `core/events.rs` | fixed in `7b34e93` (rebased; worktree reused) |
| 49 | Fixed 30-minute lookback wipes a valid 25-minute interval | `core/events.rs` | fixed in `5dc58da` (rebased; worktree reused) |
| 50 | Bulk entity scan wipes valid intervals for unchanged visitors | `core/events.rs` | covered by `5dc58da` (same root cause as #49); regression test added in `d809001` |
