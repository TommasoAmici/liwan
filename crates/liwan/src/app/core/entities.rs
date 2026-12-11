use anyhow::{Result, bail};
use quick_cache::sync::Cache;
use std::collections::HashMap;
use std::sync::Arc;

use crate::app::{LiwanSettings, SqlitePool, models};
use crate::utils::validate;

#[derive(Clone)]
pub struct LiwanEntities {
    pool: SqlitePool,
    existing: Arc<Cache<String, ()>>,
    settings: Option<LiwanSettings>,
}

impl LiwanEntities {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool, existing: Arc::new(Cache::new(512)), settings: None }
    }

    /// Attach the collection settings store so entity deletion can drop cached overrides.
    pub fn with_settings(mut self, settings: LiwanSettings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Get all entities
    pub fn all(&self) -> Result<Vec<models::Entity>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare("select id, display_name from entities")?;
        let entities = stmt
            .query_map([], |row| Ok(models::Entity { id: row.get("id")?, display_name: row.get("display_name")? }))?;
        Ok(entities.collect::<Result<Vec<models::Entity>, rusqlite::Error>>()?)
    }

    /// Create a new entity
    pub fn create(&self, entity: &models::Entity, initial_projects: &[String]) -> Result<()> {
        if !validate::is_valid_id(&entity.id) {
            bail!("invalid entity ID");
        }

        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        tx.execute(
            "insert into entities (id, display_name) values (:id, :display_name)",
            rusqlite::named_params! { ":id": entity.id, ":display_name": entity.display_name },
        )?;
        {
            let mut exists = tx.prepare_cached("select 1 from projects where id = ? limit 1")?;
            for project_id in initial_projects {
                if !exists.exists([project_id])? {
                    bail!("project not found: {project_id}");
                }
                tx.execute(
                    "insert or ignore into project_entities (project_id, entity_id) values (:project_id, :entity_id)",
                    rusqlite::named_params! { ":project_id": project_id, ":entity_id": entity.id },
                )?;
            }
        }
        tx.commit()?;
        self.existing.insert(entity.id.clone(), ());
        Ok(())
    }

    /// Update an entity
    pub fn update(&self, entity: &models::Entity) -> Result<models::Entity> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached("update entities set display_name = :display_name where id = :id")?;
        let updated = stmt.execute(rusqlite::named_params! { ":display_name": entity.display_name, ":id": entity.id })?;
        if updated == 0 {
            bail!("entity not found: {}", entity.id);
        }
        Ok(entity.clone())
    }

    /// Update an entity's project memberships
    pub fn update_projects(&self, entity_id: &str, project_ids: &[String]) -> Result<()> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        tx.execute("delete from project_entities where entity_id = ?", rusqlite::params![entity_id])?;
        {
            let mut exists = tx.prepare_cached("select 1 from projects where id = ? limit 1")?;
            for project_id in project_ids {
                if !exists.exists([project_id])? {
                    bail!("project not found: {project_id}");
                }
                tx.execute(
                    "insert into project_entities (project_id, entity_id) values (:project_id, :entity_id)",
                    rusqlite::named_params! { ":project_id": project_id, ":entity_id": entity_id },
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Update an entity's display name and/or project memberships in one transaction.
    ///
    /// A missing project aborts the whole update, so a rejected membership change
    /// never leaves a partially applied rename behind.
    pub fn update_details(
        &self,
        entity_id: &str,
        display_name: Option<&str>,
        project_ids: Option<&[String]>,
    ) -> Result<()> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        if let Some(display_name) = display_name {
            let changed = tx.execute(
                "update entities set display_name = ? where id = ?",
                rusqlite::params![display_name, entity_id],
            )?;
            if changed == 0 {
                bail!("entity not found: {entity_id}");
            }
        }
        if let Some(project_ids) = project_ids {
            tx.execute("delete from project_entities where entity_id = ?", rusqlite::params![entity_id])?;
            let mut exists = tx.prepare_cached("select 1 from projects where id = ? limit 1")?;
            for project_id in project_ids {
                if !exists.exists([project_id])? {
                    bail!("project not found: {project_id}");
                }
                tx.execute(
                    "insert into project_entities (project_id, entity_id) values (:project_id, :entity_id)",
                    rusqlite::named_params! { ":project_id": project_id, ":entity_id": entity_id },
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete an entity without removing associated events
    pub fn delete(&self, id: &str) -> Result<()> {
        let mut conn = self.pool.get()?;
        let tx = conn.transaction()?;
        tx.execute("delete from api_key_entities where entity_id = ?", rusqlite::params![id])?;
        tx.execute("delete from team_entities where entity_id = ?", [id])?;
        tx.execute("delete from entity_settings where entity_id = ?", rusqlite::params![id])?;
        let deleted = tx.execute("delete from entities where id = ?", rusqlite::params![id])?;
        if deleted == 0 {
            bail!("entity not found: {id}");
        }
        tx.execute("delete from project_entities where entity_id = ?", rusqlite::params![id])?;
        tx.commit()?;
        self.existing.remove(id);
        if let Some(settings) = &self.settings {
            settings.invalidate_entity(id);
        }
        Ok(())
    }

    /// Get all projects associated with an entity
    pub fn projects(&self, entity_id: &str) -> Result<Vec<models::Project>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select p.id, p.display_name, p.visibility, p.secret from projects p join project_entities pe on p.id = pe.project_id where pe.entity_id = ?
             order by p.sort_order, p.display_name collate nocase, p.id",
        )?;
        let projects = stmt.query_map(rusqlite::params![entity_id], |row| {
            Ok(models::Project {
                id: row.get("id")?,
                display_name: row.get("display_name")?,
                visibility: row.get("visibility")?,
                secret: row.get("secret")?,
            })
        })?;
        Ok(projects.collect::<Result<Vec<models::Project>, rusqlite::Error>>()?)
    }

    /// Get every entity's projects in one query, for the entity list screen.
    pub fn projects_by_entity(&self) -> Result<HashMap<String, Vec<models::Project>>> {
        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached(
            "select pe.entity_id, p.id, p.display_name, p.visibility, p.secret
             from project_entities pe join projects p on p.id = pe.project_id
             order by p.sort_order, p.display_name collate nocase, p.id",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                models::Project {
                    id: row.get(1)?,
                    display_name: row.get(2)?,
                    visibility: row.get(3)?,
                    secret: row.get(4)?,
                },
            ))
        })?;

        let mut projects: HashMap<String, Vec<models::Project>> = HashMap::new();
        for row in rows {
            let (entity_id, project) = row?;
            projects.entry(entity_id).or_default().push(project);
        }
        Ok(projects)
    }

    /// Check if an entity exists
    pub fn exists(&self, id: &str) -> Result<bool> {
        if self.existing.get(id).is_some() {
            return Ok(true);
        }

        let conn = self.pool.get()?;
        let mut stmt = conn.prepare_cached("select 1 from entities where id = ? limit 1")?;
        let exists = stmt.exists([id])?;
        if exists {
            self.existing.insert(id.to_string(), ());
        }
        Ok(exists)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Liwan, models::ProjectVisibility};
    use crate::config::Config;

    #[test]
    fn create_ignores_duplicate_project_ids() {
        let app = Liwan::new_memory(Config::default()).unwrap();
        app.projects
            .create(
                &models::Project {
                    id: "p".into(),
                    display_name: "p".into(),
                    visibility: ProjectVisibility::Private,
                    secret: None,
                },
                &[],
            )
            .unwrap();

        app.entities
            .create(&models::Entity { id: "e".into(), display_name: "e".into() }, &["p".into(), "p".into()])
            .unwrap();

        let projects = app.entities.projects("e").unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].id, "p");
    }

    #[test]
    fn update_rejects_missing_entity() {
        let app = Liwan::new_memory(Config::default()).unwrap();

        let result = app.entities.update(&models::Entity {
            id: "missing".into(),
            display_name: "Missing".into(),
        });

        assert!(result.is_err(), "updating a missing entity must fail");
    }

    #[test]
    fn delete_invalidates_cached_entity_settings() {
        let app = Liwan::new_memory(Config::default()).unwrap();
        app.entities.create(&models::Entity { id: "e".into(), display_name: "e".into() }, &[]).unwrap();
        app.settings
            .update_entity(&models::EntityCollectionSettings {
                entity_id: "e".into(),
                visitor_group_mode: None,
                track_sessions: Some(false),
                track_utm_params: None,
                track_geo: None,
                data_retention: models::DataRetention::Inherit,
                allowed_hostnames: Vec::new(),
                ingest_drop_rules: Vec::new(),
            })
            .unwrap();
        assert_eq!(app.settings.entity("e").track_sessions, Some(false));

        app.entities.delete("e").unwrap();

        assert_eq!(app.settings.entity("e").track_sessions, None);

        // Recreating an entity with the same id must not resurrect the old overrides.
        app.entities.create(&models::Entity { id: "e".into(), display_name: "e".into() }, &[]).unwrap();
        assert_eq!(app.settings.entity("e").track_sessions, None);
    }

    #[test]
    fn delete_rejects_a_missing_entity() {
        let app = Liwan::new_memory(Config::default()).unwrap();
        app.entities.create(&models::Entity { id: "e".into(), display_name: "e".into() }, &[]).unwrap();

        assert!(app.entities.delete("missing").is_err());
        assert_eq!(app.entities.all().unwrap().len(), 1);
    }
}
