use crate::settings::targets::{radarr::Radarr, TargetProcess};
use autopulse_database::models::{FoundStatus, ProcessStatus, ScanEvent};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn event(id: &str, path: &str) -> ScanEvent {
    let now = chrono::Utc::now().naive_utc();
    ScanEvent {
        id: id.to_string(),
        event_source: "radarr".to_string(),
        event_timestamp: now,
        file_path: path.to_string(),
        file_hash: None,
        process_status: ProcessStatus::Pending.into(),
        found_status: FoundStatus::Found.into(),
        failed_times: 0,
        next_retry_at: None,
        targets_hit: String::new(),
        found_at: Some(now),
        processed_at: None,
        created_at: now,
        updated_at: now,
        can_process: now,
    }
}

/// Runs the target against a Radarr that knows one movie, `/movies/Alien` (id 24).
/// Returns the succeeded event ids and the request lines Radarr received.
async fn process(events: &[&ScanEvent]) -> (Vec<String>, Vec<String>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (request_tx, mut request_rx) = tokio::sync::mpsc::unbounded_channel();
    let server = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = [0; 4096];
            let count = stream.read(&mut buffer).await.unwrap();
            let request = String::from_utf8_lossy(&buffer[..count]).into_owned();
            request_tx
                .send(request.lines().next().unwrap().to_string())
                .unwrap();
            let body = json!([{ "id": 24, "path": "/movies/Alien" }]).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        }
    });

    let radarr: Radarr = serde_json::from_value(json!({ "url": url, "token": "t" })).unwrap();
    let succeeded = radarr.process(events).await.unwrap();
    server.abort();

    let mut requests = Vec::new();
    while let Ok(request) = request_rx.try_recv() {
        requests.push(request);
    }
    (succeeded, requests)
}

#[tokio::test]
async fn sends_no_refresh_when_no_movie_matches() {
    let unknown = event("unknown", "/movies/Aliens/Aliens.mkv");
    let (succeeded, requests) = process(&[&unknown]).await;

    assert!(succeeded.is_empty());
    assert_eq!(requests, ["GET /api/v3/movie HTTP/1.1"]);
}

#[tokio::test]
async fn only_events_with_a_movie_succeed() {
    let known = event("known", "/movies/Alien/Alien.mkv");
    let unknown = event("unknown", "/movies/Aliens/Aliens.mkv");
    let (succeeded, requests) = process(&[&known, &unknown]).await;

    assert_eq!(succeeded, ["known"]);
    assert_eq!(
        requests,
        [
            "GET /api/v3/movie HTTP/1.1",
            "POST /api/v3/command HTTP/1.1"
        ]
    );
}
