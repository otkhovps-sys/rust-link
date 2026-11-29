//! Prometheus text exposition for `GET /metrics` (`metrics.enabled`).
//!
//! Counters are process-wide atomics bumped where the work happens; gauges (players,
//! memory, cache size, ...) are read when the endpoint is scraped.

use std::{
    fmt::Write as _,
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{api::models::LoadResult, cache::CacheOutcome, node::NodeContext};

macro_rules! counters {
    ($($name:ident),* $(,)?) => {
        pub struct Counters { $(pub $name: AtomicU64,)* }
        impl Counters {
            const fn new() -> Self { Self { $($name: AtomicU64::new(0),)* } }
        }
    };
}

counters!(
    loads_track,
    loads_playlist,
    loads_search,
    loads_empty,
    loads_error,
    load_cache_hits,
    source_hit,
    source_cold,
    source_miss,
    source_joined,
    source_bypass,
    ytdlp_metadata,
    ytdlp_download,
    ytdlp_failures,
    tracks_started,
    track_exceptions,
    track_stuck,
    frames_sent,
    frames_nulled,
);

pub static COUNTERS: Counters = Counters::new();

pub fn inc(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

pub fn add(counter: &AtomicU64, n: u64) {
    counter.fetch_add(n, Ordering::Relaxed);
}

pub fn record_load(result: &LoadResult) {
    let c = &COUNTERS;
    inc(match result {
        LoadResult::Track(_) => &c.loads_track,
        LoadResult::Playlist(_) => &c.loads_playlist,
        LoadResult::Search(_) => &c.loads_search,
        LoadResult::Empty(_) => &c.loads_empty,
        LoadResult::Error(_) => &c.loads_error,
    });
}

pub fn record_source(outcome: CacheOutcome) {
    let c = &COUNTERS;
    inc(match outcome {
        CacheOutcome::Hit => &c.source_hit,
        CacheOutcome::ColdStorage => &c.source_cold,
        CacheOutcome::Miss => &c.source_miss,
        CacheOutcome::Joined => &c.source_joined,
        CacheOutcome::Bypass => &c.source_bypass,
    });
}

fn get(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

struct Out(String);

impl Out {
    fn family(&mut self, name: &str, kind: &str, help: &str) {
        let _ = writeln!(self.0, "# HELP {name} {help}\n# TYPE {name} {kind}");
    }

    fn sample(&mut self, name: &str, labels: &str, value: impl std::fmt::Display) {
        if labels.is_empty() {
            let _ = writeln!(self.0, "{name} {value}");
        } else {
            let _ = writeln!(self.0, "{name}{{{labels}}} {value}");
        }
    }

    fn single(&mut self, name: &str, kind: &str, help: &str, value: impl std::fmt::Display) {
        self.family(name, kind, help);
        self.sample(name, "", value);
    }
}

/// Render every metric in the Prometheus text format (version 0.0.4).
pub async fn render(ctx: &NodeContext) -> String {
    let c = &COUNTERS;
    let mut out = Out(String::with_capacity(4096));

    out.family("rustlink_info", "gauge", "Build information.");
    out.sample(
        "rustlink_info",
        &format!("version=\"{}\"", env!("CARGO_PKG_VERSION")),
        1,
    );
    out.single(
        "rustlink_uptime_seconds",
        "gauge",
        "Seconds since the node started.",
        ctx.uptime_ms() / 1000,
    );

    let (players, playing) = ctx.sessions.player_counts();
    out.single("rustlink_players", "gauge", "Players on this node.", players);
    out.single(
        "rustlink_playing_players",
        "gauge",
        "Players currently playing a track.",
        playing,
    );

    let memory = ctx.system.memory();
    out.single(
        "rustlink_memory_rss_bytes",
        "gauge",
        "Resident memory of the node process.",
        memory.used,
    );
    let cpu = ctx.system.cpu();
    out.single(
        "rustlink_cpu_process_load",
        "gauge",
        "CPU share used by the node since the previous sample (0-1).",
        cpu.lavalink_load,
    );
    out.single(
        "rustlink_cpu_system_load",
        "gauge",
        "CPU share used by the whole system since the previous sample (0-1).",
        cpu.system_load,
    );

    out.family(
        "rustlink_loadtracks_total",
        "counter",
        "/v4/loadtracks answers by load type.",
    );
    for (label, counter) in [
        ("track", &c.loads_track),
        ("playlist", &c.loads_playlist),
        ("search", &c.loads_search),
        ("empty", &c.loads_empty),
        ("error", &c.loads_error),
    ] {
        out.sample(
            "rustlink_loadtracks_total",
            &format!("result=\"{label}\""),
            get(counter),
        );
    }
    out.single(
        "rustlink_load_cache_hits_total",
        "counter",
        "Load requests answered from the saved search and link results.",
        get(&c.load_cache_hits),
    );

    out.family(
        "rustlink_track_sources_total",
        "counter",
        "Where started tracks got their audio: hit (disk cache), cold (OneDrive), miss (downloaded into the cache), joined (download already running), direct (cache off, live or too long).",
    );
    for (label, counter) in [
        ("hit", &c.source_hit),
        ("cold", &c.source_cold),
        ("miss", &c.source_miss),
        ("joined", &c.source_joined),
        ("direct", &c.source_bypass),
    ] {
        out.sample(
            "rustlink_track_sources_total",
            &format!("outcome=\"{label}\""),
            get(counter),
        );
    }

    out.family("rustlink_ytdlp_runs_total", "counter", "yt-dlp processes started.");
    out.sample("rustlink_ytdlp_runs_total", "kind=\"metadata\"", get(&c.ytdlp_metadata));
    out.sample("rustlink_ytdlp_runs_total", "kind=\"download\"", get(&c.ytdlp_download));
    out.single(
        "rustlink_ytdlp_failures_total",
        "counter",
        "yt-dlp runs that could not start, timed out or returned an error.",
        get(&c.ytdlp_failures),
    );

    out.single(
        "rustlink_tracks_started_total",
        "counter",
        "TrackStartEvent sent.",
        get(&c.tracks_started),
    );
    out.single(
        "rustlink_track_exceptions_total",
        "counter",
        "TrackExceptionEvent sent.",
        get(&c.track_exceptions),
    );
    out.single(
        "rustlink_track_stuck_total",
        "counter",
        "TrackStuckEvent sent.",
        get(&c.track_stuck),
    );

    out.family(
        "rustlink_frames_total",
        "counter",
        "Audio frames sent to Discord, and frames that were not ready in time.",
    );
    out.sample("rustlink_frames_total", "kind=\"sent\"", get(&c.frames_sent));
    out.sample("rustlink_frames_total", "kind=\"nulled\"", get(&c.frames_nulled));

    out.single(
        "rustlink_cache_enabled",
        "gauge",
        "1 when played tracks are stored on disk (cache.enabled).",
        u8::from(ctx.cache.config().enabled),
    );
    if let Ok(summary) = ctx.cache.index().summary().await {
        out.single(
            "rustlink_cache_entries",
            "gauge",
            "Tracks in the cache index.",
            summary.entries,
        );
        out.single(
            "rustlink_cache_local_bytes",
            "gauge",
            "Bytes of cached audio on the local disk.",
            summary.local_bytes,
        );
        out.single(
            "rustlink_cache_pending_sync",
            "gauge",
            "Cached tracks waiting for the OneDrive backup.",
            summary.pending_sync,
        );
    }
    out.single(
        "rustlink_cache_max_bytes",
        "gauge",
        "cache.maxSize.",
        ctx.cache.config().max_size.as_u64(),
    );
    out.0
}
