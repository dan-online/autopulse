use crate::routes::{index::hello, list::list, stats::stats, status::status};
use actix_web::{
    http::StatusCode,
    test::{self, TestRequest},
    web::Data,
    App,
};
use actix_web_httpauth::extractors::basic;
use autopulse_database::conn::{get_conn, get_pool};
use autopulse_database::models::NewScanEvent;
use autopulse_service::{
    manager::PulseManager,
    settings::{auth::Auth, Settings},
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn test_manager() -> PulseManager {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after unix epoch")
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let database_url =
        format!("sqlite:///tmp/autopulse-server-public-endpoints-{pid}-{unique_id}-{seq}.db");

    let mut settings = Settings::default();
    settings.app.database_url = database_url.clone();

    let pool = get_pool(&database_url).expect("test database pool should initialize");
    get_conn(&pool)
        .expect("test database connection should initialize")
        .migrate()
        .expect("test database migrations should apply");

    PulseManager::new(settings, pool)
}

fn test_auth_header() -> String {
    Settings::default().auth.to_auth_encoded()
}

async fn insert_test_event(manager: &PulseManager) -> String {
    manager
        .add_event(&NewScanEvent::default())
        .await
        .expect("test scan event should insert")
        .id
}

#[actix_web::test]
async fn root_endpoint_is_public() {
    let manager = test_manager();
    let app = test::init_service(
        App::new()
            .service(hello)
            .app_data(basic::Config::default().realm("Restricted area"))
            .app_data(Data::new(manager)),
    )
    .await;

    let response = test::call_service(&app, TestRequest::get().uri("/").to_request()).await;

    assert_eq!(response.status(), StatusCode::OK);
}

#[actix_web::test]
async fn stats_endpoint_is_public() {
    let manager = test_manager();
    let app = test::init_service(
        App::new()
            .service(stats)
            .app_data(basic::Config::default().realm("Restricted area"))
            .app_data(Data::new(manager)),
    )
    .await;

    let response = test::call_service(&app, TestRequest::get().uri("/stats").to_request()).await;

    assert_eq!(response.status(), StatusCode::OK);
}

#[actix_web::test]
async fn list_rejects_an_unknown_sort_field_or_status() {
    let manager = test_manager();
    let app = test::init_service(
        App::new()
            .service(list)
            .app_data(basic::Config::default().realm("Restricted area"))
            .app_data(Data::new(manager)),
    )
    .await;

    for (uri, expected) in [
        ("/list?sort=-file_path", StatusCode::OK),
        ("/list?sort=colour", StatusCode::BAD_REQUEST),
        ("/list?status=retry", StatusCode::OK),
        ("/list?status=lost", StatusCode::BAD_REQUEST),
    ] {
        let request = TestRequest::get()
            .uri(uri)
            .insert_header(("Authorization", test_auth_header()))
            .to_request();
        let response = test::call_service(&app, request).await;
        assert_eq!(response.status(), expected, "{uri}");
    }
}

#[actix_web::test]
async fn status_endpoint_still_requires_auth() {
    let manager = test_manager();
    let app = test::init_service(
        App::new()
            .service(status)
            .app_data(basic::Config::default().realm("Restricted area"))
            .app_data(Data::new(manager)),
    )
    .await;

    let response =
        test::call_service(&app, TestRequest::get().uri("/status/test-id").to_request()).await;

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[actix_web::test]
async fn status_endpoint_accepts_valid_basic_auth() {
    let manager = test_manager();
    let event_id = insert_test_event(&manager).await;
    let app = test::init_service(
        App::new()
            .service(status)
            .app_data(basic::Config::default().realm("Restricted area"))
            .app_data(Data::new(manager)),
    )
    .await;

    let response = test::call_service(
        &app,
        TestRequest::get()
            .uri(&format!("/status/{event_id}"))
            .insert_header(("Authorization", test_auth_header()))
            .to_request(),
    )
    .await;

    assert_eq!(response.status(), StatusCode::OK);
}

#[actix_web::test]
async fn status_endpoint_checks_the_password_only_when_auth_is_enabled() {
    let wrong_password = Auth {
        password: "wrong".to_string(),
        ..Auth::default()
    }
    .to_auth_encoded();

    for (enabled, expected) in [(true, StatusCode::UNAUTHORIZED), (false, StatusCode::OK)] {
        let mut manager = test_manager();
        let mut settings = Settings::default();
        settings.auth.enabled = enabled;
        manager.settings = Arc::new(settings);
        let event_id = insert_test_event(&manager).await;
        let app = test::init_service(
            App::new()
                .service(status)
                .app_data(basic::Config::default().realm("Restricted area"))
                .app_data(Data::new(manager)),
        )
        .await;

        let request = TestRequest::get()
            .uri(&format!("/status/{event_id}"))
            .insert_header(("Authorization", wrong_password.as_str()))
            .to_request();
        let response = test::call_service(&app, request).await;

        assert_eq!(response.status(), expected, "auth enabled: {enabled}");
    }
}
