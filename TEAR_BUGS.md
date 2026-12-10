# Bugs found by Tear models

Tracking table. Each bug is confirmed by a Tear failure/replay before a fix is
attempted. Fixes are made in their own git-twig worktree and rebased (never
merged) into this one.

| # | Bug | File | Status | Replay / proof |
|---|---|---|---|---|
| 1 | `LiwanUsers::update` does not lowercase the username, so a mixed-case spelling of an existing account silently changes nothing | `crates/liwan/src/app/core/users.rs` | fixed in `10f8cb3` (rebased) | `tear test tear-bugs/Cargo.toml --test user-case --replay tpbt1_VFBCVAEBsxiADk5zZUMCAAACAAAAAAABAgAAAACRIAv8` |
| 2 | `LiwanTeams::update` checks member usernames case-sensitively, so an existing user spelled with different case is reported as missing | `crates/liwan/src/app/core/teams.rs` | fixed in `547ac36` (rebased) | `tear test tear-bugs/Cargo.toml --test team-case --replay tpbt1_VFBCVAEB1vbgYTnIFL8CAAADAAAAAAACAwAAAAC6kQkC` |
| 3 | `LiwanSessions::revoke_user` deletes OAuth tokens with `lower(username) = ?` using the raw argument, so a mixed-case revoke leaves agent tokens active | `crates/liwan/src/app/core/sessions.rs` | fixed in `12f71a7` (rebased) |
| 4 | `validate_display_name` counts UTF-8 bytes instead of characters, rejecting a 60-character API key name | `crates/liwan/src/app/core/api_keys.rs` | fixed in `fde13df` (rebased) | `tear test tear-bugs/Cargo.toml --test key-name --replay tpbt1_VFBCVAEBsxiADk5zZUMBAAABAAAAAGeuN6A` | `tear test tear-bugs/Cargo.toml --test oauth-case --replay tpbt1_VFBCVAEB2oQN9tTHx08DAAADAAAAAAABAwAAAAAAAgMAAAAAIG8LuQ` |
