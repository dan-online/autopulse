use crate::settings::targets::{plex::Plex, TargetProcess};
use autopulse_database::models::{FoundStatus, ProcessStatus, ScanEvent};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const LIBRARIES: &str = "GET /plex/library/sections";
const SCAN: &str = "GET /plex/library/sections/1/refresh?path=%2Fmedia%2FShow";
const TRASH_LIST: &str =
    "GET /plex/library/sections/1/all?type=4&trash=1&X-Plex-Container-Start=0&X-Plex-Container-Size=101";
const TRASH: &str = "PUT /plex/library/sections/1/emptyTrash";

fn libraries() -> Value {
    json!({"MediaContainer": {"Directory": [
        {"title": "TV", "key": "1", "type": "show", "Location": [{"path": "/media"}]},
        {"title": "Movies", "key": "2", "type": "movie", "Location": [{"path": "/other"}]}
    ]}})
}

fn trash(size: usize) -> Value {
    json!({"MediaContainer": {"size": size}})
}

fn trash_on() -> Value {
    json!({"empty_trash": true})
}

fn event(id: &str) -> ScanEvent {
    let now = chrono::Utc::now().naive_utc();
    ScanEvent {
        id: id.to_string(),
        event_source: "sonarr".to_string(),
        event_timestamp: now,
        file_path: format!("/downloads/Show/{id}.mkv"),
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

async fn process(
    options: Value,
    events: &[&ScanEvent],
    responses: Vec<(&'static str, u16, Value)>,
) -> Vec<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/plex/", listener.local_addr().unwrap());
    let expected = responses
        .iter()
        .map(|(r, _, _)| r.to_string())
        .collect::<Vec<_>>();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let received = Arc::clone(&requests);
    let server = tokio::spawn(async move {
        // Keep answering after the scripted responses, so unexpected requests are recorded.
        let unexpected = std::iter::repeat(("", 500, json!({})));
        for (_, status, body) in responses.into_iter().chain(unexpected) {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buffer = Vec::new();
            loop {
                let mut chunk = [0; 1024];
                let count = stream.read(&mut chunk).await.unwrap();
                assert_ne!(count, 0);
                buffer.extend_from_slice(&chunk[..count]);
                if buffer.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let request = String::from_utf8(buffer).unwrap();
            assert!(request
                .to_ascii_lowercase()
                .contains("x-plex-token: test-token\r\n"));
            assert!(request.to_ascii_lowercase().contains("x-test: custom\r\n"));
            received.lock().unwrap().push(
                request
                    .lines()
                    .next()
                    .unwrap()
                    .strip_suffix(" HTTP/1.1")
                    .unwrap()
                    .to_string(),
            );
            let body = body.to_string();
            stream.write_all(format!(
                "HTTP/1.1 {status} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ).as_bytes()).await.unwrap();
        }
    });

    let mut config = json!({
        "url": url, "token": "test-token",
        "rewrite": {"from": "/downloads", "to": "/media"},
        "request": {"timeout": 1, "headers": {"X-Test": "custom"}}
    });
    config
        .as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    let plex: Plex = serde_json::from_value(config).unwrap();
    let result = plex.process(events).await.unwrap();
    server.abort();
    let requests = requests.lock().unwrap();
    assert_eq!(*requests, expected);
    result
}

#[tokio::test]
async fn empty_trash_is_opt_in() {
    for options in [json!({}), json!({"empty_trash": false})] {
        let ev = event("one");
        assert_eq!(
            process(
                options,
                &[&ev],
                vec![(LIBRARIES, 200, libraries()), (SCAN, 200, json!({}))]
            )
            .await,
            vec!["one"]
        );
    }
}

#[tokio::test]
async fn failed_folder_scan_is_sent_once_and_fails_every_file_in_it() {
    let first = event("one");
    let second = event("two");
    assert!(process(
        json!({}),
        &[&first, &second],
        vec![(LIBRARIES, 200, libraries()), (SCAN, 500, json!({}))]
    )
    .await
    .is_empty());
}

#[tokio::test]
async fn empties_only_scanned_library_once_after_batch_finishes_scanning() {
    let first = event("one");
    let second = event("two");
    let mut result = process(
        trash_on(),
        &[&first, &second],
        vec![
            (LIBRARIES, 200, libraries()),
            (SCAN, 200, json!({})),
            (TRASH_LIST, 200, trash(2)),
            (TRASH, 200, json!({})),
        ],
    )
    .await;
    result.sort();
    assert_eq!(result, vec!["one", "two"]);
}

#[tokio::test]
async fn waits_for_deleted_file_to_reach_trash() {
    let ev = event("one");
    assert_eq!(
        process(
            trash_on(),
            &[&ev],
            vec![
                (LIBRARIES, 200, libraries()),
                (SCAN, 200, json!({})),
                (TRASH_LIST, 200, trash(0)),
                (TRASH_LIST, 200, trash(1)),
                (TRASH, 200, json!({})),
            ]
        )
        .await,
        vec!["one"]
    );
}

#[tokio::test]
async fn empty_trash_skips_cleanup_without_retrying() {
    let ev = event("one");
    let mut responses = vec![(LIBRARIES, 200, libraries()), (SCAN, 200, json!({}))];
    responses.extend((0..5).map(|_| (TRASH_LIST, 200, trash(0))));

    assert_eq!(process(trash_on(), &[&ev], responses).await, vec!["one"]);
}

#[tokio::test]
async fn empties_trash_only_up_to_max_items() {
    const SMALL_LIST: &str =
        "GET /plex/library/sections/1/all?type=4&trash=1&X-Plex-Container-Start=0&X-Plex-Container-Size=3";
    let options = json!({"empty_trash": true, "empty_trash_max_items": 2});
    let ev = event("one");

    assert_eq!(
        process(
            options.clone(),
            &[&ev],
            vec![
                (LIBRARIES, 200, libraries()),
                (SCAN, 200, json!({})),
                (SMALL_LIST, 200, trash(2)),
                (TRASH, 200, json!({})),
            ]
        )
        .await,
        vec!["one"]
    );
    assert_eq!(
        process(
            options,
            &[&ev],
            vec![
                (LIBRARIES, 200, libraries()),
                (SCAN, 200, json!({})),
                (
                    SMALL_LIST,
                    200,
                    json!({"MediaContainer": {"size": 3, "totalSize": 40}})
                ),
            ]
        )
        .await,
        vec!["one"]
    );
}

#[tokio::test]
async fn cleanup_failure_leaves_all_affected_events_retryable() {
    let first = event("one");
    let second = event("two");
    assert!(process(
        trash_on(),
        &[&first, &second],
        vec![
            (LIBRARIES, 200, libraries()),
            (SCAN, 200, json!({})),
            (TRASH_LIST, 200, trash(1)),
            (TRASH, 500, json!({})),
        ]
    )
    .await
    .is_empty());
}

#[tokio::test]
async fn unreadable_trash_prevents_cleanup_and_success() {
    for (status, body) in [
        (500, json!({})),
        (200, json!({})),
        (200, json!({"MediaContainer": {}})),
    ] {
        let ev = event("one");
        assert!(process(
            trash_on(),
            &[&ev],
            vec![
                (LIBRARIES, 200, libraries()),
                (SCAN, 200, json!({})),
                (TRASH_LIST, status, body),
            ]
        )
        .await
        .is_empty());
    }
}

#[tokio::test]
async fn unsupported_library_type_skips_cleanup_without_retrying() {
    let mut photos = libraries();
    photos["MediaContainer"]["Directory"][0]["type"] = json!("photo");
    let ev = event("one");
    assert_eq!(
        process(
            trash_on(),
            &[&ev],
            vec![(LIBRARIES, 200, photos), (SCAN, 200, json!({}))]
        )
        .await,
        vec!["one"]
    );
}

#[tokio::test]
async fn failed_scan_prevents_library_cleanup() {
    let ev = event("one");
    assert!(process(
        trash_on(),
        &[&ev],
        vec![(LIBRARIES, 200, libraries()), (SCAN, 500, json!({}))]
    )
    .await
    .is_empty());
}

#[tokio::test]
async fn partially_failed_batch_does_not_empty_library_trash() {
    let first = event("one");
    let mut second = event("two");
    second.file_path = "/downloads/Other/two.mkv".into();
    assert!(process(
        trash_on(),
        &[&first, &second],
        vec![
            (LIBRARIES, 200, libraries()),
            (SCAN, 200, json!({})),
            (
                "GET /plex/library/sections/1/refresh?path=%2Fmedia%2FOther",
                500,
                json!({}),
            ),
        ]
    )
    .await
    .is_empty());
}

#[tokio::test]
async fn scan_failure_only_blocks_cleanup_for_its_own_library() {
    let first = event("one");
    let mut second = event("two");
    second.file_path = "/other/Movie/two.mkv".into();
    assert_eq!(
        process(
            trash_on(),
            &[&first, &second],
            vec![
                (LIBRARIES, 200, libraries()),
                (SCAN, 500, json!({})),
                (
                    "GET /plex/library/sections/2/refresh?path=%2Fother%2FMovie",
                    200,
                    json!({})
                ),
                (
                    "GET /plex/library/sections/2/all?type=1&trash=1&X-Plex-Container-Start=0&X-Plex-Container-Size=101",
                    200,
                    trash(1)
                ),
                ("PUT /plex/library/sections/2/emptyTrash", 200, json!({})),
            ]
        )
        .await,
        vec!["two"]
    );
}

/// Processes a deletion in `Show/Season 1` with `remaining` left on disk, expecting one scan.
async fn assert_deleted_season_scans(remaining: &[&str], scan: &'static str) {
    let root = tempfile::tempdir().unwrap();
    for directory in remaining {
        std::fs::create_dir_all(root.path().join(directory)).unwrap();
    }
    let mut ev = event("one");
    ev.file_path = format!("{}/Show/Season 1/one.mkv", root.path().display());

    assert_eq!(
        process(
            json!({"rewrite": {"from": root.path(), "to": "/media"}}),
            &[&ev],
            vec![(LIBRARIES, 200, libraries()), (scan, 200, json!({}))]
        )
        .await,
        vec!["one"]
    );
}

#[tokio::test]
async fn scans_the_show_when_its_last_season_is_deleted() {
    assert_deleted_season_scans(&["Show"], SCAN).await;
    assert_deleted_season_scans(&["Other Show"], SCAN).await;
}

#[tokio::test]
async fn scans_the_season_when_plex_can_notice_the_deletion_there() {
    const SEASON_SCAN: &str =
        "GET /plex/library/sections/1/refresh?path=%2Fmedia%2FShow%2FSeason+1";

    assert_deleted_season_scans(&["Show/Season 1"], SEASON_SCAN).await;
    assert_deleted_season_scans(&["Show/Season 2"], SEASON_SCAN).await;
    // An empty library folder means its storage may be unmounted.
    assert_deleted_season_scans(&[], SEASON_SCAN).await;
}

#[tokio::test]
async fn unmatched_path_does_not_empty_trash() {
    let mut ev = event("one");
    ev.file_path = "/unmatched/one.mkv".into();
    assert!(
        process(trash_on(), &[&ev], vec![(LIBRARIES, 200, libraries())])
            .await
            .is_empty()
    );
}
