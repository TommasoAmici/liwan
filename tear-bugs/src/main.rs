//! Tear model tests driving Liwan's real Rust services.
//!
//! Every action is applied to a fresh in-memory `Liwan` through `AppHost`.
//! Tests keep no shadow state: they assert facts visible in the app's snapshot
//! and in the replies themselves (round-trips, referential integrity, dedup,
//! case-insensitive identity), which is where the interesting bugs live.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use liwan::app::models::{
    AccessPermission, AccessScope, ApiKeyExpiration, DataRetention, DisplayOverride, Entity, Event,
    EntityCollectionSettings, FunnelMatch, FunnelStep, Project, ProjectDisplaySettings, ProjectVisibility, UserRole,
};
use liwan::app::{Liwan, TokenKind, UtmTagInput};
use liwan::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tear_host::{
    parallel_round, serve_tests, Choice, ErasedTest, Failure, Host, HostCtx, Hosts, Sent, Test, TestInfo, World,
};

const IDS: &[&str] = &["a", "b", "c", "A", "z"];

fn ok(v: Value) -> Value {
    json!({ "ok": true, "v": v })
}

fn bad(msg: impl std::fmt::Display) -> Value {
    json!({ "ok": false, "err": msg.to_string() })
}

/// One action in the model. Fields are drawn from tear's tape so failures shrink.
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Action {
    CreateEntity { id: String, projects: Vec<String> },
    RenameEntity { id: String },
    DeleteEntity { id: String },
    SetEntityProjects { id: String, projects: Vec<String> },
    CreateProject { id: String, visibility: ProjectVisibility },
    CreateProjectWithEntities { id: String, entities: Vec<String> },
    RenameProject { id: String },
    DeleteProject { id: String },
    SetProjectEntities { id: String, entities: Vec<String> },
    ReorderProjects { ids: Vec<String> },
    CreateUser { username: String, role: UserRole },
    UpdateUser { username: String, role: UserRole },
    DeleteUser { username: String },
    CreateTeam { name: String },
    UpdateTeam { index: usize, name: String, users: Vec<String> },
    DeleteTeam { index: usize },
    CreateKey { name: String, entities: AccessScope, projects: AccessScope },
    UpdateKey { index: usize, name: String, entities: AccessScope, projects: AccessScope },
    DeleteKey { index: usize },
    RegenerateKey { index: usize },
    CreateFunnel { project: String, name: String },
    UpdateFunnel { project: String, index: usize, name: String },
    DeleteFunnel { project: String, index: usize },
    CreateTag { project: String, name: String },
    UpdateTag { project: String, index: usize, name: String },
    DeleteTag { project: String, index: usize },
    UpdateGlobal { track_sessions: bool },
    UpdateEntitySettings { entity: String, track_sessions: Option<bool> },
    UpdateProjectSettings { project: String, hide_views: bool },
    CreateSession { id: String, username: String },
    DeleteSession { id: String },
    RevokeUserSessions { username: String },
    CreateOAuthToken { username: String, hash: String },
    CheckOAuthToken { hash: String },
    AppendCustomEvent { entity: String },
    CheckCustomData { entity: String },
    CheckProjectSettings { project: String },
    CheckEntitySettings { entity: String },
    CompleteSetup { token: String },
    ClearSetup,
}

fn funnel_steps() -> Vec<FunnelStep> {
    vec![
        FunnelStep::Page { path: "/a".into(), match_type: FunnelMatch::Equal },
        FunnelStep::Page { path: "/b".into(), match_type: FunnelMatch::Equal },
    ]
}

fn tag_input(name: String) -> UtmTagInput {
    UtmTagInput {
        display_name: name,
        url: "https://example.com/landing".into(),
        utm_source: Some("newsletter".into()),
        ..Default::default()
    }
}

fn apply(app: &Liwan, action: Action) -> Value {
    match action {
        Action::CreateEntity { id, projects } => {
            match app.entities.create(&Entity { id: id.clone(), display_name: id.clone() }, &projects) {
                Ok(()) => ok(json!(id)),
                Err(e) => bad(e),
            }
        }
        Action::RenameEntity { id } => {
            let name = format!("renamed-{id}");
            match app.entities.update(&Entity { id: id.clone(), display_name: name.clone() }) {
                Ok(_) => ok(json!(name)),
                Err(e) => bad(e),
            }
        }
        Action::DeleteEntity { id } => match app.entities.delete(&id) {
            Ok(()) => ok(json!(id)),
            Err(e) => bad(e),
        },
        Action::SetEntityProjects { id, projects } => match app.entities.update_projects(&id, &projects) {
            Ok(()) => ok(json!(projects)),
            Err(e) => bad(e),
        },
        Action::CreateProject { id, visibility } => {
            let project = Project { id: id.clone(), display_name: id.clone(), visibility, secret: None };
            match app.projects.create(&project, &[]) {
                Ok(p) => ok(json!(p.id)),
                Err(e) => bad(e),
            }
        }
        Action::CreateProjectWithEntities { id, entities } => {
            let project = Project { id: id.clone(), display_name: id.clone(), visibility: ProjectVisibility::Private, secret: None };
            match app.projects.create(&project, &entities) {
                Ok(p) => ok(json!(p.id)),
                Err(e) => bad(e),
            }
        }
        Action::RenameProject { id } => {
            let name = format!("renamed-{id}");
            match app.projects.get(&id) {
                Ok(mut p) => {
                    p.display_name = name.clone();
                    match app.projects.update(&p) {
                        Ok(_) => ok(json!(name)),
                        Err(e) => bad(e),
                    }
                }
                Err(e) => bad(e),
            }
        }
        Action::DeleteProject { id } => match app.projects.delete(&id) {
            Ok(()) => ok(json!(id)),
            Err(e) => bad(e),
        },
        Action::SetProjectEntities { id, entities } => match app.projects.update_entities(&id, &entities) {
            Ok(()) => ok(json!(entities)),
            Err(e) => bad(e),
        },
        Action::ReorderProjects { ids } => match app.projects.reorder(&ids) {
            Ok(()) => ok(json!(ids)),
            Err(e) => bad(e),
        },
        Action::CreateUser { username, role } => match app.users.create(&username, "password123", role) {
            Ok(()) => ok(json!(username)),
            Err(e) => bad(e),
        },
        Action::UpdateUser { username, role } => match app.users.update(&username, role, &[]) {
            Ok(changed) => ok(json!(changed)),
            Err(e) => bad(e),
        },
        Action::DeleteUser { username } => match app.users.delete(&username) {
            Ok(changed) => ok(json!(changed)),
            Err(e) => bad(e),
        },
        Action::CreateTeam { name } => match app.teams.create(&name) {
            Ok(id) => ok(json!(id)),
            Err(e) => bad(e),
        },
        Action::UpdateTeam { index, name, users } => {
            let Some(team) = app.teams.all().ok().and_then(|teams| teams.into_iter().nth(index)) else {
                return bad("no such team");
            };
            match app.teams.update(&team.id, &name, &users, &AccessScope::Selected(vec![]), None) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::DeleteTeam { index } => {
            let Some(team) = app.teams.all().ok().and_then(|teams| teams.into_iter().nth(index)) else {
                return bad("no such team");
            };
            match app.teams.delete(&team.id) {
                Ok(()) => ok(json!(team.id)),
                Err(e) => bad(e),
            }
        }
        Action::CreateKey { name, entities, projects } => match app.api_keys.create(
            &name,
            &entities,
            &projects,
            &[AccessPermission::EventsBatch],
            ApiKeyExpiration::Never,
        ) {
            Ok((key, _)) => ok(json!(key.id)),
            Err(e) => bad(e),
        },
        Action::UpdateKey { index, name, entities, projects } => {
            let Some(key) = app.api_keys.all().ok().and_then(|keys| keys.into_iter().nth(index)) else {
                return bad("no such key");
            };
            match app.api_keys.update(&key.id, &name, &entities, &projects, &[AccessPermission::EventsBatch]) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::DeleteKey { index } => {
            let Some(key) = app.api_keys.all().ok().and_then(|keys| keys.into_iter().nth(index)) else {
                return bad("no such key");
            };
            match app.api_keys.delete(&key.id) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::RegenerateKey { index } => {
            let Some(key) = app.api_keys.all().ok().and_then(|keys| keys.into_iter().nth(index)) else {
                return bad("no such key");
            };
            match app.api_keys.regenerate(&key.id, ApiKeyExpiration::Never) {
                Ok(Some((key, _))) => ok(json!(key.id)),
                Ok(None) => ok(json!(false)),
                Err(e) => bad(e),
            }
        }
        Action::CreateFunnel { project, name } => match app.funnels.create(&project, &name, &funnel_steps()) {
            Ok(funnel) => ok(json!(funnel.id)),
            Err(e) => bad(e),
        },
        Action::UpdateFunnel { project, index, name } => {
            let Some(funnel) = app.funnels.list(&project).ok().and_then(|list| list.into_iter().nth(index)) else {
                return bad("no such funnel");
            };
            match app.funnels.update(&project, &funnel.id, &name, &funnel_steps()) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::DeleteFunnel { project, index } => {
            let Some(funnel) = app.funnels.list(&project).ok().and_then(|list| list.into_iter().nth(index)) else {
                return bad("no such funnel");
            };
            match app.funnels.delete(&project, &funnel.id) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::CreateTag { project, name } => match app.utm_tags.create(&project, &tag_input(name)) {
            Ok(tag) => ok(json!(tag.id)),
            Err(e) => bad(e),
        },
        Action::UpdateTag { project, index, name } => {
            let Some(tag) = app.utm_tags.list(&project).ok().and_then(|list| list.into_iter().nth(index)) else {
                return bad("no such tag");
            };
            match app.utm_tags.update(&project, &tag.id, &tag_input(name)) {
                Ok(Some(tag)) => ok(json!(tag.id)),
                Ok(None) => ok(json!(false)),
                Err(e) => bad(e),
            }
        }
        Action::DeleteTag { project, index } => {
            let Some(tag) = app.utm_tags.list(&project).ok().and_then(|list| list.into_iter().nth(index)) else {
                return bad("no such tag");
            };
            match app.utm_tags.delete(&project, &tag.id) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::UpdateGlobal { track_sessions } => {
            let mut settings = app.settings.global();
            settings.track_sessions = track_sessions;
            match app.settings.update_global(&settings) {
                Ok(()) => ok(json!(track_sessions)),
                Err(e) => bad(e),
            }
        }
        Action::UpdateEntitySettings { entity, track_sessions } => {
            let settings = EntityCollectionSettings {
                entity_id: entity.clone(),
                visitor_group_mode: None,
                track_sessions,
                track_utm_params: None,
                track_geo: None,
                data_retention: DataRetention::Inherit,
                allowed_hostnames: Vec::new(),
                ingest_drop_rules: Vec::new(),
            };
            match app.settings.update_entity(&settings) {
                Ok(()) => ok(json!(entity)),
                Err(e) => bad(e),
            }
        }
        Action::UpdateProjectSettings { project, hide_views } => {
            let mut overrides = BTreeMap::new();
            if hide_views {
                overrides.insert("views".to_string(), DisplayOverride::Hide);
            }
            let settings = ProjectDisplaySettings {
                project_id: project.clone(),
                metric_display_overrides: overrides,
                dimension_display_overrides: BTreeMap::new(),
            };
            match app.project_settings.update(&settings) {
                Ok(()) => ok(json!(project)),
                Err(e) => bad(e),
            }
        }
        Action::CreateSession { id, username } => {
            let expires = jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1);
            match app.sessions.create(&id, &username, expires, None, None, None) {
                Ok(()) => ok(json!(id)),
                Err(e) => bad(e),
            }
        }
        Action::DeleteSession { id } => match app.sessions.delete(&id) {
            Ok(()) => ok(json!(id)),
            Err(e) => bad(e),
        },
        Action::RevokeUserSessions { username } => match app.sessions.revoke_user(&username) {
            Ok(()) => ok(json!(username)),
            Err(e) => bad(e),
        },
        Action::CreateOAuthToken { username, hash } => {
            let expires = jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1);
            match app.oauth.create_token(
                &hash,
                TokenKind::Access,
                "client",
                &username,
                "session",
                "scope",
                "resource",
                expires,
            ) {
                Ok(()) => ok(json!(hash)),
                Err(e) => bad(e),
            }
        }
        Action::CheckOAuthToken { hash } => match app.oauth.get_token(&hash, TokenKind::Access, jiff::Timestamp::now()) {
            Ok(Some(_)) => ok(json!(true)),
            Ok(None) => ok(json!(false)),
            Err(e) => bad(e),
        },
        Action::AppendCustomEvent { entity } => {
            let event = Event {
                entity_id: entity.clone(),
                visitor_group_id: "visitor".into(),
                event: "signup".into(),
                created_at: jiff::Timestamp::now(),
                ..Default::default()
            };
            match app.events.append(std::iter::once(event)) {
                Ok(()) => ok(json!(entity)),
                Err(e) => bad(e),
            }
        }
        Action::CheckCustomData { entity } => match app.events.custom_data(&[entity]) {
            Ok(data) => ok(json!({ "events": data.events, "properties": data.properties })),
            Err(e) => bad(e),
        },
        Action::CheckProjectSettings { project } => match app.project_settings.get(&project) {
            Ok(settings) => ok(json!({
                "hide_views": settings.metric_display_overrides.get("views") == Some(&DisplayOverride::Hide)
            })),
            Err(e) => bad(e),
        },
        Action::CheckEntitySettings { entity } => {
            let settings = app.settings.entity(&entity);
            ok(json!({ "track_sessions": settings.track_sessions }))
        }
        Action::CompleteSetup { token } => {
            let app = app.clone();
            match app.onboarding.complete_setup(&token, move || {
                app.users.create("setup-user", "password123", UserRole::Admin)
            }) {
                Ok(changed) => ok(json!(changed)),
                Err(e) => bad(e),
            }
        }
        Action::ClearSetup => {
            app.onboarding.clear();
            ok(json!(true))
        }
    }
}

struct AppHost;

impl Host for AppHost {
    type App = Arc<Liwan>;
    type Action = Action;
    type Reply = Value;
    type Snap = Value;

    fn open(&self, _ctx: &HostCtx) -> Result<Self::App, Failure> {
        Liwan::new_memory(Config::default()).map_err(|e| Failure::assert("open", e.to_string()))
    }

    fn act(&self, app: &mut Self::App, action: Self::Action, _ctx: &HostCtx) -> Result<Self::Reply, Failure> {
        Ok(apply(app, action))
    }

    fn round(
        &self,
        app: &mut Self::App,
        actions: Vec<Self::Action>,
        _ctx: &HostCtx,
    ) -> Result<Vec<Self::Reply>, Failure> {
        parallel_round(app, actions, |app, action| Ok(apply(app, action)))
    }

    fn observe(&self, app: &Self::App, _ctx: &HostCtx) -> Option<Self::Snap> {
        snapshot(app)
    }
}

fn scope_ids(scope: &AccessScope) -> Vec<String> {
    match scope {
        AccessScope::All => Vec::new(),
        AccessScope::Selected(ids) => ids.clone(),
    }
}

fn snapshot(app: &Liwan) -> Option<Value> {
    let entities = app.entities.all().ok()?;
    let projects = app.projects.all().ok()?;
    let users = app.users.all().ok()?;
    let teams = app.teams.all().ok()?;
    let keys = app.api_keys.all().ok()?;

    let entity_json: Vec<Value> = entities
        .iter()
        .map(|entity| {
            let projects = app
                .entities
                .projects(&entity.id)
                .unwrap_or_default()
                .into_iter()
                .map(|p| json!(p.id))
                .collect::<Vec<_>>();
            json!({ "id": entity.id, "display_name": entity.display_name, "projects": projects })
        })
        .collect();

    let project_json: Vec<Value> = projects
        .iter()
        .map(|project| {
            let entities = app
                .projects
                .entities(&project.id)
                .unwrap_or_default()
                .into_iter()
                .map(|e| json!(e.id))
                .collect::<Vec<_>>();
            json!({ "id": project.id, "entities": entities })
        })
        .collect();

    let user_json: Vec<Value> = users
        .iter()
        .map(|user| json!({ "username": user.username, "display_name": user.display_name }))
        .collect();

    let team_json: Vec<Value> = teams
        .iter()
        .map(|team| {
            json!({
                "id": team.id,
                "users": team.users,
                "projects": scope_ids(&team.access.projects),
                "entities": scope_ids(&team.access.entities),
                "all_projects": matches!(team.access.projects, AccessScope::All),
                "all_entities": matches!(team.access.entities, AccessScope::All),
            })
        })
        .collect();

    let key_json: Vec<Value> = keys
        .iter()
        .map(|key| {
            json!({
                "id": key.id,
                "entities": scope_ids(&key.entities),
                "projects": scope_ids(&key.projects),
                "all_entities": matches!(key.entities, AccessScope::All),
                "all_projects": matches!(key.projects, AccessScope::All),
            })
        })
        .collect();

    let funnel_json: Vec<Value> = projects
        .iter()
        .flat_map(|project| {
            app.funnels
                .list(&project.id)
                .unwrap_or_default()
                .into_iter()
                .map(|funnel| json!({ "project": funnel.project_id, "id": funnel.id, "name": funnel.display_name }))
        })
        .collect();

    let tag_json: Vec<Value> = projects
        .iter()
        .flat_map(|project| {
            app.utm_tags
                .list(&project.id)
                .unwrap_or_default()
                .into_iter()
                .map(|tag| json!({ "project": tag.project_id, "id": tag.id, "name": tag.display_name, "url": tag.url }))
        })
        .collect();

    Some(json!({
        "entities": entity_json,
        "projects": project_json,
        "users": user_json,
        "teams": team_json,
        "keys": key_json,
        "funnels": funnel_json,
        "tags": tag_json,
        "setup_token": app.onboarding.token().is_some(),
        "global_track_sessions": app.settings.global().track_sessions,
    }))
}

fn fail(name: impl Into<String>, message: impl std::fmt::Display) -> Failure {
    Failure::assert(name, message.to_string())
}

fn strings(value: &Value, host: &str, array: &str, field: &str) -> Vec<String> {
    value[host][array]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row[field].as_str())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn uniqueness(name: &str, values: &[String]) -> Result<(), Failure> {
    let seen: HashSet<&str> = values.iter().map(String::as_str).collect();
    if seen.len() != values.len() {
        return Err(fail(name, format!("duplicate values: {values:?}")));
    }
    Ok(())
}

fn references_exist(name: &str, values: &[String], known: &[String]) -> Result<(), Failure> {
    let existing: HashSet<&str> = known.iter().map(String::as_str).collect();
    let missing: Vec<&str> = values.iter().map(String::as_str).filter(|id| !existing.contains(id)).collect();
    if !missing.is_empty() {
        return Err(fail(name, format!("dangling references: {missing:?}")));
    }
    Ok(())
}

/// Structural invariants that are true no matter what action ran.
fn invariants(snap: &Value) -> Result<(), Failure> {
    let entity_ids = strings(snap, "entities", "entities", "id");
    let project_ids = strings(snap, "projects", "projects", "id");
    let usernames = strings(snap, "users", "users", "username");

    uniqueness("unique-entity-ids", &entity_ids)?;
    uniqueness("unique-project-ids", &project_ids)?;
    uniqueness("unique-usernames", &usernames)?;
    uniqueness("unique-team-ids", &strings(snap, "teams", "teams", "id"))?;
    uniqueness("unique-key-ids", &strings(snap, "keys", "keys", "id"))?;
    uniqueness("unique-funnel-ids", &strings(snap, "funnels", "funnels", "id"))?;
    uniqueness("unique-tag-ids", &strings(snap, "tags", "tags", "id"))?;

    let lowercase: Vec<&str> = usernames.iter().map(String::as_str).filter(|name| *name != name.to_lowercase()).collect();
    if !lowercase.is_empty() {
        return Err(fail("usernames-are-lowercase", format!("non-lowercase users: {lowercase:?}")));
    }

    for team in snap["teams"]["teams"].as_array().into_iter().flatten() {
        let id = team["id"].as_str().unwrap_or("?");
        let members: Vec<String> = team["users"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("team-members-unique", &members)?;
        references_exist("team-members-exist", &members, &usernames)
            .map_err(|e| fail(format!("team-members-exist:{id}"), e.message))?;
        let team_projects: Vec<String> = team["projects"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("team-projects-unique", &team_projects)?;
        references_exist("team-projects-exist", &team_projects, &project_ids)
            .map_err(|e| fail(format!("team-projects-exist:{id}"), e.message))?;
        let team_entities: Vec<String> = team["entities"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("team-entities-unique", &team_entities)?;
        references_exist("team-entities-exist", &team_entities, &entity_ids)
            .map_err(|e| fail(format!("team-entities-exist:{id}"), e.message))?;
    }

    for key in snap["keys"]["keys"].as_array().into_iter().flatten() {
        let id = key["id"].as_str().unwrap_or("?");
        let key_entities: Vec<String> = key["entities"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("key-entities-unique", &key_entities)?;
        references_exist("key-entities-exist", &key_entities, &entity_ids)
            .map_err(|e| fail(format!("key-entities-exist:{id}"), e.message))?;
        let key_projects: Vec<String> = key["projects"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("key-projects-unique", &key_projects)?;
        references_exist("key-projects-exist", &key_projects, &project_ids)
            .map_err(|e| fail(format!("key-projects-exist:{id}"), e.message))?;
    }

    for project in snap["projects"]["projects"].as_array().into_iter().flatten() {
        let id = project["id"].as_str().unwrap_or("?");
        let members: Vec<String> = project["entities"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("project-entities-unique", &members)?;
        references_exist("project-entities-exist", &members, &entity_ids)
            .map_err(|e| fail(format!("project-entities-exist:{id}"), e.message))?;
    }

    for entity in snap["entities"]["entities"].as_array().into_iter().flatten() {
        let id = entity["id"].as_str().unwrap_or("?");
        let members: Vec<String> = entity["projects"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        uniqueness("entity-projects-unique", &members)?;
        references_exist("entity-projects-exist", &members, &project_ids)
            .map_err(|e| fail(format!("entity-projects-exist:{id}"), e.message))?;
    }

    let funnel_projects: Vec<String> = snap["funnels"]["funnels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|funnel| funnel["project"].as_str().map(str::to_owned))
        .collect();
    references_exist("funnel-projects-exist", &funnel_projects, &project_ids)?;

    let tag_projects: Vec<String> = snap["tags"]["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tag| tag["project"].as_str().map(str::to_owned))
        .collect();
    references_exist("tag-projects-exist", &tag_projects, &project_ids)?;

    Ok(())
}

struct CrudTest;

impl Test for CrudTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "crud".to_owned(),
            description: Some("entity/project/user/team/key/funnel/tag/settings services".to_owned()),
            max_steps: Some(18),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        let snap = w.snapshot("app").cloned().unwrap_or(json!({}));
        let entity_ids = strings(&snap, "entities", "entities", "id");
        let project_ids = strings(&snap, "projects", "projects", "id");
        let usernames = strings(&snap, "users", "users", "username");
        let id = |i: usize| IDS[i % IDS.len()].to_string();
        let mut choices = vec![
            Choice::exact(Action::CreateEntity { id: id(0), projects: vec![id(3)] }),
            Choice::exact(Action::CreateEntity { id: id(1), projects: vec![id(0), id(0)] }),
            Choice::exact(Action::CreateProject { id: id(0), visibility: ProjectVisibility::Private }),
            Choice::exact(Action::CreateUser { username: id(4), role: UserRole::User }),
            Choice::exact(Action::CreateUser { username: "MixedCase".into(), role: UserRole::User }),
            Choice::exact(Action::UpdateUser { username: "MixedCase".into(), role: UserRole::Admin }),
            Choice::exact(Action::CreateTeam { name: "team".into() }),
            Choice::exact(Action::CreateKey { name: "key".into(), entities: AccessScope::Selected(vec![id(0)]), projects: AccessScope::Selected(vec![]) }),
            Choice::exact(Action::UpdateGlobal { track_sessions: false }),
            Choice::exact(Action::UpdateGlobal { track_sessions: true }),
            Choice::exact(Action::CreateSession { id: "s1".into(), username: "MixedCase".into() }),
            Choice::exact(Action::RevokeUserSessions { username: "MixedCase".into() }),
        ];
        if let Some(id0) = entity_ids.first() {
            choices.push(Choice::exact(Action::SetEntityProjects { id: id0.clone(), projects: vec![id(0), id(0)] }));
            choices.push(Choice::exact(Action::DeleteEntity { id: id0.clone() }));
            choices.push(Choice::exact(Action::UpdateEntitySettings { entity: id0.clone(), track_sessions: Some(false) }));
        }
        if let Some(id0) = project_ids.first() {
            choices.push(Choice::exact(Action::SetProjectEntities { id: id0.clone(), entities: vec![id(0), id(0)] }));
            choices.push(Choice::exact(Action::DeleteProject { id: id0.clone() }));
            choices.push(Choice::exact(Action::CreateFunnel { project: id0.clone(), name: "funnel".into() }));
            choices.push(Choice::exact(Action::CreateTag { project: id0.clone(), name: "tag".into() }));
            choices.push(Choice::exact(Action::UpdateProjectSettings { project: id0.clone(), hide_views: true }));
            choices.push(Choice::exact(Action::ReorderProjects { ids: project_ids.clone() }));
        }
        if usernames.iter().any(|name| name.eq_ignore_ascii_case("mixedcase")) {
            choices.push(Choice::exact(Action::UpdateUser { username: "MixedCase".into(), role: UserRole::Admin }));
        }
        if let Some(name) = usernames.first() {
            choices.push(Choice::exact(Action::UpdateUser { username: name.clone(), role: UserRole::Admin }));
            choices.push(Choice::exact(Action::DeleteUser { username: name.clone() }));
            choices.push(Choice::exact(Action::RevokeUserSessions { username: name.clone() }));
        }
        if snap["teams"]["teams"].as_array().is_some_and(|teams| !teams.is_empty()) {
            choices.push(Choice::exact(Action::UpdateTeam { index: 0, name: "team2".into(), users: usernames.clone() }));
            if usernames.iter().any(|name| name.eq_ignore_ascii_case("mixedcase")) {
                choices.push(Choice::exact(Action::UpdateTeam {
                    index: 0,
                    name: "team2".into(),
                    users: vec!["MixedCase".into()],
                }));
            }
        }
        if snap["keys"]["keys"].as_array().is_some_and(|keys| !keys.is_empty()) {
            choices.push(Choice::exact(Action::UpdateKey { index: 0, name: "key2".into(), entities: AccessScope::Selected(vec![id(0)]), projects: AccessScope::Selected(vec![]) }));
            choices.push(Choice::exact(Action::RegenerateKey { index: 0 }));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        let user_exists = |name: &str| {
            w.snapshot("app")
                .and_then(|snap| snap["users"]["users"].as_array())
                .is_some_and(|users| users.iter().any(|user| user["username"].as_str() == Some(name)))
        };
        let should_change = match &action {
            Action::UpdateUser { username, .. } => user_exists(&username.to_lowercase()),
            Action::UpdateTeam { users, .. } => users.iter().all(|name| user_exists(&name.to_lowercase())),
            _ => false,
        };
        if should_change && !reply["v"].as_bool().unwrap_or(false) {
            return Err(fail("update-reported-no-change", format!("{action:?} reported no change")));
        }
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let snap = w.snapshot("app").ok_or_else(|| fail("missing-snapshot", "no app snapshot"))?;
        invariants(snap)
    }
}

struct UserCaseTest;

impl Test for UserCaseTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "user-case".to_owned(),
            description: Some("a mixed-case username resolves like the lowercase one".to_owned()),
            max_steps: Some(4),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![
            Choice::exact(Action::CreateUser { username: "MixedCase".into(), role: UserRole::User }),
            Choice::exact(Action::UpdateUser { username: "MixedCase".into(), role: UserRole::Admin }),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        if let Action::UpdateUser { username, .. } = action {
            let exists = w.app::<Arc<Liwan>>("app").users.get(&username.to_lowercase()).is_ok();
            if exists && !reply["v"].as_bool().unwrap_or(false) {
                return Err(fail("update-mixed-case-user", format!("{username} exists as lowercase but update failed")));
            }
        }
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

struct TeamCaseTest;

impl Test for TeamCaseTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "team-case".to_owned(),
            description: Some("mixed-case member names resolve like lowercase ones".to_owned()),
            max_steps: Some(4),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![
            Choice::exact(Action::CreateUser { username: "MixedCase".into(), role: UserRole::User }),
            Choice::exact(Action::CreateTeam { name: "team".into() }),
            Choice::exact(Action::UpdateTeam { index: 0, name: "team2".into(), users: vec!["MixedCase".into()] }),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        if let Action::UpdateTeam { users, .. } = action {
            let app = w.app::<Arc<Liwan>>("app");
            let team_exists = app.teams.all().is_ok_and(|teams| !teams.is_empty());
            let all_exist = users.iter().all(|name| app.users.get(&name.to_lowercase()).is_ok());
            if team_exists && all_exist && !reply["v"].as_bool().unwrap_or(false) {
                return Err(fail("update-team-mixed-case", "mixed-case member exists but team update failed"));
            }
        }
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize)]
struct OauthState {
    created: bool,
    revoked_after_create: bool,
}

struct OauthCaseTest;

impl Test for OauthCaseTest {
    type State = OauthState;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "oauth-case".to_owned(),
            description: Some("revoking a user also revokes their agent tokens".to_owned()),
            max_steps: Some(4),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) -> Self::State {
        OauthState::default()
    }

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![
            Choice::exact(Action::CreateOAuthToken { username: "alice".into(), hash: "h1".into() }),
            Choice::exact(Action::RevokeUserSessions { username: "Alice".into() }),
            Choice::exact(Action::CheckOAuthToken { hash: "h1".into() }),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        match &action {
            Action::CreateOAuthToken { .. } => {
                w.state.created = true;
                w.state.revoked_after_create = false;
            }
            Action::RevokeUserSessions { .. } if w.state.created => w.state.revoked_after_create = true,
            _ => {}
        }
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        if let Action::CheckOAuthToken { .. } = action {
            if w.state.created && w.state.revoked_after_create && reply["v"].as_bool().unwrap_or(false) {
                return Err(fail("token-survives-revoke", "a mixed-case revoke left an agent token active"));
            }
        }
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize)]
struct DedupTest;

impl Test for DedupTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "dedup".to_owned(),
            description: Some("membership id lists are sets, duplicates are harmless".to_owned()),
            max_steps: Some(6),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        let snap = w.snapshot("app").cloned().unwrap_or(json!({}));
        let entities = strings(&snap, "entities", "entities", "id");
        let projects = strings(&snap, "projects", "projects", "id");
        let mut choices = vec![Choice::exact(Action::CreateProject {
            id: "p".into(),
            visibility: ProjectVisibility::Private,
        })];
        if projects.iter().any(|id| id == "p") {
            choices.push(Choice::exact(Action::CreateEntity { id: "e".into(), projects: vec!["p".into(), "p".into()] }));
        }
        if let Some(entity) = entities.first() {
            choices.push(Choice::exact(Action::CreateProjectWithEntities {
                id: "p".into(),
                entities: vec![entity.clone(), entity.clone()],
            }));
        }
        if let Some(project) = projects.first() {
            choices.push(Choice::exact(Action::SetEntityProjects {
                id: "e".into(),
                projects: vec![project.clone(), project.clone()],
            }));
            choices.push(Choice::exact(Action::SetProjectEntities {
                id: project.clone(),
                entities: vec!["e".into(), "e".into()],
            }));
        }
        choices
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, _w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        if matches!(
            action,
            Action::CreateEntity { .. }
                | Action::CreateProjectWithEntities { .. }
                | Action::SetEntityProjects { .. }
                | Action::SetProjectEntities { .. }
        ) && !reply["ok"].as_bool().unwrap_or(false)
        {
            return Err(fail("duplicate-membership-rejected", format!("{action:?} failed: {}", reply["err"])));
        }
        Ok(())
    }

    fn check(&self, w: &World<'_, Self::State>) -> Result<(), Failure> {
        let snap = w.snapshot("app").ok_or_else(|| fail("missing-snapshot", "no app snapshot"))?;
        invariants(snap)
    }
}

struct KeyNameTest;

impl Test for KeyNameTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "key-name".to_owned(),
            description: Some("API key names are limited in characters, not bytes".to_owned()),
            max_steps: Some(3),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![Choice::exact(Action::CreateKey {
            name: "é".repeat(60),
            entities: AccessScope::Selected(vec![]),
            projects: AccessScope::Selected(vec![]),
        })]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, _w: &mut World<'_, Self::State>, _sent: &Sent, reply: Value) -> Result<(), Failure> {
        if !reply["ok"].as_bool().unwrap_or(false) {
            return Err(fail("key-name-byte-limit", format!("60-character name rejected: {}", reply["err"])));
        }
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

struct OrphanSettingsTest;

impl Test for OrphanSettingsTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "orphan-settings".to_owned(),
            description: Some("settings cannot be written for resources that do not exist".to_owned()),
            max_steps: Some(6),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![
            Choice::exact(Action::UpdateProjectSettings { project: "ghost".into(), hide_views: true }),
            Choice::exact(Action::CheckProjectSettings { project: "ghost".into() }),
            Choice::exact(Action::UpdateEntitySettings { entity: "ghost".into(), track_sessions: Some(false) }),
            Choice::exact(Action::CheckEntitySettings { entity: "ghost".into() }),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        match action {
            Action::CheckProjectSettings { .. } if reply["v"]["hide_views"].as_bool().unwrap_or(false) => {
                Err(fail("orphan-project-settings", "display settings exist for a project that does not exist"))
            }
            Action::CheckEntitySettings { .. } if reply["v"]["track_sessions"].as_bool() == Some(false) => {
                Err(fail("orphan-entity-settings", "collection settings exist for an entity that does not exist"))
            }
            _ => Ok(()),
        }
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Serialize)]
struct CustomDataState {
    appended: bool,
    checks: u32,
}

struct CustomDataTest;

impl Test for CustomDataTest {
    type State = CustomDataState;
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "custom-data".to_owned(),
            description: Some("a custom-data cache miss racing an append must not stay stale".to_owned()),
            max_steps: Some(6),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: Some(2),
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) -> Self::State {
        CustomDataState::default()
    }

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![
            Choice::exact(Action::AppendCustomEvent { entity: "e".into() }).weight(2),
            Choice::exact(Action::CheckCustomData { entity: "e".into() }).weight(2),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        match action {
            Action::AppendCustomEvent { .. } => w.state.appended = true,
            Action::CheckCustomData { .. } if w.state.appended => w.state.checks += 1,
            _ => {}
        }
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        if let Action::CheckCustomData { .. } = action {
            if w.state.appended && w.state.checks >= 2 && !reply["v"]["events"].as_bool().unwrap_or(false) {
                return Err(fail("custom-data-cache-stale", "appended custom event is invisible after a cache miss"));
            }
        }
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

struct SessionTest;

impl Test for SessionTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "sessions".to_owned(),
            description: Some("session lifetime, revoke and case-folded usernames".to_owned()),
            max_steps: Some(10),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: Some(2),
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, _w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        vec![
            Choice::exact(Action::CreateSession { id: "s1".into(), username: "alice".into() }),
            Choice::exact(Action::CreateSession { id: "s2".into(), username: "Alice".into() }),
            Choice::exact(Action::DeleteSession { id: "s1".into() }),
            Choice::exact(Action::DeleteSession { id: "s2".into() }),
            Choice::exact(Action::RevokeUserSessions { username: "alice".into() }),
            Choice::exact(Action::RevokeUserSessions { username: "Alice".into() }),
        ]
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

struct OnboardingTest;

impl Test for OnboardingTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        TestInfo {
            id: "onboarding".to_owned(),
            description: Some("setup token is single-use".to_owned()),
            max_steps: Some(10),
            bug: None,
            services: None,
            hosts: vec!["app".to_owned()],
            concurrency: None,
            allow_pending: None,
            processes: None,
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", AppHost)
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, Self::State>) -> Vec<Choice<Self::Action>> {
        let has_token = w.snapshot("app").and_then(|snap| snap["setup_token"].as_bool()).unwrap_or(false);
        let mut choices = vec![Choice::exact(Action::CompleteSetup { token: "wrong".into() })];
        if has_token {
            choices.push(Choice::exact(Action::CompleteSetup { token: "token".into() }));
        }
        choices.push(Choice::exact(Action::ClearSetup));
        choices
    }

    fn act(&self, w: &mut World<'_, Self::State>, action: Self::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, Self::State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let action = sent.decode::<Action>().map_err(|e| fail("decode-action", e.to_string()))?;
        if let Action::CompleteSetup { .. } = action {
            let completed = reply["ok"].as_bool().unwrap_or(false) && reply["v"].as_bool().unwrap_or(false);
            if completed {
                let snap = w.snapshot("app").unwrap();
                if snap["setup_token"].as_bool().unwrap_or(false) {
                    return Err(fail("token-cleared", "token survived a completed setup"));
                }
            }
        }
        Ok(())
    }

    fn check(&self, _w: &World<'_, Self::State>) -> Result<(), Failure> {
        Ok(())
    }
}

fn main() {
    let tests: Vec<Box<dyn ErasedTest>> = vec![
        Box::new(CrudTest),
        Box::new(DedupTest),
        Box::new(UserCaseTest),
        Box::new(TeamCaseTest),
        Box::new(OauthCaseTest),
        Box::new(CustomDataTest),
        Box::new(KeyNameTest),
        Box::new(OrphanSettingsTest),
        Box::new(SessionTest),
        Box::new(OnboardingTest),
    ];
    if let Err(err) = serve_tests(tests) {
        eprintln!("liwan tear host: {err}");
        std::process::exit(1);
    }
}
