use crate::middleware::auth::AuthenticatedUser;
use actix_web::{get, web, HttpResponse, Result};
use autopulse_database::conn::DatabaseType;
use autopulse_service::manager::PulseManager;
use autopulse_service::settings::app::App;
use autopulse_service::settings::targets::Target;
use autopulse_service::settings::triggers::Trigger;
use autopulse_service::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

fn default_database_type() -> DatabaseType {
    DatabaseType::default()
}

#[derive(Deserialize, Debug)]
pub struct TemplateQuery {
    /// Database type for the configuration (see [`DatabaseType`]) (default: sqlite)
    #[serde(default = "default_database_type")]
    pub database: DatabaseType,
    /// Comma-separated list of trigger types to include (see [`Trigger`]) (default: manual)
    pub triggers: Option<String>,
    /// Comma-separated list of target types to include (see [`Target`])
    pub targets: Option<String>,
    /// Output format (json or toml) (default: toml)
    pub output: Option<OutputType>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum OutputType {
    Json,
    Toml,
}

#[derive(Serialize)]
pub struct TemplateResponse {
    pub config: String,
    pub version: String,
}

/// GET /api/config-template
///
/// Returns the base Autopulse configuration template with requested components.
/// This allows external applications to get the current Autopulse configuration
/// structure without hardcoding it.
#[get("/api/config-template")]
pub async fn config_template(
    query: web::Query<TemplateQuery>,
    _auth: AuthenticatedUser,
    _manager: web::Data<PulseManager>,
) -> Result<HttpResponse> {
    let triggers = templates(query.triggers.as_deref(), trigger_template)
        .map_err(|e| actix_web::error::ErrorBadRequest(format!("Invalid trigger types: {e}")))?;
    let targets = templates(query.targets.as_deref(), target_template)
        .map_err(|e| actix_web::error::ErrorBadRequest(format!("Invalid target types: {e}")))?;

    let response = generate_config_template(
        &query.database,
        triggers,
        targets,
        query.output.as_ref().unwrap_or(&OutputType::Toml),
    )
    .map_err(|e| {
        actix_web::error::ErrorInternalServerError(format!(
            "failed to generate config template: {}",
            e
        ))
    })?;

    Ok(HttpResponse::Ok().json(response))
}

fn trigger_template(kind: &str) -> serde_json::Result<Trigger> {
    serde_json::from_value(json!({ "type": kind, "paths": ["/media"] }))
}

/// Offers every placeholder a target can need; each type keeps only the fields it has.
fn target_template(kind: &str) -> serde_json::Result<Target> {
    let mut template = json!({
        "type": kind,
        "url": "{url}",
        "token": "{token}",
        "db_id": "{library_id}",
        "auth": { "username": "{username}", "password": "{password}" },
        "raw": "echo 'Processing $FILE_PATH'",
    });
    // Silo has no item refresh endpoint.
    if kind == "silo" {
        template["refresh_metadata"] = false.into();
    }
    serde_json::from_value(template)
}

/// Builds the template of each type in a comma-separated list, next to its type name.
fn templates<T>(
    kinds: Option<&str>,
    template: fn(&str) -> serde_json::Result<T>,
) -> serde_json::Result<Vec<(String, T)>> {
    kinds
        .into_iter()
        .flat_map(|kinds| kinds.split(','))
        .map(str::trim)
        .map(|kind| Ok((kind.to_string(), template(kind)?)))
        .collect()
}

/// Inserts under `name`, or `name_1`, `name_2` and so on when it is taken.
fn insert_numbered<T>(map: &mut HashMap<String, T>, name: String, value: T) {
    let mut key = name.clone();
    let mut count = 0;

    while map.contains_key(&key) {
        count += 1;
        key = format!("{name}_{count}");
    }

    map.insert(key, value);
}

/// Generates configuration templates based on requested database and service types.
///
/// This function creates the base app configuration for the specified database type
/// and includes only the requested trigger and target templates. Templates contain
/// placeholder values (like {name}, {url}, {token}) that consuming applications
/// can replace with actual values.
///
/// # Arguments
/// * `database` - The type of database to configure (see [`DatabaseType`]).
/// * `triggers` - The trigger templates to include, with their type names.
/// * `targets` - The target templates to include, with their type names.
/// * `output_type` - The desired output format for the configuration (see [`OutputType`]).
fn generate_config_template(
    database: &DatabaseType,
    triggers: Vec<(String, Trigger)>,
    targets: Vec<(String, Target)>,
    output_type: &OutputType,
) -> anyhow::Result<impl Serialize> {
    let app = App {
        database_url: database.default_url(),
        ..Default::default()
    };

    let mut settings = Settings {
        app,
        ..Default::default()
    };

    for (name, trigger) in triggers {
        insert_numbered(&mut settings.triggers, name, trigger);
    }

    for (name, target) in targets {
        insert_numbered(&mut settings.targets, name, target);
    }

    let app_config = match output_type {
        OutputType::Json => serde_json::to_string_pretty(&settings)?,
        OutputType::Toml => toml::to_string_pretty(&settings)?,
    };

    Ok(TemplateResponse {
        config: app_config,
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use autopulse_service::settings::targets::command::Program;

    #[test]
    fn test_generate_config_template_json_manual_trigger_plex_target() {
        let triggers = templates(Some("manual"), trigger_template).unwrap();
        let targets = templates(Some("plex"), target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Json,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        assert!(response["config"].is_string());
        assert!(response["version"].is_string());
        let config_str = response["config"].as_str().unwrap();
        assert!(config_str.contains("manual"));
        assert!(config_str.contains("plex"));
    }

    #[test]
    fn test_generate_config_template_toml_multiple_triggers_targets() {
        let triggers = templates(Some("manual,radarr,sonarr"), trigger_template).unwrap();
        let targets = templates(Some("jellyfin,tdarr"), target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Toml,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        assert!(response["config"].is_string());
        assert!(response["version"].is_string());
        let config_str = response["config"].as_str().unwrap();
        assert!(config_str.contains("manual"));
        assert!(config_str.contains("radarr"));
        assert!(config_str.contains("sonarr"));
        assert!(config_str.contains("jellyfin"));
        assert!(config_str.contains("tdarr"));
    }

    #[test]
    fn test_generate_config_template_empty_triggers_targets() {
        let triggers = templates(None, trigger_template).unwrap();
        let targets = templates(None, target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Json,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        assert!(response["config"].is_string());
        assert!(response["version"].is_string());
        let config_str = response["config"].as_str().unwrap();
        // Should not contain any custom triggers/targets
        assert!(config_str.contains("manual"));
        assert!(!config_str.contains("plex"));
    }

    #[test]
    fn test_generate_config_template_invalid_output_type() {
        let triggers = templates(Some("manual"), trigger_template).unwrap();
        let targets = templates(Some("plex"), target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Toml,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        assert!(response["config"].is_string());
        let config_str = response["config"].as_str().unwrap();
        assert!(config_str.contains("manual"));
        assert!(config_str.contains("plex"));
    }

    #[test]
    fn test_generate_config_template_multiple_same_type() {
        let triggers = templates(Some("manual,manual"), trigger_template).unwrap();
        let targets = templates(Some("plex,plex"), target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Toml,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        assert!(response["config"].is_string());
        let config_str = response["config"].as_str().unwrap();
        assert!(config_str.contains("manual"));
        assert!(config_str.contains("manual_1"));
        assert!(config_str.contains("plex"));
        assert!(config_str.contains("plex_1"));
    }

    #[test]
    fn generated_json_command_template_round_trips_with_a_runnable_command() {
        let triggers = templates(None, trigger_template).unwrap();
        let targets = templates(Some("command"), target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Json,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        let config_str = response["config"].as_str().unwrap();
        let settings: Settings = serde_json::from_str(config_str).unwrap();

        let Some(Target::Command(command)) = settings.targets.get("command") else {
            panic!("expected generated command target");
        };

        assert!(matches!(command.program, Program::Raw(_)));
    }

    #[test]
    fn generated_toml_command_template_round_trips_with_a_runnable_command() {
        let triggers = templates(None, trigger_template).unwrap();
        let targets = templates(Some("command"), target_template).unwrap();
        let result = generate_config_template(
            &DatabaseType::default(),
            triggers,
            targets,
            &OutputType::Toml,
        )
        .unwrap();

        let response = serde_json::to_value(&result).unwrap();
        let config_str = response["config"].as_str().unwrap();
        let settings: Settings = toml::from_str(config_str).unwrap();

        let Some(Target::Command(command)) = settings.targets.get("command") else {
            panic!("expected generated command target");
        };

        assert!(matches!(command.program, Program::Raw(_)));
    }

    #[test]
    fn every_type_has_a_template_and_unknown_types_are_rejected() {
        let targets = "plex,jellyfin,emby,tdarr,sonarr,radarr,command,fileflows,autopulse,audiobookshelf,silo";
        let triggers = "manual,bazarr,autoscan,radarr,sonarr,sportarr,tdarr,lidarr,readarr,notify";

        assert_eq!(templates(Some(targets), target_template).unwrap().len(), 11);
        assert_eq!(
            templates(Some(triggers), trigger_template).unwrap().len(),
            10
        );
        assert!(templates(Some("plex,unknown"), target_template).is_err());
    }
}
