//! YouTube / Facebook / TikTok: the video file(s) behind a page link.
//!
//! Same recipe as the Tarteel Video app's link import:
//! - YouTube: the InnerTube `player` API as the Android app (then iOS) — plain
//!   googlevideo URLs, no signature deciphering, no JS.
//! - Facebook / TikTok: fetch the page like a desktop browser and read the media
//!   URL out of its inline JSON (yt-dlp's route). TikTok's file needs the
//!   `tt_chain_token` cookie its page sets, plus a Referer.
//!
//! Anonymous on purpose: the user's own cookies are never sent, so only public
//! videos work. Every request stays on the site's own hosts.

use crate::error::DlmanError;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// TTL for resolved social video formats (YouTube googlevideo URLs live ~6 hours;
/// 15 minutes keeps click-to-download instant without serving stale links).
const RESOLVE_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const RESOLVE_CACHE_MAX: usize = 64;

struct CachedVideo {
    video: SocialVideo,
    fetched_at: Instant,
}

static RESOLVE_CACHE: OnceLock<tokio::sync::Mutex<HashMap<String, CachedVideo>>> = OnceLock::new();
static IN_FLIGHT: OnceLock<tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Notify>>>> = OnceLock::new();
static RESOURCE_DIR: OnceLock<PathBuf> = OnceLock::new();

fn resolve_cache() -> &'static tokio::sync::Mutex<HashMap<String, CachedVideo>> {
    RESOLVE_CACHE.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

fn in_flight() -> &'static tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Notify>>> {
    IN_FLIGHT.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()))
}

/// Register Tauri's `resource_dir()` once on startup so `find_tool` locates bundled
/// onedir tools (`resources/yt-dlp/...`) reliably on macOS, Windows, and Linux.
pub fn set_resource_dir(dir: PathBuf) {
    let _ = RESOURCE_DIR.set(dir);
}

/// Warm-start the bundled `yt-dlp` once in the background when DLMan opens so OS
/// security scanners (macOS Gatekeeper / Windows Defender) verify the onedir binary
/// ahead of time instead of blocking the user's first click.
pub async fn warm_up() {
    let Some(ytdlp) = find_tool("yt-dlp") else {
        return;
    };
    let mut cmd = tokio::process::Command::new(&ytdlp);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let start = Instant::now();
    match tokio::time::timeout(Duration::from_secs(20), cmd.status()).await {
        Ok(Ok(st)) if st.success() => {
            tracing::info!("[social] warmed up {:?} in {:.2}s", ytdlp, start.elapsed().as_secs_f64());
        }
        Ok(Ok(st)) => {
            tracing::warn!("[social] warm-up exited with {:?}", st.code());
        }
        Ok(Err(e)) => {
            tracing::warn!("[social] warm-up failed: {e}");
        }
        Err(_) => {
            tracing::warn!("[social] warm-up timed out");
        }
    }
}

fn cache_key(site: Site, url: &url::Url) -> String {
    if site == Site::YouTube {
        if let Some(id) = youtube_id(url) {
            return format!("yt:{id}");
        }
    }
    url.as_str().to_string()
}

/// One downloadable choice for a video.
#[derive(Debug, Clone, Serialize)]
pub struct SocialFormat {
    pub id: String,
    pub label: String,
    pub size: Option<u64>,
    /// True for the compact default list (best SDR stream per key tier + M4A audio);
    /// false for secondary choices (HDR, alt codecs, low-res, Opus) behind "More formats".
    pub primary: bool,
    /// True when this SDR video stream is not H.264 (e.g. VP9 WebM or SDR AV1 MP4), so the
    /// extension can offer a one-click Premiere-ready H.264 MP4 conversion.
    pub can_convert_mp4: bool,
    /// Button text for the inline conversion action ("→ MP4" for WebM/MKV, "→ H.264" for AV1 MP4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub convert_label: Option<String>,
    #[serde(skip)]
    pub video_url: String,
    /// Separate audio track to merge with `video_url` (YouTube adaptive streams).
    #[serde(skip)]
    pub audio_url: Option<String>,
    /// Extension of the separate audio track ("m4a" / "webm") when `audio_url` is set.
    #[serde(skip)]
    pub audio_ext: Option<String>,
    /// Optional AAC (`audio/mp4`) stream used when converting non-MP4 formats to H.264 MP4
    /// so audio can be stream-copied losslessly (`-c:a copy`).
    #[serde(skip)]
    pub aac_audio_url: Option<String>,
    /// Extension of the finished file ("mp4" / "webm" / "mkv" / "m4a").
    #[serde(skip)]
    pub ext: String,
    /// `video_url` is a video: keep only its sound (ffmpeg `-vn -c:a copy`) — the
    /// audio-only choice where the site has no separate audio file.
    #[serde(skip)]
    pub extract_audio: bool,
}

impl SocialFormat {
    fn audio_from(video: &SocialFormat, id: &str) -> SocialFormat {
        SocialFormat {
            id: id.into(),
            label: "Audio only · M4A".into(),
            size: None,
            primary: true,
            can_convert_mp4: false,
            convert_label: None,
            video_url: video.video_url.clone(),
            audio_url: None,
            audio_ext: None,
            aac_audio_url: None,
            ext: "m4a".into(),
            extract_audio: true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SocialVideo {
    pub site: String,
    pub title: String,
    pub formats: Vec<SocialFormat>,
    /// Headers the media server wants back (TikTok).
    #[serde(skip)]
    pub referrer: Option<String>,
    #[serde(skip)]
    pub cookies: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Site {
    YouTube,
    Facebook,
    TikTok,
}

const YT_HOSTS: &[&str] = &["youtube.com", "youtu.be", "youtube-nocookie.com"];
const FB_HOSTS: &[&str] = &["facebook.com", "fb.watch", "fb.com"];
const TT_HOSTS: &[&str] = &["tiktok.com"];

const CHROME_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

pub fn host_on(host: &str, domains: &[&str]) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    domains.iter().any(|d| h == *d || h.ends_with(&format!(".{d}")))
}

pub fn site_of(url: &url::Url) -> Option<Site> {
    let host = url.host_str()?;
    if url.scheme() != "https" && url.scheme() != "http" {
        return None;
    }
    if host_on(host, YT_HOSTS) {
        Some(Site::YouTube)
    } else if host_on(host, FB_HOSTS) {
        Some(Site::Facebook)
    } else if host_on(host, TT_HOSTS) {
        Some(Site::TikTok)
    } else {
        None
    }
}

fn site_hosts(site: Site) -> &'static [&'static str] {
    match site {
        Site::YouTube => YT_HOSTS,
        Site::Facebook => FB_HOSTS,
        Site::TikTok => TT_HOSTS,
    }
}

fn media_hosts(site: Site) -> &'static [&'static str] {
    match site {
        Site::YouTube => &["googlevideo.com"],
        Site::Facebook => &["fbcdn.net"],
        Site::TikTok => &["tiktok.com", "tiktokcdn.com", "tiktokcdn-us.com", "tiktokv.com"],
    }
}

fn media_ok(site: Site, u: &str) -> bool {
    url::Url::parse(u)
        .ok()
        .filter(|u| u.scheme() == "https" && u.username().is_empty())
        .and_then(|u| u.host_str().map(|h| host_on(h, media_hosts(site))))
        .unwrap_or(false)
}

/// The formats behind `page` (a YouTube / Facebook / TikTok link), backed by a
/// 15-minute in-memory cache with in-flight deduplication so background prefetch +
/// click-to-download return instantaneously.
pub async fn resolve(page: &str) -> Result<SocialVideo, DlmanError> {
    resolve_inner(page, false).await
}

/// Bypass the cache and re-resolve `page` directly (used only when a cached media
/// URL has actually expired mid-download).
pub async fn resolve_fresh(page: &str) -> Result<SocialVideo, DlmanError> {
    resolve_inner(page, true).await
}

async fn resolve_inner(page: &str, force_fresh: bool) -> Result<SocialVideo, DlmanError> {
    let url = url::Url::parse(page).map_err(|_| DlmanError::InvalidUrl(page.to_string()))?;
    let site = site_of(&url).ok_or_else(|| DlmanError::InvalidUrl(page.to_string()))?;
    let key = cache_key(site, &url);

    if !force_fresh {
        loop {
            // 1. Fast cache check
            {
                let mut cache = resolve_cache().lock().await;
                if let Some(entry) = cache.get(&key) {
                    if entry.fetched_at.elapsed() < RESOLVE_CACHE_TTL {
                        return Ok(entry.video.clone());
                    }
                    cache.remove(&key);
                }
            }
            // 2. Coalesce concurrent resolves for the same video (e.g. prefetch + user click)
            let wait_on = {
                let mut flights = in_flight().lock().await;
                if let Some(notify) = flights.get(&key) {
                    Some(notify.clone())
                } else {
                    flights.insert(key.clone(), Arc::new(tokio::sync::Notify::new()));
                    None
                }
            };
            if let Some(notify) = wait_on {
                notify.notified().await;
                continue;
            }
            break;
        }
    }

    struct FlightGuard(Option<String>);
    impl Drop for FlightGuard {
        fn drop(&mut self) {
            if let Some(key) = self.0.take() {
                tokio::spawn(async move {
                    if let Some(notify) = in_flight().lock().await.remove(&key) {
                        notify.notify_waiters();
                    }
                });
            }
        }
    }
    let _flight_guard = FlightGuard((!force_fresh).then(|| key.clone()));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        // A redirect may only stay on the site (vm.tiktok.com → www.tiktok.com).
        .redirect(reqwest::redirect::Policy::custom(move |a| {
            let ok = a.previous().len() < 10
                && a.url().host_str().map(|h| host_on(h, site_hosts(site))).unwrap_or(false);
            if ok { a.follow() } else { a.stop() }
        }))
        .build()
        .map_err(|e| DlmanError::Unknown(e.to_string()))?;
    let mut v = match site {
        Site::YouTube => youtube(&client, &url).await?,
        Site::Facebook => facebook(&client, &url).await?,
        Site::TikTok => tiktok(&client, &url).await?,
    };
    v.formats.retain(|f| {
        media_ok(site, &f.video_url) && f.audio_url.as_deref().map_or(true, |a| media_ok(site, a))
    });
    if v.formats.is_empty() {
        return Err(DlmanError::Unknown("No downloadable video found (private, login-only or removed?)".into()));
    }

    {
        let mut cache = resolve_cache().lock().await;
        if cache.len() >= RESOLVE_CACHE_MAX && !cache.contains_key(&key) {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, e)| e.fetched_at)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(key, CachedVideo { video: v.clone(), fetched_at: Instant::now() });
    }
    Ok(v)
}

fn err(msg: impl Into<String>) -> DlmanError {
    DlmanError::Unknown(msg.into())
}

// ---------------------------------------------------------------------------
// YouTube

/// The 11-character id in a YouTube link.
pub fn youtube_id(url: &url::Url) -> Option<String> {
    let ok = |s: &str| s.len() == 11 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    let host = url.host_str()?.to_ascii_lowercase();
    let segs: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let id = if host_on(&host, &["youtu.be"]) {
        segs.first().map(|s| s.to_string())
    } else if let Some((_, v)) = url.query_pairs().find(|(k, _)| k == "v") {
        Some(v.into_owned())
    } else if segs.len() >= 2 && ["shorts", "live", "embed", "v"].contains(&segs[0]) {
        Some(segs[1].to_string())
    } else {
        None
    }?;
    ok(&id).then_some(id)
}

/// (clientName, clientVersion, user agent, X-YouTube-Client-Name, extra client fields)
const YT_CLIENTS: &[(&str, &str, &str, &str, &[(&str, &str)])] = &[
    (
        "ANDROID",
        "20.10.38",
        "com.google.android.youtube/20.10.38 (Linux; U; Android 11) gzip",
        "3",
        &[("osName", "Android"), ("osVersion", "11")],
    ),
    (
        "IOS",
        "20.10.4",
        "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        "5",
        &[("deviceMake", "Apple"), ("deviceModel", "iPhone16,2"), ("osName", "iPhone"), ("osVersion", "18.3.2.22D82")],
    ),
];

async fn youtube(client: &reqwest::Client, url: &url::Url) -> Result<SocialVideo, DlmanError> {
    let id = youtube_id(url).ok_or_else(|| err("Not a YouTube video link"))?;
    // yt-dlp first: YouTube now cuts the Android/iOS player URLs off after the first
    // MB on longer videos (no PO token), and yt-dlp solves the web player's JS check.
    // yt-dlp's error, kept: when the built-in route fails too, it's the useful one to show.
    let mut ytdlp_err = None;
    if let Some(ytdlp) = find_tool("yt-dlp") {
        match youtube_ytdlp(&ytdlp, &id).await {
            Ok(v) => return Ok(v),
            // An outdated yt-dlp (or no deno): the built-in route still serves short videos.
            Err(e) => {
                tracing::warn!("[social] yt-dlp YouTube: {e}");
                ytdlp_err = Some(e);
            }
        }
    }
    // ponytail: without a working yt-dlp only short videos download fully (Tarteel's InnerTube
    // route; fetch_ranged / the segment engine report the cut-off rather than finishing short).
    let r = youtube_innertube(client, &id).await;
    match (r, ytdlp_err) {
        (Ok(v), _) => Ok(v),
        (Err(_), Some(e)) => Err(e),
        (Err(e), None) => Err(e),
    }
}

async fn youtube_innertube(client: &reqwest::Client, id: &str) -> Result<SocialVideo, DlmanError> {
    let mut last = err("YouTube refused every client");
    for (name, version, ua, num, extra) in YT_CLIENTS {
        let mut c = serde_json::json!({
            "clientName": name, "clientVersion": version, "hl": "en", "timeZone": "UTC", "utcOffsetMinutes": 0,
        });
        for (k, v) in extra.iter() {
            c[*k] = Value::from(*v);
        }
        let body = serde_json::json!({"videoId": id, "context": {"client": c}, "contentCheckOk": true, "racyCheckOk": true});
        let res = client
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("user-agent", *ua)
            .header("origin", "https://www.youtube.com")
            .header("x-youtube-client-name", *num)
            .header("x-youtube-client-version", *version)
            .json(&body)
            .send()
            .await?;
        if !res.status().is_success() {
            last = err(format!("YouTube answered HTTP {}", res.status()));
            continue;
        }
        let j: Value = res.json().await?;
        match youtube_formats(&j) {
            Ok(v) => return Ok(v),
            Err(e) => last = e,
        }
    }
    Err(last)
}

async fn youtube_ytdlp(ytdlp: &std::path::Path, id: &str) -> Result<SocialVideo, DlmanError> {
    // id is checked: [A-Za-z0-9_-]{11}
    let j = run_ytdlp(ytdlp, &format!("https://www.youtube.com/watch?v={id}")).await?;
    youtube_formats(&ytdlp_as_player(&j))
}

/// `yt-dlp -J <url>`; `url` must already be a checked site link.
async fn run_ytdlp(ytdlp: &std::path::Path, url: &str) -> Result<Value, DlmanError> {
    // Prepend bundled tool dirs (so yt-dlp finds our bundled deno) plus Homebrew dirs
    // (a GUI app's PATH lacks them) ahead of the inherited PATH.
    let mut dirs = bundled_tool_dirs();
    #[cfg(not(windows))]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(std::path::PathBuf::from));
    let path = std::env::join_paths(
        dirs.into_iter()
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
    ).unwrap_or_default();
    let mut cmd = tokio::process::Command::new(ytdlp);
    cmd.args(["-J", "--no-warnings", "--no-playlist", "--ignore-config"]);
    if url.contains("youtube.com/") || url.contains("youtu.be/") {
        // Skip HLS/DASH manifests, translated subtitles, and web_safari m3u8 client —
        // we only download direct HTTPS streams, so skipping them cuts resolve time ~25%.
        cmd.args([
            "--extractor-args",
            "youtube:player_client=default,-web_safari;skip=hls,dash,translated_subs",
        ]);
    }
    // Explicitly point yt-dlp at our bundled dlman-deno (or system deno) so it solves
    // YouTube's JS challenge even when bundled under the `dlman-deno` sidecar name.
    if let Some(deno) = find_tool("deno") {
        let mut rt = std::ffi::OsString::from("deno:");
        rt.push(deno.as_os_str());
        cmd.arg("--js-runtimes").arg(rt);
    }
    cmd.arg("--")
        .arg(url)
        .env("PATH", path)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| err("yt-dlp took too long"))??;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr);
        let line = e.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("failed");
        return Err(err(format!("yt-dlp: {}", line.trim_start_matches("ERROR: ").chars().take(200).collect::<String>())));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| err(format!("yt-dlp output: {e}")))
}

/// TikTok via yt-dlp: the plain H.264 files (play everywhere), best first, with the
/// cookies + Referer the CDN wants. yt-dlp's cookie string is a Set-Cookie dump: keep name=value pairs.
fn tiktok_from_ytdlp(j: &Value) -> Option<SocialVideo> {
    let mut fs: Vec<&Value> = j["formats"]
        .as_array()?
        .iter()
        .filter(|f| f["protocol"] == "https" && f["vcodec"].as_str().map_or(false, |c| c.starts_with("h264")) && f["acodec"] != "none")
        .collect();
    fs.sort_by_key(|f| std::cmp::Reverse((f["height"].as_u64().unwrap_or(0), f["tbr"].as_f64().unwrap_or(0.0) as u64)));
    let best = *fs.first()?;
    let attrs = ["domain", "path", "expires", "max-age", "secure", "httponly", "samesite"];
    let cookies = best["cookies"]
        .as_str()
        .unwrap_or("")
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .filter(|(k, v)| !attrs.contains(&k.to_ascii_lowercase().as_str()) && !k.is_empty() && !v.is_empty())
        // Set-Cookie quotes some values ("QVqx…=="); the CDN 403s on the quoted form.
        .map(|(k, v)| format!("{}={}", k.trim(), v.trim().trim_matches('"')))
        .collect::<Vec<_>>()
        .join("; ");
    let title = j["title"].as_str().or(j["description"].as_str()).unwrap_or("TikTok video");
    let play = SocialFormat {
        id: "tt-play".into(),
        label: best["height"].as_u64().map_or("Original".into(), |h| format!("{h}p · original")),
        size: best["filesize"].as_u64(),
        primary: true,
        can_convert_mp4: false,
        convert_label: None,
        video_url: best["url"].as_str()?.to_string(),
        audio_url: None,
        audio_ext: None,
        aac_audio_url: None,
        ext: "mp4".into(),
        extract_audio: false,
    };
    // The video's own soundtrack, cut from the video file. (TikTok's separate "audio"
    // format is the full background-music track — a different length and no voice-over.)
    let audio = SocialFormat::audio_from(&play, "tt-audio");
    Some(SocialVideo {
        site: "TikTok".into(),
        title: title.chars().filter(|c| !c.is_control()).take(120).collect(),
        formats: vec![play, audio],
        referrer: Some(best["http_headers"]["Referer"].as_str().unwrap_or("https://www.tiktok.com/").to_string()),
        cookies: (!cookies.is_empty()).then_some(cookies),
    })
}

/// yt-dlp's `-J` in the shape of an InnerTube `player` answer, so one picker serves both.
pub fn ytdlp_as_player(j: &Value) -> Value {
    let (mut muxed, mut adaptive) = (vec![], vec![]);
    let has_original = j["formats"].as_array().into_iter().flatten()
        .any(|g| g["format_note"].as_str().map_or(false, |n| n.contains("original")));
    for f in j["formats"].as_array().into_iter().flatten() {
        // Plain https files only. "140-drc" is skipped; multi-language videos name
        // tracks "140-0", "140-1"… — only the "original" one is kept (else the "default").
        let id = f["format_id"].as_str().unwrap_or("");
        let (base, suffix) = id.split_once('-').unwrap_or((id, ""));
        let Ok(itag) = base.parse::<u64>() else { continue };
        let note = f["format_note"].as_str().unwrap_or("");
        let dubbed = !suffix.is_empty() && !note.contains(if has_original { "original" } else { "default" });
        if f["protocol"] != "https" || suffix == "drc" || dubbed {
            continue;
        }
        let (v, a) = (f["vcodec"].as_str().unwrap_or("none"), f["acodec"].as_str().unwrap_or("none"));
        let kind = if v == "none" { "audio" } else { "video" };
        let codecs = [v, a].iter().filter(|c| **c != "none").cloned().collect::<Vec<_>>().join(", ");
        let size = f["filesize"].as_u64().or_else(|| f["filesize_approx"].as_u64());
        let x = serde_json::json!({
            "itag": itag,
            "url": f["url"],
            "mimeType": format!("{kind}/{}; codecs=\"{codecs}\"", f["ext"].as_str().unwrap_or("").replace("m4a", "mp4")),
            "width": f["width"],
            "height": f["height"],
            "fps": f["fps"],
            "qualityLabel": if v != "none" { f["format_note"].clone() } else { Value::Null },
            "dynamicRange": f["dynamic_range"],
            "contentLength": size.map(|n| n.to_string()),
            "bitrate": (f["tbr"].as_f64().unwrap_or(0.0) * 1000.0) as u64,
        });
        if v != "none" && a != "none" { muxed.push(x) } else { adaptive.push(x) }
    }
    let live = j["is_live"] == Value::Bool(true);
    serde_json::json!({
        "playabilityStatus": {"status": "OK"},
        "videoDetails": {"title": j["title"], "isLive": live},
        "streamingData": {"formats": muxed, "adaptiveFormats": adaptive},
    })
}

struct YtStream<'a> {
    itag: u64,
    url: &'a str,
    mime: &'a str,
    width: u64,
    height: u64,
    fps: u64,
    quality_label: Option<&'a str>,
    hdr: bool,
    bytes: Option<u64>,
    bitrate: u64,
}

impl YtStream<'_> {
    /// Standard quality tier (e.g. 4320, 2160, 1440, 1080) for sorting, grouping, and display.
    /// Uses YouTube's own qualityLabel first so ultrawide 4K (3840x2026) and vertical 4K
    /// (2160x3840) both resolve to 2160p instead of raw height.
    fn res_p(&self) -> u64 {
        if let Some(q) = self.quality_label {
            if let Some(p) = q.split('p').next().filter(|s| !s.is_empty() && s.len() < q.len()) {
                if let Ok(n) = p.parse::<u64>() {
                    if n > 0 {
                        return n;
                    }
                }
            }
        }
        if self.width > 0 && self.height > 0 && self.height > self.width {
            self.width
        } else {
            self.height
        }
    }

    fn is_webm(&self) -> bool {
        self.mime.starts_with("video/webm")
    }

    fn codec_name(&self) -> &'static str {
        if self.mime.contains("avc1") {
            "H.264"
        } else if self.mime.contains("av01") {
            "AV1"
        } else if self.mime.contains("vp9") || self.mime.contains("vp09") {
            "VP9"
        } else if self.is_webm() {
            "WebM"
        } else {
            "MP4"
        }
    }
}

fn yt_stream(f: &Value) -> Option<YtStream<'_>> {
    // Dubbed tracks are skipped; only the original audio.
    if f["audioTrack"]["audioIsDefault"] == Value::Bool(false) {
        return None;
    }
    let mime = f["mimeType"].as_str()?;
    let quality_label = f["qualityLabel"].as_str();
    let hdr = quality_label.map_or(false, |q| q.contains("HDR"))
        || f["dynamicRange"].as_str().map_or(false, |d| !d.is_empty() && !d.eq_ignore_ascii_case("SDR"))
        || f["colorInfo"]["transferCharacteristics"]
            .as_str()
            .map_or(false, |t| t.contains("SMPTEST2084") || t.contains("ARIB_STD_B67"))
        || mime.contains("vp9.2")
        || mime.contains("vp09.02");
    Some(YtStream {
        itag: f["itag"].as_u64()?,
        url: f["url"].as_str()?, // (signatureCipher-only formats are skipped)
        mime,
        width: f["width"].as_u64().unwrap_or(0),
        height: f["height"].as_u64().unwrap_or(0),
        fps: f["fps"].as_u64().or_else(|| f["fps"].as_f64().map(|n| n.round() as u64)).unwrap_or(0),
        quality_label,
        hdr,
        bytes: f["contentLength"].as_str().and_then(|s| s.parse().ok()),
        bitrate: f["bitrate"].as_u64().unwrap_or(0),
    })
}

/// The choices in a `player` response: every available resolution (up to 4K/8K, SDR & HDR)
/// in MP4 (H.264/AV1 + AAC) and WebM (VP9 + Opus, or MKV fallback), plus muxed single-file
/// and audio-only tracks.
pub fn youtube_formats(j: &Value) -> Result<SocialVideo, DlmanError> {
    let ps = &j["playabilityStatus"];
    if ps["status"] != "OK" {
        return Err(err(format!(
            "YouTube: {}",
            ps["reason"].as_str().unwrap_or(ps["status"].as_str().unwrap_or("unplayable"))
        )));
    }
    if j["videoDetails"]["isLive"] == Value::Bool(true) {
        return Err(err("YouTube: live streams can't be downloaded"));
    }
    let title = j["videoDetails"]["title"].as_str().unwrap_or("YouTube video").to_string();
    let sd = &j["streamingData"];
    let list = |k: &str| -> Vec<YtStream> {
        sd[k].as_array().map(|a| a.iter().filter_map(yt_stream).collect()).unwrap_or_default()
    };
    let (muxed, adaptive) = (list("formats"), list("adaptiveFormats"));

    let audio_mp4 = adaptive
        .iter()
        .filter(|s| s.mime.starts_with("audio/mp4"))
        .max_by_key(|s| s.bitrate);
    let audio_webm = adaptive
        .iter()
        .filter(|s| s.mime.starts_with("audio/webm"))
        .max_by_key(|s| s.bitrate);

    let mut out = Vec::new();
    if audio_mp4.is_some() || audio_webm.is_some() {
        let mut videos: Vec<&YtStream> = adaptive
            .iter()
            .filter(|s| {
                (s.mime.starts_with("video/mp4") || s.mime.starts_with("video/webm")) && s.res_p() > 0
            })
            .collect();
        // Highest resolution first; per tier: SDR before HDR, higher fps before codec
        // preference (so H.264 30fps never hides 60fps VP9/AV1), H.264 before AV1/VP9,
        // MP4 before WebM, then higher bitrate.
        videos.sort_by_key(|s| (
            std::cmp::Reverse(s.res_p()),
            s.hdr,
            std::cmp::Reverse(s.fps),
            !s.mime.contains("avc1"),
            s.is_webm(),
            std::cmp::Reverse(s.bitrate),
        ));
        // Deduplicate by (tier, hdr, container) while preserving the best stream for each.
        let mut seen_bucket: HashSet<(u64, bool, bool)> = HashSet::new();
        videos.retain(|s| seen_bucket.insert((s.res_p(), s.hdr, s.is_webm())));

        let mut primary_tiers: HashSet<u64> = HashSet::new();
        for v in videos {
            let Some((a, ext, audio_ext)) = (if v.is_webm() {
                audio_webm
                    .map(|a| (a, "webm", "webm"))
                    .or_else(|| audio_mp4.map(|a| (a, "mkv", "m4a")))
            } else {
                audio_mp4
                    .map(|a| (a, "mp4", "m4a"))
                    .or_else(|| audio_webm.map(|a| (a, "mkv", "webm")))
            }) else {
                continue;
            };
            let p = v.res_p();
            let fps = if v.fps >= 48 { format!("{}", v.fps) } else { String::new() };
            let hdr = if v.hdr { " HDR" } else { "" };
            let tag = if p >= 4320 {
                " (8K)"
            } else if p >= 2160 {
                " (4K)"
            } else if p >= 1440 {
                " (2K)"
            } else {
                ""
            };
            // Offer one-click Premiere-ready H.264 conversion on SDR non-H.264 streams only
            // (HDR->8-bit yuv420p without tone mapping would wash out colors).
            let can_convert_mp4 = !v.mime.contains("avc1") && !v.hdr;
            let convert_label = can_convert_mp4.then(|| {
                if ext == "mp4" { "→ H.264".into() } else { "→ MP4".into() }
            });
            // Compact default list: one best SDR format per key tier (>= 480p).
            // HDR, alternate codecs/containers, and <=360p stay under "More formats".
            let primary = !v.hdr && p >= 480 && primary_tiers.insert(p);
            out.push(SocialFormat {
                id: format!("yt-v{}", v.itag),
                label: format!("{p}p{fps}{hdr}{tag} · {} · {}", v.codec_name(), ext.to_ascii_uppercase()),
                size: v.bytes.zip(a.bytes).map(|(x, y)| x + y),
                primary,
                can_convert_mp4,
                convert_label,
                video_url: v.url.to_string(),
                audio_url: Some(a.url.to_string()),
                audio_ext: Some(audio_ext.into()),
                aac_audio_url: audio_mp4.map(|aac| aac.url.to_string()),
                ext: ext.into(),
                extract_audio: false,
            });
        }
        // If a video only had HDR or <480p adaptive streams, promote the best row to primary
        // so the compact view is never empty.
        if !out.iter().any(|f| f.primary) {
            if let Some(first) = out.first_mut() {
                first.primary = true;
            }
        }
    }
    let has_primary_video = out.iter().any(|f| f.primary);
    if let Some(m) = muxed
        .iter()
        .filter(|s| s.mime.starts_with("video/mp4") || s.mime.starts_with("video/webm"))
        .max_by_key(|s| (s.mime.starts_with("video/mp4"), s.res_p(), s.bitrate))
    {
        out.push(SocialFormat {
            id: format!("yt-m{}", m.itag),
            label: format!("{}p · single file", m.res_p()),
            size: m.bytes,
            primary: !has_primary_video,
            can_convert_mp4: false,
            convert_label: None,
            video_url: m.url.to_string(),
            audio_url: None,
            audio_ext: None,
            aac_audio_url: None,
            ext: if m.is_webm() { "webm" } else { "mp4" }.into(),
            extract_audio: false,
        });
    }
    if let Some(a) = audio_mp4 {
        out.push(SocialFormat {
            id: format!("yt-a{}", a.itag),
            label: "Audio only · M4A".into(),
            size: a.bytes,
            primary: true,
            can_convert_mp4: false,
            convert_label: None,
            video_url: a.url.to_string(),
            audio_url: None,
            audio_ext: None,
            aac_audio_url: None,
            ext: "m4a".into(),
            extract_audio: false,
        });
    }
    if let Some(a) = audio_webm {
        out.push(SocialFormat {
            id: format!("yt-a{}", a.itag),
            label: "Audio only · Opus (WEBM)".into(),
            size: a.bytes,
            primary: audio_mp4.is_none(),
            can_convert_mp4: false,
            convert_label: None,
            video_url: a.url.to_string(),
            audio_url: None,
            audio_ext: None,
            aac_audio_url: None,
            ext: "webm".into(),
            extract_audio: false,
        });
    }
    if out.is_empty() {
        return Err(err("YouTube: no plain streams in the answer"));
    }
    Ok(SocialVideo { site: "YouTube".into(), title, formats: out, referrer: None, cookies: None })
}

// ---------------------------------------------------------------------------
// Facebook / TikTok page scraping

/// A page as a desktop browser asks for it (a non-HTML `accept` gets a page without the video JSON).
async fn page(client: &reqwest::Client, url: &str) -> Result<(String, reqwest::header::HeaderMap), DlmanError> {
    let res = client
        .get(url)
        .header("user-agent", CHROME_UA)
        .header("accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .header("accept-language", "en-us,en;q=0.5")
        .header("sec-fetch-mode", "navigate")
        .send()
        .await?;
    if !res.status().is_success() {
        return Err(err(format!("Page answered HTTP {}", res.status())));
    }
    let headers = res.headers().clone();
    let bytes = res.bytes().await?;
    if bytes.len() > 16 << 20 {
        return Err(err("Page too large"));
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), headers))
}

/// The JSON string value after the first `"key":"` in `hay`, unescaped.
pub fn json_str_after(hay: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let start = hay.find(&pat)? + pat.len();
    let b = hay.as_bytes();
    let mut i = start;
    while i < b.len() && i - start < 8192 {
        match b[i] {
            b'\\' => i += 2,
            b'"' => return serde_json::from_str(&format!("\"{}\"", &hay[start..i])).ok(),
            _ => i += 1,
        }
    }
    None
}

fn html_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let ent = end.map(|e| &rest[1..e]);
        let ch = match ent {
            Some("amp") => Some('&'),
            Some("quot") => Some('"'),
            Some("apos") => Some('\''),
            Some("lt") => Some('<'),
            Some("gt") => Some('>'),
            Some(e) if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            Some(e) if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match (ch, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// og:title, without Facebook's " | 12K views · 300 reactions" parts.
fn og_title(html: &str) -> Option<String> {
    let pat = "property=\"og:title\" content=\"";
    let start = html.find(pat).map(|p| p + pat.len())?;
    let raw = &html[start..start + html[start..].find('"')?];
    html_unescape(raw)
        .split(" | ")
        .map(str::trim)
        .filter(|p| !p.is_empty() && p != &"Facebook" && !p.chars().next().unwrap().is_ascii_digit())
        .max_by_key(|p| p.len())
        .map(|p| p.chars().filter(|c| !c.is_control()).take(150).collect())
}

const FB_HD: &[&str] = &["browser_native_hd_url", "playable_url_quality_hd", "hd_src_no_ratelimit", "hd_src"];
const FB_SD: &[&str] = &["browser_native_sd_url", "playable_url", "sd_src_no_ratelimit", "sd_src"];

async fn facebook(client: &reqwest::Client, url: &url::Url) -> Result<SocialVideo, DlmanError> {
    let embed = format!(
        "https://www.facebook.com/plugins/video.php?href={}&show_text=false",
        urlencoding::encode(url.as_str())
    );
    let mut last = err("Facebook: no video in the page (private or login-only?)");
    for p in [url.to_string(), embed] {
        let html = match page(client, &p).await {
            Ok((h, _)) => h,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let first = |keys: &[&str]| keys.iter().find_map(|k| json_str_after(&html, k));
        let (hd, sd) = (first(FB_HD), first(FB_SD));
        let mut formats = Vec::new();
        for (id, label, u) in [("fb-hd", "HD", hd), ("fb-sd", "SD", sd)] {
            if let Some(u) = u {
                formats.push(SocialFormat { id: id.into(), label: label.into(), size: None, primary: true, can_convert_mp4: false, convert_label: None, video_url: u, audio_url: None, audio_ext: None, aac_audio_url: None, ext: "mp4".into(), extract_audio: false });
            }
        }
        if let Some(small) = formats.last() {
            let audio = SocialFormat::audio_from(small, "fb-audio");
            formats.push(audio);
        }
        if !formats.is_empty() {
            let title = og_title(&html).unwrap_or_else(|| "Facebook video".into());
            return Ok(SocialVideo { site: "Facebook".into(), title, formats, referrer: None, cookies: None });
        }
    }
    Err(last)
}

async fn tiktok(client: &reqwest::Client, url: &url::Url) -> Result<SocialVideo, DlmanError> {
    // yt-dlp first (its TikTok API route is steady; the page sometimes comes back empty).
    if let Some(ytdlp) = find_tool("yt-dlp") {
        for _ in 0..2 {
            match run_ytdlp(&ytdlp, url.as_str()).await {
                Ok(j) => match tiktok_from_ytdlp(&j) {
                    Some(v) => return Ok(v),
                    None => break, // same answer next time: no H.264 file (photo post?)
                },
                Err(e) => tracing::warn!("[social] yt-dlp TikTok: {e}"),
            }
        }
    }
    // TikTok now and then answers with an empty app shell: try again, then the
    // page by id (a share link that lands elsewhere loses it) — Tarteel's steps.
    let mut got = None;
    let mut last = err("TikTok: no video in the page (private, photo post or removed?)");
    for attempt in 0..3 {
        let target = match attempt {
            2 => match url.path().split('/').skip_while(|s| *s != "video").nth(1) {
                Some(id) if id.len() >= 15 && id.bytes().all(|b| b.is_ascii_digit()) => format!("https://www.tiktok.com/@/video/{id}"),
                _ => continue,
            },
            _ => url.to_string(),
        };
        match page(client, &target).await {
            Ok((h, hd)) if h.contains("\"playAddr\"") => {
                got = Some((h, hd));
                break;
            }
            Ok(_) => {}
            Err(e) => last = e,
        }
    }
    let (html, headers) = got.ok_or(last)?;
    let token = headers
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|c| c.strip_prefix("tt_chain_token=").map(|v| v.split(';').next().unwrap_or("").to_string()))
        .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic() && b != b';'));

    let item = universal_data(&html);
    let item = item.as_ref().map(|d| &d["__DEFAULT_SCOPE__"]["webapp.video-detail"]["itemInfo"]["itemStruct"]);
    let play = item
        .and_then(|i| i["video"]["playAddr"].as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
        .or_else(|| json_str_after(&html, "playAddr"))
        .ok_or_else(|| err("TikTok: no video in the page (private, photo post or removed?)"))?;
    let height = item.and_then(|i| i["video"]["height"].as_u64().or_else(|| i["video"]["height"].as_str()?.parse().ok()));
    let size = item.and_then(|i| i["video"]["PlayAddrStruct"]["DataSize"].as_str()?.parse().ok());
    let title = item
        .and_then(|i| i["desc"].as_str())
        .map(|d| d.chars().filter(|c| !c.is_control()).take(120).collect::<String>())
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| "TikTok video".into());
    Ok(SocialVideo {
        site: "TikTok".into(),
        title,
        formats: {
            let play = SocialFormat {
            id: "tt-play".into(),
            label: height.map_or("Original".into(), |h| format!("{h}p · original")),
            size,
            primary: true,
            can_convert_mp4: false,
            convert_label: None,
            video_url: play,
            audio_url: None,
            audio_ext: None,
            aac_audio_url: None,
            ext: "mp4".into(),
            extract_audio: false,
        };
            let audio = SocialFormat::audio_from(&play, "tt-audio");
            vec![play, audio]
        },
        referrer: Some("https://www.tiktok.com/".into()),
        cookies: token.map(|t| format!("tt_chain_token={t}")),
    })
}

fn universal_data(html: &str) -> Option<Value> {
    let tag = html.find("id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\"")?;
    let start = tag + html[tag..].find('>')? + 1;
    let end = start + html[start..].find("</script>")?;
    serde_json::from_str(&html[start..end]).ok()
}

/// `url` into `dest` in 10 MB ranges (googlevideo throttles one big request), each retried.
pub async fn fetch_ranged(url: &str, dest: &std::path::Path) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    const CHUNK: u64 = 10 << 20;
    let client = reqwest::Client::builder()
        .user_agent(CHROME_UA)
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?;
    }
    let mut file = tokio::fs::File::create(dest).await.map_err(|e| e.to_string())?;
    let mut at = 0u64;
    let mut total: Option<u64> = None;
    loop {
        let mut tries = 0;
        let body = loop {
            let r = client.get(url).header("range", format!("bytes={}-{}", at, at + CHUNK - 1)).send().await;
            match r {
                Ok(r) if r.status() == 416 && total.is_some() => break None, // past the end
                // A fresh link: 403 for its first seconds (see probe_url); retried below.
                Ok(r) if r.status() == 403 && at == 0 && tries < 4 => {}
                Ok(r) if r.status() == 206 => {
                    // "bytes 0-1023/98844734": the whole size, so a short answer is caught.
                    total = total.or_else(|| {
                        r.headers().get("content-range")?.to_str().ok()?.rsplit('/').next()?.parse().ok()
                    });
                    match r.bytes().await {
                        Ok(b) => break Some(b),
                        Err(e) if tries >= 3 => return Err(e.to_string()),
                        Err(_) => {}
                    }
                }
                Ok(r) if r.status().is_success() => return Err(format!("server ignored the range (HTTP {})", r.status())),
                Ok(r) if tries >= 3 => return Err(format!("HTTP {}", r.status())),
                Err(e) if tries >= 3 => return Err(e.to_string()),
                _ => {}
            }
            tries += 1;
            tokio::time::sleep(Duration::from_secs(2 * tries)).await;
        };
        let Some(body) = body else { break };
        if body.is_empty() {
            break;
        }
        file.write_all(&body).await.map_err(|e| e.to_string())?;
        at += body.len() as u64;
        if total.map_or(true, |t| at >= t) {
            break;
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    match total {
        Some(t) if at == t => Ok(()),
        Some(t) => Err(format!("audio cut off at {at} of {t} bytes (YouTube refused the rest)")),
        None => Err("no size from the server".into()),
    }
}

/// Directories where Tauri bundles sidecar binaries & onedir tool resources.
pub fn bundled_tool_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(res) = RESOURCE_DIR.get() {
        dirs.push(res.join("resources").join("yt-dlp"));
        dirs.push(res.join("yt-dlp"));
        dirs.push(res.join("bin"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("resources").join("yt-dlp"));
            dirs.push(dir.join("yt-dlp"));
            dirs.push(dir.join("bin"));
            #[cfg(target_os = "macos")]
            if let Some(contents) = dir.parent() {
                dirs.push(contents.join("Resources").join("resources").join("yt-dlp"));
                dirs.push(contents.join("Resources").join("yt-dlp"));
                dirs.push(contents.join("Resources").join("bin"));
            }
            #[cfg(target_os = "linux")]
            if let Some(prefix) = dir.parent() {
                dirs.push(prefix.join("lib").join("DLMan").join("resources").join("yt-dlp"));
                dirs.push(prefix.join("lib").join("dlman").join("resources").join("yt-dlp"));
            }
        }
    }
    dirs
}

/// A tool bundled beside the app (fast onedir `yt-dlp` first, then `dlman-<name>`
/// sidecars to avoid Linux `/usr/bin` collisions), on PATH, or in usual install places.
pub fn find_tool(name: &str) -> Option<std::path::PathBuf> {
    let mut bundled_names: Vec<String> = Vec::new();
    if name == "yt-dlp" {
        // Prefer the pre-extracted PyInstaller onedir binary (~0.29s startup vs ~8-12s onefile).
        #[cfg(target_os = "macos")]
        bundled_names.push("yt-dlp_macos".into());
        #[cfg(target_os = "linux")]
        bundled_names.push("yt-dlp_linux".into());
        #[cfg(windows)]
        bundled_names.push("yt-dlp.exe".into());
    }
    let prefixed = if cfg!(windows) { format!("dlman-{name}.exe") } else { format!("dlman-{name}") };
    let plain = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
    bundled_names.push(prefixed);
    if !bundled_names.contains(&plain) {
        bundled_names.push(plain.clone());
    }
    for dir in bundled_tool_dirs() {
        for cand in &bundled_names {
            let p = dir.join(cand);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let extra: &[&str] = if cfg!(windows) {
        &[]
    } else {
        &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
    };
    std::env::split_paths(&path)
        .chain(extra.iter().map(std::path::PathBuf::from))
        .map(|d| d.join(&plain))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    #[test]
    fn sites_and_ids() {
        assert_eq!(site_of(&u("https://m.youtube.com/watch?v=dQw4w9WgXcQ")), Some(Site::YouTube));
        assert_eq!(site_of(&u("https://vm.tiktok.com/ZMabc/")), Some(Site::TikTok));
        assert_eq!(site_of(&u("https://fb.watch/abc")), Some(Site::Facebook));
        assert_eq!(site_of(&u("https://notyoutube.com/watch?v=dQw4w9WgXcQ")), None);
        assert_eq!(site_of(&u("https://youtube.com.evil.io/x")), None);
        for l in [
            "https://youtu.be/dQw4w9WgXcQ?t=3",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=x",
            "https://www.youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
        ] {
            assert_eq!(youtube_id(&u(l)).as_deref(), Some("dQw4w9WgXcQ"), "{l}");
        }
        assert_eq!(youtube_id(&u("https://www.youtube.com/@channel")), None);
        assert!(media_ok(Site::YouTube, "https://rr1---sn-x.googlevideo.com/videoplayback?a=1"));
        assert!(!media_ok(Site::YouTube, "http://rr1.googlevideo.com/x"));
        assert!(!media_ok(Site::TikTok, "https://evil.io/tiktok.com"));
    }

    #[test]
    fn scraping_helpers() {
        let h = r#"x"browser_native_hd_url":"https:\/\/video.fbcdn.net\/v.mp4?a=1&2","y":1"#;
        assert_eq!(json_str_after(h, "browser_native_hd_url").as_deref(), Some("https://video.fbcdn.net/v.mp4?a=1&2"));
        assert_eq!(json_str_after(r#""k":"a\"b""#, "k").as_deref(), Some("a\"b"));
        assert_eq!(json_str_after(r#""k":"unterminated"#, "k"), None);
        let t = r#"<meta property="og:title" content="12K views · 3 reactions | Surah Al-Mulk &amp; more | Facebook" />"#;
        assert_eq!(og_title(t).as_deref(), Some("Surah Al-Mulk & more"));
        assert_eq!(html_unescape("a &#39;b&#x27; & c"), "a 'b' & c");
    }

    #[test]
    fn tiktok_ytdlp() {
        let j = serde_json::json!({"title": "T", "formats": [
            {"format_id": "audio", "protocol": "https", "url": "https://v16m.tiktokcdn.com/a", "vcodec": "none", "acodec": "mp3"},
            {"format_id": "bytevc1_720p", "protocol": "https", "url": "https://v16.tiktok.com/h265", "vcodec": "h265", "acodec": "aac", "height": 1280},
            {"format_id": "h264_540p-0", "protocol": "https", "url": "https://v16.tiktok.com/h264", "vcodec": "h264", "acodec": "aac", "height": 1024, "filesize": 9, "tbr": 323,
             "cookies": "ttwid=1%7Cx; Domain=.tiktok.com; Path=/; Expires=1; tt_chain_token=\"abc==\"; Domain=.tiktok.com",
             "http_headers": {"Referer": "https://www.tiktok.com/@u/video/1"}}
        ]});
        let v = tiktok_from_ytdlp(&j).unwrap();
        assert_eq!(v.formats[0].video_url, "https://v16.tiktok.com/h264");
        // Audio only = the video's own sound, cut out (not TikTok's music track).
        let a = &v.formats[1];
        assert_eq!((a.id.as_str(), a.ext.as_str(), a.extract_audio), ("tt-audio", "m4a", true));
        assert_eq!(a.video_url, "https://v16.tiktok.com/h264");
        assert_eq!(v.cookies.as_deref(), Some("ttwid=1%7Cx; tt_chain_token=abc=="));
        assert_eq!(v.referrer.as_deref(), Some("https://www.tiktok.com/@u/video/1"));
    }

    #[test]
    fn youtube_choices() {
        let j = serde_json::json!({
            "playabilityStatus": {"status": "OK"},
            "videoDetails": {"title": "T", "isLive": false},
            "streamingData": {
                "formats": [{"itag": 18, "url": "https://a.googlevideo.com/18", "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"", "height": 360, "contentLength": "100"}],
                "adaptiveFormats": [
                    {"itag": 399, "url": "https://a.googlevideo.com/399", "mimeType": "video/mp4; codecs=\"av01.0.08M.08\"", "height": 1080, "fps": 30, "contentLength": "30", "bitrate": 9},
                    {"itag": 137, "url": "https://a.googlevideo.com/137", "mimeType": "video/mp4; codecs=\"avc1.640028\"", "height": 1080, "fps": 30, "contentLength": "80", "bitrate": 5},
                    {"itag": 401, "url": "https://a.googlevideo.com/401", "mimeType": "video/mp4; codecs=\"av01.0.12M.08\"", "height": 2160, "fps": 60, "qualityLabel": "2160p60", "contentLength": "240", "bitrate": 20},
                    {"itag": 315, "url": "https://a.googlevideo.com/315", "mimeType": "video/webm; codecs=\"vp9\"", "width": 3840, "height": 2160, "fps": 60, "qualityLabel": "2160p60", "contentLength": "300", "bitrate": 25},
                    {"itag": 337, "url": "https://a.googlevideo.com/337", "mimeType": "video/webm; codecs=\"vp9.2\"", "width": 3840, "height": 2160, "fps": 60, "qualityLabel": "2160p60 HDR", "contentLength": "320", "bitrate": 28},
                    {"itag": 702, "url": "https://a.googlevideo.com/702", "mimeType": "video/mp4; codecs=\"av01.0.17M.10\"", "width": 7680, "height": 4320, "fps": 60, "qualityLabel": "4320p60 HDR", "contentLength": "900", "bitrate": 60},
                    {"itag": 248, "url": "https://a.googlevideo.com/248", "mimeType": "video/webm; codecs=\"vp9\"", "height": 1080, "fps": 30, "contentLength": "60", "bitrate": 7},
                    {"itag": 140, "url": "https://a.googlevideo.com/140", "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "contentLength": "3", "bitrate": 128},
                    {"itag": 139, "url": "https://a.googlevideo.com/139", "mimeType": "audio/mp4; codecs=\"mp4a.40.5\"", "bitrate": 48},
                    {"itag": 251, "url": "https://a.googlevideo.com/251", "mimeType": "audio/webm; codecs=\"opus\"", "contentLength": "4", "bitrate": 160},
                    {"itag": 141, "url": "https://a.googlevideo.com/141", "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "bitrate": 999, "audioTrack": {"audioIsDefault": false}},
                    {"itag": 136, "signatureCipher": "s=x", "mimeType": "video/mp4; codecs=\"avc1\"", "height": 720}
                ]
            }
        });
        let v = youtube_formats(&j).unwrap();
        let ids: Vec<_> = v.formats.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["yt-v702", "yt-v401", "yt-v315", "yt-v337", "yt-v137", "yt-v248", "yt-m18", "yt-a140", "yt-a251"]);
        // 8K HDR MP4 (HDR -> no SDR yuv420p conversion offered)
        assert_eq!(v.formats[0].label, "4320p60 HDR (8K) · AV1 · MP4");
        assert_eq!(v.formats[0].ext, "mp4");
        assert_eq!(v.formats[0].audio_ext.as_deref(), Some("m4a"));
        assert!(!v.formats[0].can_convert_mp4);
        assert_eq!(v.formats[0].convert_label, None);
        // 4K SDR AV1 MP4 -> offers "→ H.264"
        assert!(v.formats[1].can_convert_mp4);
        assert_eq!(v.formats[1].convert_label.as_deref(), Some("→ H.264"));
        // 4K VP9 WebM pairs with Opus audio into .webm, keeps AAC URL for MP4 convert
        assert_eq!(v.formats[2].label, "2160p60 (4K) · VP9 · WEBM");
        assert_eq!(v.formats[2].ext, "webm");
        assert_eq!(v.formats[2].audio_url.as_deref(), Some("https://a.googlevideo.com/251"));
        assert_eq!(v.formats[2].aac_audio_url.as_deref(), Some("https://a.googlevideo.com/140"));
        assert_eq!(v.formats[2].audio_ext.as_deref(), Some("webm"));
        assert_eq!(v.formats[2].size, Some(304));
        assert!(v.formats[2].can_convert_mp4);
        assert_eq!(v.formats[2].convert_label.as_deref(), Some("→ MP4"));
        // 4K HDR VP9 WebM -> no SDR conversion offered
        assert_eq!(v.formats[3].label, "2160p60 HDR (4K) · VP9 · WEBM");
        assert!(!v.formats[3].can_convert_mp4);
        // 1080p MP4 prefers H.264 over AV1 (already H.264 -> no MP4 conversion needed)
        assert_eq!(v.formats[4].label, "1080p · H.264 · MP4");
        assert_eq!(v.formats[4].audio_url.as_deref(), Some("https://a.googlevideo.com/140"));
        assert_eq!(v.formats[4].size, Some(83));
        assert!(!v.formats[4].can_convert_mp4);
        // 1080p VP9 WebM
        assert_eq!(v.formats[5].label, "1080p · VP9 · WEBM");

        // Compact primary list: one best SDR stream per >=480p tier + Audio M4A
        // (4K SDR AV1 MP4, 1080p H.264 MP4, Audio M4A; 8K HDR & 4K HDR & 4K/1080p VP9 & Opus & single-file sit under "More formats").
        let primary_ids: Vec<_> = v.formats.iter().filter(|f| f.primary).map(|f| f.id.as_str()).collect();
        assert_eq!(primary_ids, ["yt-v401", "yt-v137", "yt-a140"]);
        // Normalized cache key deduplicates YouTube query/host variations to the 11-char video ID.
        assert_eq!(
            cache_key(Site::YouTube, &u("https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=42s")),
            cache_key(Site::YouTube, &u("https://youtu.be/dQw4w9WgXcQ"))
        );

        // VP9-only 4K with only AAC audio falls back to MKV; portrait 4K (2160x3840) is kept.
        let vp9_only = serde_json::json!({
            "playabilityStatus": {"status": "OK"},
            "videoDetails": {"title": "Portrait 4K", "isLive": false},
            "streamingData": {
                "adaptiveFormats": [
                    {"itag": 313, "url": "https://a.googlevideo.com/313", "mimeType": "video/webm; codecs=\"vp9\"", "width": 2160, "height": 3840, "contentLength": "500", "bitrate": 20},
                    {"itag": 140, "url": "https://a.googlevideo.com/140", "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "contentLength": "5", "bitrate": 128}
                ]
            }
        });
        let p4k = youtube_formats(&vp9_only).unwrap();
        assert_eq!(p4k.formats[0].id, "yt-v313");
        assert_eq!(p4k.formats[0].label, "2160p (4K) · VP9 · MKV");
        assert_eq!(p4k.formats[0].ext, "mkv");
        assert_eq!(p4k.formats[0].audio_ext.as_deref(), Some("m4a"));

        // yt-dlp's -J maps onto the same picker (including 4K VP9, ultrawide qualityLabel, Opus).
        let y = serde_json::json!({"title": "Y", "formats": [
            {"format_id": "315", "protocol": "https", "url": "https://a.googlevideo.com/315", "ext": "webm", "vcodec": "vp9", "acodec": "none", "width": 3840, "height": 2026, "fps": 60, "format_note": "2160p60", "dynamic_range": "SDR", "filesize": 500, "tbr": 15000.0},
            {"format_id": "137", "protocol": "https", "url": "https://a.googlevideo.com/137", "ext": "mp4", "vcodec": "avc1.640028", "acodec": "none", "width": 1920, "height": 1080, "fps": 30, "format_note": "1080p", "dynamic_range": "SDR", "filesize": 80, "tbr": 277.0},
            {"format_id": "140", "protocol": "https", "url": "https://a.googlevideo.com/140", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "filesize": 3, "tbr": 129.0},
            {"format_id": "251", "protocol": "https", "url": "https://a.googlevideo.com/251", "ext": "webm", "vcodec": "none", "acodec": "opus", "filesize": 4, "tbr": 160.0},
            {"format_id": "140-drc", "protocol": "https", "url": "https://a.googlevideo.com/drc", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "tbr": 999.0},
            {"format_id": "140-1", "protocol": "https", "url": "https://a.googlevideo.com/dub", "ext": "m4a", "vcodec": "none", "acodec": "mp4a.40.2", "tbr": 500.0, "format_note": "Español, medium"},
            {"format_id": "18", "protocol": "https", "url": "https://a.googlevideo.com/18", "ext": "mp4", "vcodec": "avc1.42001E", "acodec": "mp4a.40.2", "height": 360, "filesize_approx": 100},
            {"format_id": "96", "protocol": "m3u8_native", "url": "https://a.googlevideo.com/96", "ext": "mp4", "vcodec": "avc1", "acodec": "mp4a", "height": 1080}
        ]});
        let v = youtube_formats(&ytdlp_as_player(&y)).unwrap();
        let ids: Vec<_> = v.formats.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["yt-v315", "yt-v137", "yt-m18", "yt-a140", "yt-a251"]);
        assert_eq!(v.formats[0].label, "2160p60 (4K) · VP9 · WEBM");
        assert_eq!(v.formats[0].audio_url.as_deref(), Some("https://a.googlevideo.com/251"));
        assert_eq!(v.formats[1].audio_url.as_deref(), Some("https://a.googlevideo.com/140"));
        let bad = serde_json::json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you’re not a bot"}});
        assert!(youtube_formats(&bad).unwrap_err().to_string().contains("not a bot"));
    }
}
