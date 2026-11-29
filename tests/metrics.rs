//! `GET /metrics`: Prometheus text format, password check, counters.
#![cfg(unix)]

mod common;

use common::{
    fake_ytdlp::{FakeYtDlp, TWO_CANDIDATES},
    TestNode, PASSWORD,
};
use reqwest::StatusCode;

/// Value of the sample line starting with `series` (name plus labels).
fn value(body: &str, series: &str) -> f64 {
    body.lines()
        .find_map(|l| l.strip_prefix(series)?.strip_prefix(' '))
        .unwrap_or_else(|| panic!("{series} missing:\n{body}"))
        .parse()
        .unwrap()
}

#[tokio::test]
async fn metrics_are_off_by_default() {
    let node = TestNode::start(|_| {}).await;
    let response = node.get("/metrics").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn metrics_count_loads_and_ytdlp_runs() {
    let dir = tempfile::tempdir().unwrap();
    let ytdlp = FakeYtDlp::install(dir.path(), TWO_CANDIDATES, 1.0);
    let path = ytdlp.path.clone();
    let node = TestNode::start(move |c| {
        c.sources.ytdlp.path = path;
        c.metrics.enabled = true;
    })
    .await;
    let url = node.url("/metrics");
    let plain = reqwest::Client::builder().no_proxy().build().unwrap();

    let anonymous = plain.get(&url).send().await.unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let wrong = plain.get(&url).bearer_auth("nope").send().await.unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    for _ in 0..2 {
        let response = node
            .get("/v4/loadtracks")
            .query(&[("identifier", "ytsearch:metrics song")])
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
    }

    // Prometheus style (`Bearer <password>`) and Lavalink style (raw password) both work.
    let response = plain.get(&url).bearer_auth(PASSWORD).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.headers()["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/plain; version=0.0.4"));
    let body = response.text().await.unwrap();
    assert!(body.contains("# TYPE rustlink_loadtracks_total counter"), "{body}");
    assert!(value(&body, "rustlink_loadtracks_total{result=\"search\"}") >= 2.0);
    assert!(value(&body, "rustlink_load_cache_hits_total") >= 1.0);
    assert!(value(&body, "rustlink_ytdlp_runs_total{kind=\"metadata\"}") >= 1.0);
    assert_eq!(value(&body, "rustlink_players"), 0.0);
    assert_eq!(value(&body, "rustlink_cache_enabled"), 1.0);
    assert!(body.contains(&format!("rustlink_info{{version=\"{}\"}} 1", env!("CARGO_PKG_VERSION"))));

    let raw = node.get("/metrics").send().await.unwrap();
    assert_eq!(raw.status(), StatusCode::OK);
}
