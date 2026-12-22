use actix_web::{
    error::ErrorInternalServerError,
    get, post,
    web::{Data, Path, Query},
    HttpRequest, Result,
};
use autopulse_database::models::ProcessStatus;
use autopulse_service::{event_sort::EventSort, manager::PulseManager};
use maud::{html, Html};
use serde::{de::IntoDeserializer, Deserialize, Deserializer};

use crate::ui::{
    auth::{ctx, SessionUser},
    csrf::{self, CsrfToken},
    events_view, layout,
};

const PAGE_SIZE: u8 = 25;

#[derive(Deserialize)]
pub struct EventsQuery {
    #[serde(default, deserialize_with = "status_filter")]
    pub status: Option<ProcessStatus>,
    pub search: Option<String>,
    #[serde(default = "default_page")]
    pub page: u64,
}
fn default_page() -> u64 {
    1
}

/// Reads the status filter, which the page's hidden input sends empty when there is none.
pub fn status_filter<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ProcessStatus>, D::Error> {
    let text = String::deserialize(deserializer)?;

    if text.is_empty() {
        return Ok(None);
    }

    ProcessStatus::deserialize(text.into_deserializer()).map(Some)
}

/// `outerHTML` swap target for filter and search. Search input is
/// `hx-preserve`d so focus survives swaps.
async fn events_section(manager: &PulseManager, q: &EventsQuery) -> Result<Html> {
    let status = q.status;
    let search = q.search.as_deref().filter(|s| !s.is_empty());
    // Normalize once so the rows fragment and the load-more URL agree on
    // which page rendered (otherwise ?page=0 duplicates the first page).
    let page = q.page.max(1);

    let events = manager
        .get_events(
            PAGE_SIZE,
            page,
            EventSort::default(),
            status,
            search.map(String::from),
        )
        .await
        .map_err(ErrorInternalServerError)?;
    let total = manager
        .count_events(status, search.map(String::from))
        .await
        .map_err(ErrorInternalServerError)?;

    let base = manager.settings.app.base_path.as_str();
    let stats = manager
        .get_stats()
        .await
        .map_err(ErrorInternalServerError)?;

    let filter_qs = filter_query(status, search);

    Ok(html! {
        // One EventSource per tab; the stream URL carries the active filter
        // so the server only emits rows that belong in this view.
        section.events #events-section
            hx-ext="sse"
            sse-connect={ (base) "/ui/events/stream" (filter_qs) }
        {
            // Status carrier for search's `hx-include` (composes status + search).
            input #events-status type="hidden" name="status"
                value=(status.map_or("", ProcessStatus::as_str));

            header.page-head {
                h1.page-title { "Scan events" }
                span.page-meta {
                    (status.map_or("all", ProcessStatus::as_str)) " · "
                    span data-num=(total) { (total) }
                }
            }

            (stats_cards(base, &stats, status, search))

            // hx-preserve keeps focus/value across the section's outerHTML swaps.
            // The trigger filter skips 1-2 char inputs (cheap LIKE-scan suppression)
            // while still firing on empty to clear the filter.
            .events__search {
                input #events-search .search__input
                    hx-preserve
                    type="search"
                    name="search"
                    placeholder="Search file paths\u{2026}"
                    value=(search.unwrap_or(""))
                    hx-get={ (base) "/ui/events" }
                    hx-trigger="input changed delay:500ms[this.value.length===0||this.value.length>=3], search"
                    hx-target="#events-section"
                    hx-swap="outerHTML"
                    hx-replace-url="true"
                    hx-include="#events-status"
                    autocomplete="off"
                ;
            }

            // Resync handler split off tbody so its innerHTML swap doesn't
            // collide with tbody's afterbegin sse-swap (which would prepend
            // a duplicate copy of every row on every reconnect).
            div #events-resync
                hx-trigger="sse:resync"
                hx-get={ (base) "/ui/events/rows" (filter_qs) }
                hx-target="#events-body"
                hx-swap="innerHTML"
                hidden {}

            .events__table-wrap {
              .events__table-scroll {
                table.events__table {
                    thead { tr {
                        th { "When" } th { "Source" } th { "Path" }
                        th { "Status" } th { "Failure" } th {}
                    } }
                    tbody #events-body
                        sse-swap="event-row"
                        hx-swap="afterbegin"
                    {
                        (events_view::rows_page(base, &events, status, search, page, PAGE_SIZE))
                    }
                }
              }
            }
        }
    })
}

fn filter_query(status: Option<ProcessStatus>, search: Option<&str>) -> String {
    use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
    let status = status.map(ProcessStatus::as_str);
    let search = search
        .filter(|s| !s.is_empty())
        .map(|s| utf8_percent_encode(s, NON_ALPHANUMERIC));
    match (status, search) {
        (Some(v), Some(q)) => format!("?status={v}&search={q}"),
        (Some(v), None) => format!("?status={v}"),
        (None, Some(q)) => format!("?search={q}"),
        (None, None) => String::new(),
    }
}

fn stats_cards(
    base: &str,
    stats: &autopulse_service::manager::Stats,
    status: Option<ProcessStatus>,
    search: Option<&str>,
) -> Html {
    let cards: [(_, i64, _, icondata::Icon, Option<ProcessStatus>); 5] = [
        (
            "Pending",
            stats.pending,
            "Waiting in queue",
            icondata::LuLayers,
            Some(ProcessStatus::Pending),
        ),
        (
            "Retrying",
            stats.retrying,
            "Failed 1/+ processors",
            icondata::LuRefreshCw,
            Some(ProcessStatus::Retry),
        ),
        (
            "Processed",
            stats.processed,
            "Sent to processors",
            icondata::LuPackageCheck,
            Some(ProcessStatus::Complete),
        ),
        (
            "Failed",
            stats.failed,
            "Failed to process",
            icondata::LuCircleAlert,
            Some(ProcessStatus::Failed),
        ),
        (
            "Total",
            stats.total,
            "Total scan events",
            icondata::LuCopy,
            None,
        ),
    ];

    html! {
        .stats
            hx-trigger="sse:event-row throttle:5s"
            // Carry the filter so the refresh preserves `.is-active` (counts are global).
            hx-get={ (base) "/ui/events/stats" (filter_query(status, search)) }
            hx-swap="outerHTML"
        {
            @for (label, value, sub, ico, filter) in cards {
                a.stat
                    .is-active[status == filter]
                    hx-get={ (base) "/ui/events" (filter_query(filter, search)) }
                    hx-target="#events-section"
                    hx-swap="outerHTML"
                    hx-push-url="true"
                    href={ (base) "/ui/events" (filter_query(filter, search)) }
                {
                    .stat__body {
                        span.stat__label { (label) }
                        span.stat__value data-num=(value) { (value) }
                        span.stat__sub { (sub) }
                    }
                    span.stat__icon { (layout::icon(ico, 22)) }
                }
            }
        }
    }
}

#[get("/ui/events")]
pub async fn events_page(
    manager: Data<PulseManager>,
    q: Query<EventsQuery>,
    _user: SessionUser,
    csrf: CsrfToken,
    req: HttpRequest,
) -> Result<Html> {
    let section = events_section(&manager, &q).await?;
    if req.headers().contains_key("HX-Request") {
        Ok(section)
    } else {
        let ctx = ctx(&manager, &csrf.0);
        Ok(layout::page(&ctx, "events", "events", section))
    }
}

/// HTMX fragment: just the stat cards, for live SSE refresh.
#[get("/ui/events/stats")]
pub async fn events_stats(
    manager: Data<PulseManager>,
    q: Query<EventsQuery>,
    _user: SessionUser,
) -> Result<Html> {
    let status = q.status;
    let search = q.search.as_deref().filter(|s| !s.is_empty());
    let base = manager.settings.app.base_path.as_str();
    let stats = manager
        .get_stats()
        .await
        .map_err(ErrorInternalServerError)?;
    Ok(stats_cards(base, &stats, status, search))
}

/// HTMX rows fragment for infinite-scroll appends and SSE resync.
/// Direct browser hits fall back to the full events page.
#[get("/ui/events/rows")]
pub async fn events_rows(
    manager: Data<PulseManager>,
    q: Query<EventsQuery>,
    _user: SessionUser,
    csrf: CsrfToken,
    req: HttpRequest,
) -> Result<Html> {
    if !req.headers().contains_key("HX-Request") {
        let ctx = ctx(&manager, &csrf.0);
        return Ok(layout::page(
            &ctx,
            "events",
            "events",
            events_section(&manager, &q).await?,
        ));
    }
    let status = q.status;
    let search = q.search.as_deref().filter(|s| !s.is_empty());
    let page = q.page.max(1);
    let events = manager
        .get_events(
            PAGE_SIZE,
            page,
            EventSort::default(),
            status,
            search.map(String::from),
        )
        .await
        .map_err(ErrorInternalServerError)?;
    let base = manager.settings.app.base_path.as_str();
    Ok(events_view::rows_page(
        base, &events, status, search, page, PAGE_SIZE,
    ))
}

#[post("/ui/events/{id}/retry")]
pub async fn event_retry(
    manager: Data<PulseManager>,
    id: Path<String>,
    _user: SessionUser,
    csrf: CsrfToken,
    req: HttpRequest,
) -> Result<Html> {
    csrf::require_header(&req, &csrf)?;
    let ev = manager
        .reschedule_event(&id)
        .await
        .map_err(ErrorInternalServerError)?;
    let base = manager.settings.app.base_path.as_str();
    Ok(events_view::event_row(base, &ev))
}
