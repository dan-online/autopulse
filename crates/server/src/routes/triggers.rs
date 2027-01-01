use crate::middleware::auth::AuthenticatedUser;
use actix_web::{
    get, post,
    web::{Bytes, Data, Path, PayloadConfig, Query, ServiceConfig},
    HttpRequest, HttpResponse, Result,
};
use autopulse_database::models::{FoundStatus, NewScanEvent};
use autopulse_service::settings::triggers::{autoscan::AutoscanQueryParams, ScanPath, Trigger};
use autopulse_service::{
    manager::PulseManager, settings::triggers::manual::ManualQueryParams,
    settings::webhooks::EventType,
};
use autopulse_utils::sify;
use serde::Deserialize;
use tracing::{debug, debug_span, error, info};

// Big Sonarr renames go over the 256 KiB default.
const MAX_WEBHOOK_BYTES: usize = 16 * 1024 * 1024;

pub fn configure(cfg: &mut ServiceConfig) {
    cfg.app_data(PayloadConfig::new(MAX_WEBHOOK_BYTES))
        .service(trigger_get)
        .service(trigger_post);
}

#[derive(Deserialize)]
#[serde(untagged)]
enum TriggerQueryParams {
    Manual(ManualQueryParams),
    Autoscan(AutoscanQueryParams),
}

#[post("/triggers/{trigger}")]
pub async fn trigger_post(
    req: HttpRequest,
    trigger: Path<String>,
    manager: Data<PulseManager>,
    _auth: AuthenticatedUser,
    body: Bytes,
) -> Result<HttpResponse> {
    let trigger_name = trigger.into_inner();

    if body.is_empty() {
        let query = Query::<TriggerQueryParams>::from_query(req.query_string())
            .map_err(actix_web::error::ErrorBadRequest)?;
        return trigger_get_inner(query.into_inner(), &trigger_name, &manager).await;
    }

    let body: serde_json::Value =
        serde_json::from_slice(&body).map_err(actix_web::error::ErrorBadRequest)?;

    let Some(trigger_settings) = manager.settings.triggers.get(&trigger_name) else {
        return Ok(HttpResponse::NotFound().body("Trigger not found"));
    };

    match trigger_settings {
        Trigger::Manual(_) | Trigger::Notify(_) => {
            Ok(HttpResponse::BadRequest().body("Invalid request"))
        }
        _ => {
            let rewrite = trigger_settings.get_rewrite();
            let (event_name, paths) = match trigger_settings.paths(body) {
                Ok(v) => v,
                Err(e) => {
                    error!("failed to decode request: {e}");
                    return Ok(HttpResponse::InternalServerError().body("Unable to parse request"));
                }
            };
            let timer = trigger_settings.get_timer(Some(event_name));

            let mut scan_events = vec![];
            let mut queued_paths = vec![];

            let mut excluded_paths: Vec<String> = vec![];

            for ScanPath { path, must_exist } in &paths {
                let mut path = path.clone();

                if let Some(rewrite) = &rewrite {
                    path = rewrite.rewrite_path(path);
                }

                if !trigger_settings.should_process_path(&path) {
                    tracing::trace!("trigger '{trigger_name}' filtered path '{path}'");
                    excluded_paths.push(path);
                    continue;
                }

                let new_scan_event = NewScanEvent {
                    event_source: trigger_name.clone(),
                    file_path: path.clone(),
                    found_status: if *must_exist {
                        FoundStatus::NotFound
                    } else {
                        FoundStatus::Found
                    },
                    can_process: chrono::Utc::now().naive_utc()
                        + chrono::Duration::seconds(
                            timer
                                .wait
                                .unwrap_or(manager.settings.opts.default_timer_wait)
                                as i64,
                        ),
                    ..Default::default()
                };

                match manager.add_event(&new_scan_event).await {
                    Ok(scan_event) => {
                        queued_paths.push(path.clone());
                        scan_events.push(scan_event);
                    }
                    Err(e) => error!("failed to add event for '{}': {e}", path),
                }
            }

            if scan_events.len() + excluded_paths.len() != paths.len() {
                return Ok(HttpResponse::InternalServerError().body("failed to add all events"));
            }

            if !queued_paths.is_empty() {
                manager
                    .webhooks
                    .add_event(EventType::New, Some(trigger_name.clone()), &queued_paths)
                    .await;
            }

            debug_span!("", trigger = &*trigger_name).in_scope(|| {
                info!("added {} file{}", scan_events.len(), sify(&scan_events));
            });

            Ok(HttpResponse::Ok().json(scan_events))
        }
    }
}

async fn trigger_get_inner(
    query: TriggerQueryParams,
    trigger_name: &str,
    manager: &Data<PulseManager>,
) -> Result<HttpResponse> {
    let Some(trigger_settings) = manager.settings.triggers.get(trigger_name) else {
        return Ok(HttpResponse::NotFound().body("Trigger not found"));
    };

    let (mut path, hash, kind) = match (trigger_settings, query) {
        (
            Trigger::Manual(_) | Trigger::Bazarr(_) | Trigger::Tdarr(_),
            TriggerQueryParams::Manual(query),
        ) => (query.path, query.hash, "file"),
        (Trigger::Autoscan(_) | Trigger::Tdarr(_), TriggerQueryParams::Autoscan(query)) => {
            (query.dir, None, "directory")
        }
        (Trigger::Manual(_) | Trigger::Bazarr(_) | Trigger::Autoscan(_), _) => {
            return Ok(HttpResponse::BadRequest().body("Invalid query parameters"));
        }
        _ => return Ok(HttpResponse::Ok().body("Not implemented")),
    };

    if let Some(rewrite) = trigger_settings.get_rewrite() {
        path = rewrite.rewrite_path(path);
    }

    if !trigger_settings.should_process_path(&path) {
        tracing::trace!("trigger '{trigger_name}' filtered path '{path}'");
        return Ok(HttpResponse::NoContent().finish());
    }

    let new_scan_event = NewScanEvent {
        event_source: trigger_name.to_owned(),
        file_path: path.clone(),
        file_hash: hash,
        can_process: chrono::Utc::now().naive_utc()
            + chrono::Duration::seconds(
                trigger_settings
                    .get_timer(None)
                    .wait
                    .unwrap_or(manager.settings.opts.default_timer_wait) as i64,
            ),
        ..Default::default()
    };

    let scan_event = match manager.add_event(&new_scan_event).await {
        Ok(ev) => ev,
        Err(e) => {
            return Ok(HttpResponse::InternalServerError().body(e.to_string()));
        }
    };

    manager
        .webhooks
        .add_event(
            EventType::New,
            Some(trigger_name.to_owned()),
            std::slice::from_ref(&path),
        )
        .await;

    debug_span!("", trigger = trigger_name).in_scope(|| {
        info!("added 1 {kind}");
        debug!("added {kind} '{path}'");
    });

    Ok(HttpResponse::Ok().json(scan_event))
}

#[get("/triggers/{trigger}")]
pub async fn trigger_get(
    query: Query<TriggerQueryParams>,
    trigger: Path<String>,
    manager: Data<PulseManager>,
    _auth: AuthenticatedUser,
) -> Result<HttpResponse> {
    let trigger_name = trigger.into_inner();
    trigger_get_inner(query.into_inner(), &trigger_name, &manager).await
}
