# Bugs found by Tear models

Tracking table. Each bug is confirmed by a Tear failure/replay before a fix is
attempted. Fixes are made in their own git-twig worktree and rebased (never
merged) into this one.

| # | Bug | File | Status | Replay / proof |
|---|---|---|---|---|
| 1 | `LiwanUsers::update` does not lowercase the username, so a mixed-case spelling of an existing account silently changes nothing | `crates/liwan/src/app/core/users.rs` | open | `tear test tear-bugs/Cargo.toml --test user-case --replay tpbt1_VFBCVAEBsxiADk5zZUMCAAACAAAAAAABAgAAAACRIAv8` |
