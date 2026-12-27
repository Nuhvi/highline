//! Local web interface for the routing/bootstrap simulation.
//!
//! Run with:
//!
//! ```sh
//! cargo run --release --example web_sim --features harness
//! ```
//!
//! The dev profile also builds hot simulator/key-grinding dependencies with
//! optimization, but release mode is still the fastest option for large runs.
//!
//! Then open <http://127.0.0.1:8080> for routing or
//! <http://127.0.0.1:8080/trust> for trust growth. The server serves the HTML,
//! CSS, and JavaScript frontend from `web/`, reloads it in open tabs when those
//! files change, and computes simulations on demand. No external web framework
//! or CDN is used.

use std::collections::{BTreeMap, VecDeque};
use std::env;
use std::error::Error;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use highline::core::routing::RoutingChange;
use highline::core::{
    Command, CoreSnapshot, DEFAULT_ALPHA, Decision, DialId, DialResult, Effect, Input, Observation,
    QueryId, QuerySnapshot, RequestId, RequestIgnoreReason, RequestKind, ResponseKind, SessionId,
    SessionOrigin, StaleObservation, TimerId,
};
use highline::harness::attack;
use highline::harness::preview::query_preview_in_world;
use highline::harness::scenario::{
    self, AttackParams, MaintenancePoll, Scenario, ScenarioConfig, ScenarioKind, sweep_convergence,
};
use highline::harness::sim::{ActorId, TraceRecord, World, WorldCheckpoint};
use highline::{Distance, EndpointId, Target};
use serde::Serialize;

const WEB_ASSET_FILES: [&str; 6] = [
    "index.html",
    "app.js",
    "style.css",
    "trust.html",
    "trust.js",
    "trust.css",
];

const DEFAULT_PORT: u16 = 8080;
const MIN_NODES: usize = 2;
const MAX_NODES: usize = 200;
const DEFAULT_K: usize = 8;
const MAX_K: usize = 64;
const MAX_ALPHA: usize = 64;
const MAX_STORED_RUNS: usize = 4;
const MAX_CACHED_SIMULATIONS: usize = 12;
const MAX_SWEEP_RUNS: usize = 16;
const MAX_SYBILS: usize = attack::MAX_TARGET_ECLIPSE_SYBILS;
const MAX_ATTACK_BUCKETS: usize = 8;
const MAX_ACTORS: usize = 2048;
const DEFAULT_MAINTENANCE_MINUTES: u64 = 20;
const MAX_MAINTENANCE_MINUTES: u64 = 24 * 60;
const PREVIEW_CHECKPOINT_INTERVAL: usize = 2_000;

struct SimulationResponse {
    run_id: u64,
    config: SimConfig,
    metrics: SimMetrics,
    actors: Vec<WebActor>,
    initial_nodes: Vec<WebNode>,
    /// Already-serialized comma-separated JSON objects for the `frames` array.
    frames_json: Vec<u8>,
    settled: bool,
    /// Full attack report for the Sybil scenarios; `None` otherwise.
    attack: Option<serde_json::Value>,
}

impl SimulationResponse {
    fn write_json<W: Write>(self, out: &mut W) -> Result<(), Box<dyn Error>> {
        out.write_all(b"{\"run_id\":")?;
        serde_json::to_writer(&mut *out, &self.run_id)?;
        out.write_all(b",\"config\":")?;
        serde_json::to_writer(&mut *out, &self.config)?;
        out.write_all(b",\"metrics\":")?;
        serde_json::to_writer(&mut *out, &self.metrics)?;
        out.write_all(b",\"actors\":")?;
        serde_json::to_writer(&mut *out, &self.actors)?;
        out.write_all(b",\"initial_nodes\":")?;
        serde_json::to_writer(&mut *out, &self.initial_nodes)?;
        out.write_all(b",\"frames\":[")?;
        out.write_all(&self.frames_json)?;
        out.write_all(b"],\"settled\":")?;
        serde_json::to_writer(&mut *out, &self.settled)?;
        out.write_all(b",\"attack\":")?;
        serde_json::to_writer(&mut *out, &self.attack)?;
        out.write_all(b"}")?;
        Ok(())
    }
}

#[derive(Serialize)]
struct SimMetrics {
    find_node_queries: usize,
    mean_recall: f64,
    worst_run_recall: f64,
    top_correct_fraction: f64,
    sweep_runs: usize,
    sweep_seeds: Vec<u64>,
    all_settled: bool,
    invariant_violations: usize,
}

#[derive(Serialize)]
struct SimConfig {
    scenario: String,
    nodes: usize,
    seeds: usize,
    /// Base one-way delay in milliseconds.
    latency: u64,
    /// Extra reply delay in milliseconds.
    reply_delay: u64,
    /// Maximum random delivery jitter in milliseconds.
    jitter: u64,
    schedule_seed: u64,
    loss_per_mille: u16,
    duplicate_per_mille: u16,
    sweep_runs: usize,
    k: usize,
    alpha: usize,
    /// Actor-side `Command::Maintain` polling duration in virtual minutes.
    maintenance_minutes: u64,
    /// Actor-side `Command::Maintain` polling was enabled.
    maintenance: bool,
}

#[derive(Serialize)]
struct WebActor {
    actor: u64,
    label: String,
    identity: EndpointId,
    /// Online state before the first recorded event.
    online: bool,
    /// Initial seed node, online at time zero.
    seed: bool,
    /// `member`, `sybil`, `victim`, or `newcomer`.
    role: String,
}

#[derive(Serialize)]
struct WebFrame {
    /// Trace record with simulated endpoint IDs replaced by short node labels
    /// and durations folded to compact display strings.
    record: CompactRecord,
    /// Only the parts of the touched actor's node state that changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    node: Option<WebNodeDelta>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    online_added: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    online_removed: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct WebNodeDelta {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    buckets: Vec<WebBucket>,
    /// Outer `None` = unchanged, `Some(None)` = query cleared.
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<Option<WebQuery>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sessions: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dials: Option<usize>,
    /// Outer `None` = unchanged, `Some(None)` = estimator cleared.
    #[serde(skip_serializing_if = "Option::is_none")]
    estimator: Option<Option<WebEstimator>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct WebEstimator {
    /// Conservative secure-selection radius E[D_k], encoded as hex distance.
    radius: Distance,
    /// Robust DHT size estimate.
    dht_size: u64,
    /// Relative standard deviation of the DHT size estimate in basis points.
    dht_size_std_dev_bps: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct WebNode {
    actor: u64,
    revision: u64,
    buckets: Vec<WebBucket>,
    query: Option<WebQuery>,
    sessions: usize,
    dials: usize,
    estimator: Option<WebEstimator>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct WebBucket {
    index: u8,
    entries: Vec<WebRoute>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct WebRoute(String, String);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct WebQuery {
    target: String,
    candidates: Vec<String>,
    requested: Vec<String>,
    failed: Vec<String>,
    in_flight: usize,
}

#[derive(Serialize)]
struct CompactRecord {
    id: u64,
    cause: Option<u64>,
    at: String,
    actor: u64,
    revision: u64,
    input: CompactInput,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    effects: Vec<CompactEffect>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    decisions: Vec<CompactDecision>,
}

#[derive(Serialize)]
enum CompactInput {
    Command(CompactCommand),
    Observation(CompactObservation),
}

#[derive(Serialize)]
enum CompactCommand {
    Connect { peer: String },
    FindNode { target: String },
    Bootstrap { seeds: Vec<String> },
    Maintain,
}

#[derive(Serialize)]
enum CompactObservation {
    DialFinished {
        dial: DialId,
        result: DialResult,
    },
    InboundSessionConfirmed {
        peer: String,
    },
    RequestReceived {
        request: RequestId,
        from: String,
        kind: CompactRequestKind,
    },
    ResponseReceived {
        request: RequestId,
        from: String,
        kind: CompactResponseKind,
    },
    TimerFired {
        timer: TimerId,
    },
}

#[derive(Serialize)]
enum CompactRequestKind {
    Ping,
    FindNode { target: String },
}

#[derive(Serialize)]
enum CompactResponseKind {
    Ping,
    FindNode { contacts: Vec<String> },
}

#[derive(Serialize)]
enum CompactEffect {
    Dial {
        dial: DialId,
        peer: String,
    },
    CancelDial {
        dial: DialId,
    },
    ScheduleTimer {
        timer: TimerId,
        at: String,
    },
    CancelTimer {
        timer: TimerId,
    },
    SendRequest {
        request: RequestId,
        to: String,
        kind: CompactRequestKind,
    },
    SendResponse {
        request: RequestId,
        to: String,
        kind: CompactResponseKind,
    },
}

#[derive(Serialize)]
enum CompactDecision {
    DialStarted {
        dial: DialId,
        peer: String,
    },
    DialFailed {
        dial: DialId,
        peer: String,
    },
    DialTimedOut {
        dial: DialId,
        peer: String,
    },
    SessionEstablished {
        session: SessionId,
        peer: String,
        origin: SessionOrigin,
    },
    SessionRefreshed {
        session: SessionId,
        peer: String,
        origin: SessionOrigin,
    },
    Routing(CompactRoutingChange),
    QueryStarted {
        query: QueryId,
        target: String,
        seeds: usize,
    },
    BucketRefreshStarted {
        bucket: u8,
        query: QueryId,
        target: String,
    },
    RequestStarted {
        request: RequestId,
        peer: String,
        kind: CompactRequestKind,
    },
    RequestAnswered {
        request: RequestId,
        from: String,
        kind: CompactRequestKind,
        contacts: usize,
    },
    RequestCompleted {
        request: RequestId,
        from: String,
        kind: CompactRequestKind,
        contacts: usize,
    },
    RequestTimedOut {
        query: Option<QueryId>,
        request: RequestId,
        peer: String,
    },
    RequestIgnored {
        request: RequestId,
        from: String,
        reason: RequestIgnoreReason,
    },
    QueryCompleted {
        query: QueryId,
        target: String,
        closest: Vec<CompactClosestNode>,
    },
    StaleObservationIgnored {
        observation: StaleObservation,
    },
}

#[derive(Serialize)]
enum CompactRoutingChange {
    Inserted {
        id: String,
        bucket: u8,
    },
    Refreshed {
        id: String,
        bucket: u8,
        last_seen: String,
    },
    Removed {
        id: String,
        bucket: u8,
    },
    Replaced {
        id: String,
        bucket: u8,
        evicted: String,
    },
    SelfIgnored,
    BucketFull {
        id: String,
        bucket: u8,
    },
}

#[derive(Serialize)]
struct CompactClosestNode {
    id: String,
    distance: String,
}

#[derive(Clone)]
struct StoredActor {
    actor: u64,
    identity: EndpointId,
}

struct StoredRun {
    frame_count: usize,
    by_actor: BTreeMap<u64, StoredActor>,
    by_identity: BTreeMap<EndpointId, u64>,
    actor_ids: BTreeMap<u64, ActorId>,
    labels: BTreeMap<EndpointId, String>,
    labels_hex: BTreeMap<String, String>,
    /// Resumable state snapshots before selected frame indices.
    checkpoints: Vec<(usize, WorldCheckpoint)>,
    /// Online state before the first frame, keyed by actor number.
    initial_online: BTreeMap<u64, bool>,
    /// Per-actor online/offline transitions keyed by frame index.
    online_changes: BTreeMap<u64, Vec<(usize, bool)>>,
}

impl StoredRun {
    fn actor_online_at(&self, actor: u64, frame: usize) -> bool {
        let mut online = self.initial_online.get(&actor).copied().unwrap_or(false);
        if let Some(changes) = self.online_changes.get(&actor) {
            let position = changes.partition_point(|(index, _)| *index <= frame);
            if let Some((_, state)) = position.checked_sub(1).and_then(|index| changes.get(index)) {
                online = *state;
            }
        }
        online
    }
}

struct CachedSimulation {
    key: String,
    run_id: u64,
    body: Arc<Vec<u8>>,
}

#[derive(Default)]
struct RunStore {
    next_id: u64,
    runs: BTreeMap<u64, StoredRun>,
    simulations: VecDeque<CachedSimulation>,
}

impl RunStore {
    fn insert(&mut self, run: StoredRun) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.runs.insert(id, run);
        while self.runs.len() > MAX_STORED_RUNS {
            let oldest = *self.runs.keys().next().expect("store is not empty");
            self.runs.remove(&oldest);
            self.simulations.retain(|entry| entry.run_id != oldest);
        }
        id
    }

    fn cached(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        self.simulations
            .iter()
            .find(|entry| entry.key == key && self.runs.contains_key(&entry.run_id))
            .map(|entry| entry.body.clone())
    }

    fn cache(&mut self, key: String, run_id: u64, body: Arc<Vec<u8>>) {
        self.simulations.retain(|entry| entry.key != key);
        self.simulations
            .push_back(CachedSimulation { key, run_id, body });
        while self.simulations.len() > MAX_CACHED_SIMULATIONS {
            self.simulations.pop_front();
        }
    }
}

fn gzip_decompress(bytes: &[u8]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut decoder = GzDecoder::new(bytes);
    let mut decoded = Vec::new();
    decoder.read_to_end(&mut decoded)?;
    Ok(decoded)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameDetailResponse {
    record: CompactRecord,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewResponse {
    target_hex: String,
    bucket_size: usize,
    alpha: usize,
    rounds: usize,
    initial: Vec<PreviewFinal>,
    initial_known: usize,
    #[serde(rename = "final")]
    final_nodes: Vec<PreviewFinal>,
    seen: Vec<PreviewFinal>,
    path: Vec<PreviewStep>,
    neighbors: BTreeMap<u64, Vec<u64>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewFinal {
    actor: u64,
    distance: String,
    discovered_by: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewStep {
    actor: u64,
    distance: String,
    discovered_by: Option<u64>,
    discovered: Vec<u64>,
    round: usize,
}

fn main() -> Result<(), Box<dyn Error>> {
    let port = parse_port();
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    println!("Highline routing simulation: http://127.0.0.1:{port}");
    println!("Press Ctrl-C to stop.");

    let store = Arc::new(Mutex::new(RunStore::default()));
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let store = Arc::clone(&store);
                thread::spawn(move || {
                    if let Err(error) = handle_connection(stream, &store) {
                        eprintln!("request failed: {error}");
                    }
                });
            }
            Err(error) => eprintln!("accept failed: {error}"),
        }
    }
    Ok(())
}

fn parse_port() -> u16 {
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--port" {
            if let Some(value) = args.next() {
                match value.parse() {
                    Ok(port) => return port,
                    Err(_) => eprintln!("invalid --port value {value:?}; using {DEFAULT_PORT}"),
                }
            }
        } else if let Some(value) = arg.strip_prefix("--port=") {
            match value.parse() {
                Ok(port) => return port,
                Err(_) => eprintln!("invalid --port value {value:?}; using {DEFAULT_PORT}"),
            }
        }
    }
    env::var("PORT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

fn handle_connection(
    mut stream: TcpStream,
    store: &Arc<Mutex<RunStore>>,
) -> Result<(), Box<dyn Error>> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..read]);
        if request.windows(4).any(|window| window == b"\r\n\r\n") || request.len() > 16 * 1024 {
            break;
        }
    }

    let text = String::from_utf8_lossy(&request);
    let accepts_gzip = accepts_gzip(&text);
    let line = text.lines().next().unwrap_or_default();
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or("/");
    if method != "GET" {
        return respond(
            &mut stream,
            405,
            "Method Not Allowed",
            "application/json; charset=utf-8",
            br#"{"error":"only GET is supported"}"#,
        );
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    match path {
        "/" => serve_web_html(&mut stream, "index.html"),
        "/app.js" => serve_web_asset(&mut stream, "app.js", "text/javascript; charset=utf-8"),
        "/style.css" => serve_web_asset(&mut stream, "style.css", "text/css; charset=utf-8"),
        "/trust" | "/trust/" | "/trust.html" => serve_web_html(&mut stream, "trust.html"),
        "/trust.js" => serve_web_asset(&mut stream, "trust.js", "text/javascript; charset=utf-8"),
        "/trust.css" => serve_web_asset(&mut stream, "trust.css", "text/css; charset=utf-8"),
        "/__web-version" => {
            let version = web_version();
            respond(
                &mut stream,
                200,
                "OK",
                "text/plain; charset=utf-8",
                version.as_bytes(),
            )
        }
        "/api/simulate" => match simulation_from_query(query, store) {
            Ok(body) => {
                if accepts_gzip {
                    respond_encoded(
                        &mut stream,
                        200,
                        "OK",
                        "application/json; charset=utf-8",
                        Some("gzip"),
                        &body,
                    )
                } else {
                    match gzip_decompress(&body) {
                        Ok(decoded) => respond(
                            &mut stream,
                            200,
                            "OK",
                            "application/json; charset=utf-8",
                            &decoded,
                        ),
                        Err(error) => {
                            let body =
                                serde_json::json!({ "error": error.to_string() }).to_string();
                            respond(
                                &mut stream,
                                500,
                                "Internal Server Error",
                                "application/json; charset=utf-8",
                                body.as_bytes(),
                            )
                        }
                    }
                }
            }
            Err(message) => {
                let body = serde_json::json!({ "error": message }).to_string();
                respond(
                    &mut stream,
                    400,
                    "Bad Request",
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
        },
        "/api/frame" => match frame_from_query(query, store) {
            Ok(response) => respond_json(&mut stream, 200, "OK", &response),
            Err(message) => {
                let body = serde_json::json!({ "error": message }).to_string();
                respond(
                    &mut stream,
                    400,
                    "Bad Request",
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
        },
        "/api/preview" => match preview_from_query(query, store) {
            Ok(response) => respond_json(&mut stream, 200, "OK", &response),
            Err(message) => {
                let body = serde_json::json!({ "error": message }).to_string();
                respond(
                    &mut stream,
                    400,
                    "Bad Request",
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                )
            }
        },
        _ => respond(
            &mut stream,
            404,
            "Not Found",
            "text/plain; charset=utf-8",
            b"not found",
        ),
    }
}

fn web_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("web")
}

fn web_version() -> String {
    let mut version = String::new();
    for filename in WEB_ASSET_FILES {
        let path = web_root().join(filename);
        match std::fs::metadata(&path) {
            Ok(metadata) => {
                let modified_nanos = metadata
                    .modified()
                    .ok()
                    .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos())
                    .unwrap_or(0);
                version.push_str(&format!("{filename}:{modified_nanos}:{};", metadata.len()));
            }
            Err(_) => {
                version.push_str(filename);
                version.push_str(":missing;");
            }
        }
    }
    version
}

fn serve_web_asset(
    stream: &mut TcpStream,
    filename: &str,
    content_type: &str,
) -> Result<(), Box<dyn Error>> {
    match std::fs::read(web_root().join(filename)) {
        Ok(body) => respond(stream, 200, "OK", content_type, &body),
        Err(error) => respond_web_error(stream, filename, &error),
    }
}

fn serve_web_html(stream: &mut TcpStream, filename: &str) -> Result<(), Box<dyn Error>> {
    match std::fs::read_to_string(web_root().join(filename)) {
        Ok(html) => {
            let body = inject_live_reload(&html, &web_version());
            respond(
                stream,
                200,
                "OK",
                "text/html; charset=utf-8",
                body.as_bytes(),
            )
        }
        Err(error) => respond_web_error(stream, filename, &error),
    }
}

fn respond_web_error(
    stream: &mut TcpStream,
    filename: &str,
    error: &std::io::Error,
) -> Result<(), Box<dyn Error>> {
    let message = format!("failed to read web/{filename}: {error}");
    respond(
        stream,
        500,
        "Internal Server Error",
        "text/plain; charset=utf-8",
        message.as_bytes(),
    )
}

fn inject_live_reload(html: &str, version: &str) -> String {
    let script = format!(
        r#"<script>
(() => {{
  const initial = "{version}";
  async function poll() {{
    try {{
      const response = await fetch("/__web-version", {{ cache: "no-store" }});
      if (!response.ok) return;
      if ((await response.text()) !== initial) location.reload();
    }} catch (_) {{}}
  }}
  poll();
  setInterval(poll, 350);
}})();
</script>
"#
    );
    match html.rfind("</body>") {
        Some(index) => format!("{}{}{}", &html[..index], script, &html[index..]),
        None => format!("{html}{script}"),
    }
}

fn accepts_gzip(request: &str) -> bool {
    request.lines().any(|line| {
        let Some((name, value)) = line.split_once(':') else {
            return false;
        };
        name.eq_ignore_ascii_case("accept-encoding")
            && value.split(',').any(|part| {
                part.trim()
                    .split(';')
                    .next()
                    .is_some_and(|encoding| encoding.eq_ignore_ascii_case("gzip"))
            })
    })
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), Box<dyn Error>> {
    respond_encoded(stream, status, reason, content_type, None, body)
}

fn respond_encoded(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    content_encoding: Option<&str>,
    body: &[u8],
) -> Result<(), Box<dyn Error>> {
    let encoding = content_encoding
        .map(|value| format!("Content-Encoding: {value}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\n{encoding}Vary: Accept-Encoding\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn respond_json<T: Serialize>(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    value: &T,
) -> Result<(), Box<dyn Error>> {
    match serde_json::to_vec(value) {
        Ok(body) => respond(
            stream,
            status,
            reason,
            "application/json; charset=utf-8",
            &body,
        ),
        Err(error) => {
            let body = serde_json::json!({ "error": error.to_string() }).to_string();
            respond(
                stream,
                500,
                "Internal Server Error",
                "application/json; charset=utf-8",
                body.as_bytes(),
            )
        }
    }
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|part| {
        let (name, value) = part.split_once('=')?;
        (name == key).then_some(value)
    })
}

fn query_number<T>(query: &str, key: &str, default: T) -> Result<T, String>
where
    T: std::str::FromStr,
{
    match query_value(query, key) {
        Some(value) => value
            .parse()
            .map_err(|_| format!("invalid {key}: {value:?}")),
        None => Ok(default),
    }
}

fn canonical_simulation_query(query: &str) -> String {
    let mut parts: Vec<&str> = query
        .split('&')
        .filter(|part| !part.is_empty() && !part.starts_with("maintenance="))
        .collect();
    parts.sort_unstable();
    parts.join("&")
}

fn simulation_from_query(query: &str, store: &Mutex<RunStore>) -> Result<Arc<Vec<u8>>, String> {
    let cache_key = canonical_simulation_query(query);
    {
        let store = store
            .lock()
            .map_err(|_| "simulation store lock poisoned".to_string())?;
        if let Some(body) = store.cached(&cache_key) {
            return Ok(body);
        }
    }
    let kind_name = query_value(query, "scenario").unwrap_or("bootstrap");
    let kind =
        ScenarioKind::parse(kind_name).ok_or_else(|| format!("unknown scenario {kind_name:?}"))?;
    let nodes: usize = query_number(query, "nodes", 12)?;
    let seeds: usize = query_number(query, "seeds", 2)?;
    let latency: u64 = query_number(query, "latency", 5)?;
    let reply_delay: u64 = query_number(query, "reply_delay", 0)?;
    let jitter: u64 = query_number(query, "jitter", 0)?;
    let schedule_seed: u64 = query_number(query, "schedule_seed", 0)?;
    let loss_per_mille: u16 = query_number(query, "loss_per_mille", 0)?;
    let duplicate_per_mille: u16 = query_number(query, "duplicate_per_mille", 0)?;
    let sweep_runs: usize = query_number(query, "sweep_runs", 1)?;
    let k: usize = query_number(query, "k", DEFAULT_K)?;
    let alpha: usize = query_number(query, "alpha", DEFAULT_ALPHA)?;
    let maintenance_minutes: u64 =
        query_number(query, "maintenance_minutes", DEFAULT_MAINTENANCE_MINUTES)?;

    if !(MIN_NODES..=MAX_NODES).contains(&nodes) {
        return Err(format!("nodes must be between {MIN_NODES} and {MAX_NODES}"));
    }
    if !kind.is_attack() && (seeds == 0 || seeds >= nodes) {
        return Err("seeds must be at least 1 and smaller than nodes".to_string());
    }
    if latency == 0 || latency > 1000 {
        return Err("latency must be between 1 and 1000".to_string());
    }
    if reply_delay > 1000 {
        return Err("reply delay must be between 0 and 1000".to_string());
    }
    if jitter > 1000 {
        return Err("jitter must be between 0 and 1000".to_string());
    }
    if loss_per_mille > 1000 {
        return Err("loss must be at most 1000 per mille (100%)".to_string());
    }
    if duplicate_per_mille > 1000 {
        return Err("duplication must be at most 1000 per mille (100%)".to_string());
    }
    if !(1..=MAX_SWEEP_RUNS).contains(&sweep_runs) {
        return Err(format!("sweep_runs must be between 1 and {MAX_SWEEP_RUNS}"));
    }
    if k == 0 || k > MAX_K {
        return Err(format!("k must be between 1 and {MAX_K}"));
    }
    if alpha == 0 || alpha > MAX_ALPHA {
        return Err(format!("alpha must be between 1 and {MAX_ALPHA}"));
    }
    if maintenance_minutes > MAX_MAINTENANCE_MINUTES {
        return Err(format!(
            "maintenance_minutes must be between 0 and {MAX_MAINTENANCE_MINUTES}"
        ));
    }
    let mut config = ScenarioConfig::new(kind, nodes, seeds);
    config.latency = Duration::from_millis(latency);
    config.reply_delay = Duration::from_millis(reply_delay);
    config.jitter = Duration::from_millis(jitter);
    config.schedule_seed = schedule_seed;
    config.loss_per_mille = loss_per_mille;
    config.duplicate_per_mille = duplicate_per_mille;
    config.sweep_runs = sweep_runs;
    config.request_timeout = Duration::from_millis(100);
    config.k = k;
    config.alpha = alpha;
    // Polling at the actual ping interval avoids dozens of no-op Maintain
    // commands per actor in the simulation.
    config.maintenance_poll = (maintenance_minutes > 0).then_some(MaintenancePoll {
        interval: Duration::from_secs(5 * 60),
        until: Duration::from_secs(maintenance_minutes.saturating_mul(60)),
    });
    if kind.is_attack() {
        let sybils: usize =
            query_number(query, "sybils", attack::minimum_target_eclipse_sybils(k))?;
        let buckets: usize = query_number(query, "buckets", 6)?;
        match kind {
            ScenarioKind::VerticalTargetEclipse | ScenarioKind::VerticalTargetEclipseNaive => {
                if sybils < attack::minimum_target_eclipse_sybils(k) {
                    return Err(format!(
                        "sybils must be greater than 4 * K (minimum {})",
                        attack::minimum_target_eclipse_sybils(k)
                    ));
                }
                if sybils > MAX_SYBILS {
                    return Err(format!("sybils must be at most {MAX_SYBILS}"));
                }
                if nodes + sybils > MAX_ACTORS {
                    return Err(format!("attack actors must be at most {MAX_ACTORS}"));
                }
                config.attack = Some(AttackParams::TargetEclipse { sybils });
            }
            ScenarioKind::VerticalBucketSaturation => {
                if !(1..=MAX_ATTACK_BUCKETS).contains(&buckets) {
                    return Err(format!(
                        "buckets must be between 1 and {MAX_ATTACK_BUCKETS}"
                    ));
                }
                let actors = 1usize
                    .saturating_add(nodes)
                    .saturating_add(k.saturating_mul(buckets));
                if actors > MAX_ACTORS {
                    return Err(format!("attack actors must be at most {MAX_ACTORS}"));
                }
                config.attack = Some(AttackParams::BucketSaturation {
                    bucket_count: buckets,
                });
            }
            _ => unreachable!(),
        }
        // Attack scenarios use the deterministic transport model and feed the
        // generic jitter/loss knobs from the form are intentionally ignored.
        config.jitter = Duration::ZERO;
        config.reply_delay = Duration::ZERO;
        config.loss_per_mille = 0;
        config.duplicate_per_mille = 0;
        config.schedule_seed = 0;
        config.sweep_runs = 1;
    }
    let (mut response, stored) = run_simulation(config).map_err(|error| error.to_string())?;
    let mut store = store
        .lock()
        .map_err(|_| "simulation store lock poisoned".to_string())?;
    let run_id = store.insert(stored);
    response.run_id = run_id;
    let mut encoder = GzEncoder::new(Vec::new(), Compression::new(3));
    response
        .write_json(&mut encoder)
        .map_err(|error| error.to_string())?;
    let compressed = encoder.finish().map_err(|error| error.to_string())?;
    let body = Arc::new(compressed);
    store.cache(cache_key, run_id, body.clone());
    Ok(body)
}

fn run_simulation(
    config: ScenarioConfig,
) -> Result<(SimulationResponse, StoredRun), Box<dyn Error>> {
    let kind = config.kind;
    let scenario = Scenario::build(kind, config);
    let mut run = scenario::start(&scenario)?;
    if !kind.is_attack() {
        run.world.disable_trace_history();
    }
    let actor_ids = run.actor_ids.clone();

    let labels: BTreeMap<EndpointId, String> = scenario
        .actors
        .iter()
        .map(|actor| (actor.identity, actor.label.clone()))
        .collect();
    let labels_hex: BTreeMap<String, String> = labels
        .iter()
        .map(|(id, label)| (id.to_string(), label.clone()))
        .collect();
    let stored_actors: Vec<StoredActor> = scenario
        .actors
        .iter()
        .enumerate()
        .map(|(index, actor)| StoredActor {
            actor: actor_ids[index].get(),
            identity: actor.identity,
        })
        .collect();
    let by_actor: BTreeMap<u64, StoredActor> = stored_actors
        .iter()
        .map(|actor| (actor.actor, actor.clone()))
        .collect();
    let by_identity: BTreeMap<EndpointId, u64> = stored_actors
        .iter()
        .map(|actor| (actor.identity, actor.actor))
        .collect();
    let actor_ids_by_value: BTreeMap<u64, ActorId> = actor_ids
        .iter()
        .map(|actor| (actor.get(), *actor))
        .collect();
    let actor_identity: BTreeMap<ActorId, EndpointId> = scenario
        .actors
        .iter()
        .enumerate()
        .map(|(index, actor)| (actor_ids[index], actor.identity))
        .collect();

    let mut initial_nodes = Vec::with_capacity(actor_ids.len());
    let mut tracker = NodeTracker::default();
    let mut initial_online: BTreeMap<u64, bool> = BTreeMap::new();
    let mut online_flags: BTreeMap<u64, bool> = BTreeMap::new();
    for (index, actor) in actor_ids.iter().enumerate() {
        let snapshot = run.world.core(*actor)?.snapshot();
        let node = convert_node(*actor, &snapshot, &labels);
        let actor_number = actor.get();
        tracker.record_initial(actor_number, &snapshot);
        let online = scenario.actors[index].initial_online;
        initial_online.insert(actor_number, online);
        online_flags.insert(actor_number, online);
        initial_nodes.push(node);
    }

    let mut frames_json = Vec::new();
    let mut frame_count = 0usize;
    let mut checkpoints: Vec<(usize, WorldCheckpoint)> = Vec::new();
    let mut online_changes: BTreeMap<u64, Vec<(usize, bool)>> = BTreeMap::new();
    let mut next_checkpoint = 0usize;
    let mut checkpoint_interval = PREVIEW_CHECKPOINT_INTERVAL;
    let max_checkpoints = (1200 / actor_ids.len().max(1)).clamp(4, 16);
    let mut completions = Vec::new();

    loop {
        let frame_index = frame_count;
        if frame_index >= next_checkpoint && run.world.has_pending_work() {
            let checkpoint = run.world.state_checkpoint();
            checkpoints.push((frame_index, checkpoint));
            next_checkpoint = frame_index.saturating_add(checkpoint_interval);
            if checkpoints.len() > max_checkpoints {
                let mut kept = Vec::with_capacity(checkpoints.len().div_ceil(2));
                for (index, checkpoint) in checkpoints.into_iter().enumerate() {
                    if index % 2 == 0 {
                        kept.push(checkpoint);
                    }
                }
                checkpoints = kept;
                checkpoint_interval = checkpoint_interval.saturating_mul(2);
                next_checkpoint = checkpoints
                    .last()
                    .map(|(index, _)| index.saturating_add(checkpoint_interval))
                    .unwrap_or(frame_index);
            }
        }
        let Some(record) = run.world.step() else {
            break;
        };
        scenario::collect_query_completions(&record, &actor_identity, &mut completions);

        let mut online_added = Vec::new();
        let mut online_removed = Vec::new();
        for (actor, online) in run.world.take_online_changes() {
            let actor_number = actor.get();
            let previous = online_flags.insert(actor_number, online).unwrap_or(!online);
            if previous != online {
                if online {
                    online_added.push(actor_number);
                } else {
                    online_removed.push(actor_number);
                }
                online_changes
                    .entry(actor_number)
                    .or_default()
                    .push((frame_index, online));
            }
        }

        let snapshot = run.world.core(record.actor)?.snapshot();
        let node = tracker.delta(record.actor.get(), snapshot, &labels);
        let trace = compact_trace(&record, &labels, &labels_hex, false);
        if frame_count > 0 {
            frames_json.push(b',');
        }
        serde_json::to_writer(
            &mut frames_json,
            &WebFrame {
                record: trace,
                node,
                online_added,
                online_removed,
            },
        )?;
        frame_count += 1;
    }
    if !run.world.violations().is_empty() {
        return Err(format!("invariant violations: {:#?}", run.world.violations()).into());
    }
    let attack = match scenario.kind {
        ScenarioKind::VerticalTargetEclipse | ScenarioKind::VerticalTargetEclipseNaive => {
            Some(serde_json::to_value(attack::analyze_target_eclipse(&run))?)
        }
        ScenarioKind::VerticalBucketSaturation => Some(serde_json::to_value(
            attack::analyze_bucket_saturation(&run),
        )?),
        _ => None,
    };

    let settled = run.world.is_quiescent();
    let actors: Vec<WebActor> = scenario
        .actors
        .iter()
        .enumerate()
        .map(|(index, actor)| {
            let actor_number = actor_ids[index].get();
            WebActor {
                actor: actor_number,
                label: actor.label.clone(),
                identity: actor.identity,
                online: initial_online.get(&actor_number).copied().unwrap_or(false),
                seed: actor.seed,
                role: actor.role.name().to_string(),
            }
        })
        .collect();

    let live = scenario::live_identities(&run.world, &actor_identity);
    let current_summary =
        scenario::measure_completions(&actor_identity, &live, scenario.config.k, completions, true);
    let sweep_supported = matches!(
        scenario.kind,
        ScenarioKind::QuerySweep | ScenarioKind::ChurnRejoin
    );
    let metrics = if sweep_supported && scenario.config.sweep_runs > 1 {
        let extra_seeds: Vec<u64> = (1..scenario.config.sweep_runs)
            .map(|offset| scenario.config.schedule_seed.wrapping_add(offset as u64))
            .collect();
        let report = sweep_convergence(&scenario.config, &extra_seeds)?;
        let current_queries = current_summary.queries.len();
        let current_mean = if current_queries == 0 {
            0.0
        } else {
            current_summary.mean_recall
        };
        let current_top = if current_queries == 0 {
            0.0
        } else {
            current_summary.top_correct_fraction
        };
        let total_queries = current_queries + report.queries;
        let mean_recall = if total_queries == 0 {
            0.0
        } else {
            (current_mean * current_queries as f64 + report.mean_recall * report.queries as f64)
                / total_queries as f64
        };
        let top_correct_fraction = if total_queries == 0 {
            0.0
        } else {
            (current_top * current_queries as f64
                + report.top_correct_fraction * report.queries as f64)
                / total_queries as f64
        };
        let sweep_seeds: Vec<u64> = std::iter::once(scenario.config.schedule_seed)
            .chain(extra_seeds)
            .collect();
        SimMetrics {
            find_node_queries: total_queries,
            mean_recall,
            worst_run_recall: current_mean.min(report.worst_run_recall),
            top_correct_fraction,
            sweep_runs: 1 + report.runs.len(),
            sweep_seeds,
            all_settled: settled && report.all_settled,
            invariant_violations: run.world.violations().len() + report.invariant_violations,
        }
    } else {
        SimMetrics {
            find_node_queries: current_summary.queries.len(),
            mean_recall: current_summary.mean_recall,
            worst_run_recall: current_summary.mean_recall,
            top_correct_fraction: current_summary.top_correct_fraction,
            sweep_runs: 1,
            sweep_seeds: vec![scenario.config.schedule_seed],
            all_settled: settled,
            invariant_violations: run.world.violations().len(),
        }
    };

    Ok((
        SimulationResponse {
            run_id: 0,
            config: SimConfig {
                scenario: kind.name().to_string(),
                nodes: scenario.actors.len(),
                seeds: scenario.config.seeds,
                latency: millis(scenario.config.latency),
                reply_delay: millis(scenario.config.reply_delay),
                jitter: millis(scenario.config.jitter),
                schedule_seed: scenario.config.schedule_seed,
                loss_per_mille: scenario.config.loss_per_mille,
                duplicate_per_mille: scenario.config.duplicate_per_mille,
                sweep_runs: scenario.config.sweep_runs,
                k: scenario.config.k,
                alpha: scenario.config.alpha,
                maintenance_minutes: scenario
                    .config
                    .maintenance_poll
                    .map_or(0, |poll| poll.until.as_secs() / 60),
                maintenance: scenario.config.maintenance_poll.is_some(),
            },
            metrics,
            actors,
            initial_nodes,
            frames_json,
            settled,
            attack,
        },
        StoredRun {
            frame_count,
            by_actor,
            by_identity,
            actor_ids: actor_ids_by_value,
            labels,
            labels_hex,
            checkpoints,
            initial_online,
            online_changes,
        },
    ))
}

fn query_required<'a>(query: &'a str, key: &str) -> Result<&'a str, String> {
    query_value(query, key).ok_or_else(|| format!("missing {key}"))
}

fn query_parsed<T>(query: &str, key: &str) -> Result<T, String>
where
    T: std::str::FromStr,
{
    let value = query_required(query, key)?;
    value
        .parse()
        .map_err(|_| format!("invalid {key}: {value:?}"))
}

fn millis(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

fn frame_from_query(query: &str, store: &Mutex<RunStore>) -> Result<FrameDetailResponse, String> {
    let run_id: u64 = query_parsed(query, "run")?;
    let frame: usize = query_parsed(query, "frame")?;
    let (checkpoint, checkpoint_index, labels, labels_hex) = {
        let store = store
            .lock()
            .map_err(|_| "simulation store lock poisoned".to_string())?;
        let run = store
            .runs
            .get(&run_id)
            .ok_or_else(|| "simulation run expired; run the simulation again".to_string())?;
        if frame >= run.frame_count {
            return Err(format!("frame {frame} is outside this simulation run"));
        }
        let checkpoint_position = run
            .checkpoints
            .partition_point(|(index, _)| *index <= frame);
        let (checkpoint_index, checkpoint) = run
            .checkpoints
            .get(checkpoint_position.saturating_sub(1))
            .cloned()
            .ok_or_else(|| "no checkpoint is available for this run".to_string())?;
        (
            checkpoint,
            checkpoint_index,
            run.labels.clone(),
            run.labels_hex.clone(),
        )
    };
    let mut world = World::from_checkpoint(checkpoint);
    world.disable_invariant_checks();
    world.disable_trace_history();
    let mut target_record = None;
    for step_index in checkpoint_index..=frame {
        let Some(record) = world.step() else {
            return Err(format!("frame {frame} is outside this simulation run"));
        };
        if step_index == frame {
            target_record = Some(record);
        }
    }
    let record = target_record.ok_or_else(|| format!("frame {frame} is unavailable"))?;
    Ok(FrameDetailResponse {
        record: compact_trace(&record, &labels, &labels_hex, true),
    })
}

fn preview_from_query(query: &str, store: &Mutex<RunStore>) -> Result<PreviewResponse, String> {
    let run_id: u64 = query_parsed(query, "run")?;
    let frame: usize = query_parsed(query, "frame")?;
    let source: u64 = query_parsed(query, "source")?;
    let target_text = query_required(query, "target")?;
    let target: Target = target_text
        .strip_prefix("0x")
        .unwrap_or(target_text)
        .parse()
        .map_err(|_| "invalid target: expected 64 hex characters".to_string())?;

    let (source_identity, source_actor, checkpoint, checkpoint_index, by_identity) = {
        let store = store
            .lock()
            .map_err(|_| "simulation store lock poisoned".to_string())?;
        let run = store
            .runs
            .get(&run_id)
            .ok_or_else(|| "simulation run expired; run the simulation again".to_string())?;
        if frame >= run.frame_count {
            return Err(format!("frame {frame} is outside this simulation run"));
        }
        let source_actor = run
            .by_actor
            .get(&source)
            .ok_or_else(|| format!("unknown source actor {source}"))?;
        if !run.actor_online_at(source, frame) {
            return Err("source actor is offline at this frame".to_string());
        }
        let checkpoint_position = run
            .checkpoints
            .partition_point(|(index, _)| *index <= frame);
        let (checkpoint_index, checkpoint) = run
            .checkpoints
            .get(checkpoint_position.saturating_sub(1))
            .cloned()
            .ok_or_else(|| "no preview checkpoint is available for this run".to_string())?;
        let actor = *run
            .actor_ids
            .get(&source)
            .ok_or_else(|| format!("unknown source actor {source}"))?;
        (
            source_actor.identity,
            actor,
            checkpoint,
            checkpoint_index,
            run.by_identity.clone(),
        )
    };

    let mut replay_world = World::from_checkpoint(checkpoint);
    replay_world.disable_invariant_checks();
    replay_world.disable_trace_history();
    for _ in checkpoint_index..=frame {
        if replay_world.step().is_none() {
            return Err(format!("frame {frame} is outside this simulation run"));
        }
    }
    if replay_world
        .core(source_actor)
        .map_err(|e| e.to_string())?
        .identity()
        != source_identity
    {
        return Err("source actor identity changed during replay".to_string());
    }
    let preview = query_preview_in_world(&mut replay_world, source_actor, target)
        .map_err(|e| e.to_string())?;
    let actor_id = |identity: EndpointId| -> Result<u64, String> {
        by_identity
            .get(&identity)
            .copied()
            .ok_or_else(|| "preview referenced an unknown node".to_string())
    };

    let initial = preview
        .initial
        .iter()
        .map(|entry| {
            Ok(PreviewFinal {
                actor: actor_id(entry.node)?,
                distance: entry.distance.to_string(),
                discovered_by: match entry.discovered_by {
                    Some(identity) => Some(actor_id(identity)?),
                    None => None,
                },
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let final_nodes = preview
        .final_nodes
        .iter()
        .map(|entry| {
            Ok(PreviewFinal {
                actor: actor_id(entry.node)?,
                distance: entry.distance.to_string(),
                discovered_by: match entry.discovered_by {
                    Some(identity) => Some(actor_id(identity)?),
                    None => None,
                },
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let seen = preview
        .seen
        .iter()
        .map(|entry| {
            Ok(PreviewFinal {
                actor: actor_id(entry.node)?,
                distance: entry.distance.to_string(),
                discovered_by: match entry.discovered_by {
                    Some(identity) => Some(actor_id(identity)?),
                    None => None,
                },
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let path = preview
        .path
        .iter()
        .map(|step| {
            Ok(PreviewStep {
                actor: actor_id(step.node)?,
                distance: step.distance.to_string(),
                discovered_by: match step.discovered_by {
                    Some(identity) => Some(actor_id(identity)?),
                    None => None,
                },
                discovered: step
                    .discovered
                    .iter()
                    .map(|identity| actor_id(*identity))
                    .collect::<Result<Vec<_>, _>>()?,
                round: step.round,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    let mut neighbors = BTreeMap::new();
    for (node, known) in &preview.neighbors {
        neighbors.insert(
            actor_id(*node)?,
            known
                .iter()
                .copied()
                .map(actor_id)
                .collect::<Result<Vec<_>, _>>()?,
        );
    }

    Ok(PreviewResponse {
        target_hex: preview.target.to_string(),
        bucket_size: preview.k,
        alpha: preview.alpha,
        rounds: preview.rounds,
        initial,
        initial_known: preview.initial_known,
        final_nodes,
        seen,
        path,
        neighbors,
    })
}

fn label_for(id: EndpointId, labels: &BTreeMap<EndpointId, String>) -> String {
    labels.get(&id).cloned().unwrap_or_else(|| {
        let text = id.to_string();
        text[..8.min(text.len())].to_string()
    })
}

fn identity_text(id: EndpointId, labels: &BTreeMap<EndpointId, String>) -> String {
    labels.get(&id).cloned().unwrap_or_else(|| id.to_string())
}

fn target_text(target: Target, labels_hex: &BTreeMap<String, String>) -> String {
    let text = target.to_string();
    labels_hex.get(&text).cloned().unwrap_or(text)
}

fn compact_trace(
    record: &TraceRecord,
    labels: &BTreeMap<EndpointId, String>,
    labels_hex: &BTreeMap<String, String>,
    include_details: bool,
) -> CompactRecord {
    let input = match &record.input {
        Input::Command(command) => CompactInput::Command(match command {
            Command::Connect { peer } => CompactCommand::Connect {
                peer: identity_text(peer.id, labels),
            },
            Command::FindNode { target } => CompactCommand::FindNode {
                target: target_text(*target, labels_hex),
            },
            Command::Bootstrap { seeds } => CompactCommand::Bootstrap {
                seeds: seeds
                    .iter()
                    .map(|seed| identity_text(seed.id, labels))
                    .collect(),
            },
            Command::Maintain => CompactCommand::Maintain,
        }),
        Input::Observation(observation) => CompactInput::Observation(match observation {
            Observation::DialFinished { dial, result } => CompactObservation::DialFinished {
                dial: *dial,
                result: result.clone(),
            },
            Observation::InboundSessionConfirmed { peer } => {
                CompactObservation::InboundSessionConfirmed {
                    peer: identity_text(peer.id, labels),
                }
            }
            Observation::RequestReceived {
                request,
                from,
                kind,
            } => CompactObservation::RequestReceived {
                request: *request,
                from: identity_text(from.id, labels),
                kind: compact_request_kind(kind, labels_hex),
            },
            Observation::ResponseReceived {
                request,
                from,
                kind,
            } => CompactObservation::ResponseReceived {
                request: *request,
                from: identity_text(from.id, labels),
                kind: compact_response_kind(kind, labels),
            },
            Observation::TimerFired { timer } => CompactObservation::TimerFired { timer: *timer },
        }),
    };

    let effects = if include_details {
        record
            .effects
            .iter()
            .map(|effect| match effect {
                Effect::Dial { dial, peer } => CompactEffect::Dial {
                    dial: *dial,
                    peer: identity_text(peer.id, labels),
                },
                Effect::CancelDial { dial } => CompactEffect::CancelDial { dial: *dial },
                Effect::ScheduleTimer { timer, at } => CompactEffect::ScheduleTimer {
                    timer: *timer,
                    at: duration_text(*at),
                },
                Effect::CancelTimer { timer } => CompactEffect::CancelTimer { timer: *timer },
                Effect::SendRequest { request, to, kind } => CompactEffect::SendRequest {
                    request: *request,
                    to: identity_text(to.id, labels),
                    kind: compact_request_kind(kind, labels_hex),
                },
                Effect::SendResponse { request, to, kind } => CompactEffect::SendResponse {
                    request: *request,
                    to: identity_text(to.id, labels),
                    kind: compact_response_kind(kind, labels),
                },
            })
            .collect()
    } else {
        Vec::new()
    };

    let decisions = if include_details {
        record
            .decisions
            .iter()
            .map(|decision| match decision {
                Decision::DialStarted { dial, peer } => CompactDecision::DialStarted {
                    dial: *dial,
                    peer: identity_text(peer.id, labels),
                },
                Decision::DialFailed { dial, peer } => CompactDecision::DialFailed {
                    dial: *dial,
                    peer: identity_text(peer.id, labels),
                },
                Decision::DialTimedOut { dial, peer } => CompactDecision::DialTimedOut {
                    dial: *dial,
                    peer: identity_text(peer.id, labels),
                },
                Decision::SessionEstablished {
                    session,
                    peer,
                    origin,
                } => CompactDecision::SessionEstablished {
                    session: *session,
                    peer: identity_text(peer.id, labels),
                    origin: *origin,
                },
                Decision::SessionRefreshed {
                    session,
                    peer,
                    origin,
                } => CompactDecision::SessionRefreshed {
                    session: *session,
                    peer: identity_text(peer.id, labels),
                    origin: *origin,
                },
                Decision::Routing(change) => {
                    CompactDecision::Routing(compact_routing_change(change, labels))
                }
                Decision::QueryStarted {
                    query,
                    target,
                    seeds,
                } => CompactDecision::QueryStarted {
                    query: *query,
                    target: target_text(*target, labels_hex),
                    seeds: *seeds,
                },
                Decision::BucketRefreshStarted {
                    bucket,
                    query,
                    target,
                } => CompactDecision::BucketRefreshStarted {
                    bucket: *bucket,
                    query: *query,
                    target: target_text(*target, labels_hex),
                },
                Decision::RequestStarted {
                    request,
                    peer,
                    kind,
                } => CompactDecision::RequestStarted {
                    request: *request,
                    peer: identity_text(*peer, labels),
                    kind: compact_request_kind(kind, labels_hex),
                },
                Decision::RequestAnswered {
                    request,
                    from,
                    kind,
                    contacts,
                } => CompactDecision::RequestAnswered {
                    request: *request,
                    from: identity_text(*from, labels),
                    kind: compact_request_kind(kind, labels_hex),
                    contacts: *contacts,
                },
                Decision::RequestCompleted {
                    request,
                    from,
                    kind,
                    contacts,
                } => CompactDecision::RequestCompleted {
                    request: *request,
                    from: identity_text(*from, labels),
                    kind: compact_request_kind(kind, labels_hex),
                    contacts: *contacts,
                },
                Decision::RequestTimedOut {
                    query,
                    request,
                    peer,
                } => CompactDecision::RequestTimedOut {
                    query: *query,
                    request: *request,
                    peer: identity_text(*peer, labels),
                },
                Decision::RequestIgnored {
                    request,
                    from,
                    reason,
                } => CompactDecision::RequestIgnored {
                    request: *request,
                    from: identity_text(*from, labels),
                    reason: *reason,
                },
                Decision::QueryCompleted {
                    query,
                    target,
                    closest,
                } => CompactDecision::QueryCompleted {
                    query: *query,
                    target: target_text(*target, labels_hex),
                    closest: closest
                        .iter()
                        .map(|node| CompactClosestNode {
                            id: identity_text(node.id, labels),
                            distance: node.distance.to_string(),
                        })
                        .collect(),
                },
                Decision::StaleObservationIgnored { observation } => {
                    CompactDecision::StaleObservationIgnored {
                        observation: *observation,
                    }
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    CompactRecord {
        id: record.id,
        cause: record.cause,
        at: duration_text(record.at),
        actor: record.actor.get(),
        revision: record.revision,
        input,
        effects,
        decisions,
    }
}

fn compact_request_kind(
    kind: &RequestKind,
    labels_hex: &BTreeMap<String, String>,
) -> CompactRequestKind {
    match kind {
        RequestKind::Ping => CompactRequestKind::Ping,
        RequestKind::FindNode { target } => CompactRequestKind::FindNode {
            target: target_text(*target, labels_hex),
        },
    }
}

fn compact_response_kind(
    kind: &ResponseKind,
    labels: &BTreeMap<EndpointId, String>,
) -> CompactResponseKind {
    match kind {
        ResponseKind::Ping => CompactResponseKind::Ping,
        ResponseKind::FindNode { contacts } => CompactResponseKind::FindNode {
            contacts: contacts
                .iter()
                .map(|contact| identity_text(contact.id, labels))
                .collect(),
        },
    }
}

fn compact_routing_change(
    change: &RoutingChange,
    labels: &BTreeMap<EndpointId, String>,
) -> CompactRoutingChange {
    match change {
        RoutingChange::Inserted { id, bucket } => CompactRoutingChange::Inserted {
            id: identity_text(*id, labels),
            bucket: *bucket,
        },
        RoutingChange::Refreshed {
            id,
            bucket,
            last_seen,
        } => CompactRoutingChange::Refreshed {
            id: identity_text(*id, labels),
            bucket: *bucket,
            last_seen: duration_text(*last_seen),
        },
        RoutingChange::Removed { id, bucket } => CompactRoutingChange::Removed {
            id: identity_text(*id, labels),
            bucket: *bucket,
        },
        RoutingChange::Replaced {
            id,
            bucket,
            evicted,
        } => CompactRoutingChange::Replaced {
            id: identity_text(*id, labels),
            bucket: *bucket,
            evicted: identity_text(*evicted, labels),
        },
        RoutingChange::SelfIgnored => CompactRoutingChange::SelfIgnored,
        RoutingChange::BucketFull { id, bucket } => CompactRoutingChange::BucketFull {
            id: identity_text(*id, labels),
            bucket: *bucket,
        },
    }
}

fn compact_duration(secs: u64, nanos: u64) -> String {
    let total_ms = secs as f64 * 1000.0 + nanos as f64 / 1_000_000.0;
    if total_ms == 0.0 {
        return "0 ms".to_string();
    }
    if total_ms >= 1000.0 {
        return format!("{} s", compact_number(total_ms / 1000.0));
    }
    if total_ms >= 1.0 {
        return format!("{} ms", compact_number(total_ms));
    }
    format!("{} µs", compact_number(total_ms * 1000.0))
}

fn compact_number(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn duration_text(duration: Duration) -> String {
    compact_duration(duration.as_secs(), u64::from(duration.subsec_nanos()))
}

#[derive(Default)]
struct NodeTracker {
    nodes: BTreeMap<u64, RawNode>,
}

struct RawNode {
    buckets: Vec<RawBucket>,
    query: Option<RawQuery>,
    sessions: usize,
    dials: usize,
    estimator: Option<WebEstimator>,
}

struct RawBucket {
    index: u8,
    entries: Vec<RawRoute>,
}

struct RawRoute {
    id: EndpointId,
    last_seen: Duration,
}

struct RawQuery {
    target: Target,
    candidates: Vec<EndpointId>,
    requested: Vec<EndpointId>,
    failed: Vec<EndpointId>,
    in_flight: usize,
}

impl RawQuery {
    fn from_snapshot(query: &QuerySnapshot) -> Self {
        Self {
            target: query.target,
            candidates: query.candidates.clone(),
            requested: query.requested.clone(),
            failed: query.failed.clone(),
            in_flight: query.in_flight.len(),
        }
    }

    fn matches(&self, query: &QuerySnapshot) -> bool {
        self.target == query.target
            && self.in_flight == query.in_flight.len()
            && self.candidates.len() == query.candidates.len()
            && self.candidates.iter().eq(query.candidates.iter())
            && self.requested.len() == query.requested.len()
            && self.requested.iter().eq(query.requested.iter())
            && self.failed.len() == query.failed.len()
            && self.failed.iter().eq(query.failed.iter())
    }
}

impl NodeTracker {
    fn record_initial(&mut self, actor: u64, snapshot: &CoreSnapshot) {
        let buckets = snapshot
            .routing
            .buckets
            .iter()
            .map(|bucket| RawBucket {
                index: bucket.index,
                entries: bucket
                    .entries
                    .iter()
                    .map(|entry| RawRoute {
                        id: entry.id(),
                        last_seen: entry.last_seen(),
                    })
                    .collect(),
            })
            .collect();
        let query = snapshot.queries.first().map(RawQuery::from_snapshot);
        let estimator = web_estimator(snapshot);
        self.nodes.insert(
            actor,
            RawNode {
                buckets,
                query,
                sessions: snapshot.sessions.len(),
                dials: snapshot.dials.len(),
                estimator,
            },
        );
    }

    fn delta(
        &mut self,
        actor: u64,
        snapshot: CoreSnapshot,
        labels: &BTreeMap<EndpointId, String>,
    ) -> Option<WebNodeDelta> {
        let Some(raw) = self.nodes.get_mut(&actor) else {
            return None;
        };
        let mut buckets = Vec::new();
        let mut old_buckets = std::mem::take(&mut raw.buckets).into_iter().peekable();
        for bucket in &snapshot.routing.buckets {
            let old = loop {
                match old_buckets.peek() {
                    Some(previous) if previous.index < bucket.index => {
                        let removed = old_buckets.next().expect("peeked");
                        buckets.push(WebBucket {
                            index: removed.index,
                            entries: Vec::new(),
                        });
                    }
                    Some(previous) if previous.index == bucket.index => {
                        break old_buckets.next();
                    }
                    _ => break None,
                }
            };
            let changed = old.as_ref().is_none_or(|previous| {
                previous.entries.len() != bucket.entries.len()
                    || previous
                        .entries
                        .iter()
                        .zip(bucket.entries.iter())
                        .any(|(old, new)| old.id != new.id() || old.last_seen != new.last_seen())
            });
            if changed {
                buckets.push(WebBucket {
                    index: bucket.index,
                    entries: bucket
                        .entries
                        .iter()
                        .map(|entry| {
                            WebRoute(
                                label_for(entry.id(), labels),
                                duration_text(entry.last_seen()),
                            )
                        })
                        .collect(),
                });
                raw.buckets.push(RawBucket {
                    index: bucket.index,
                    entries: bucket
                        .entries
                        .iter()
                        .map(|entry| RawRoute {
                            id: entry.id(),
                            last_seen: entry.last_seen(),
                        })
                        .collect(),
                });
            } else if let Some(previous) = old {
                raw.buckets.push(previous);
            }
        }
        for removed in old_buckets {
            buckets.push(WebBucket {
                index: removed.index,
                entries: Vec::new(),
            });
        }
        buckets.sort_by_key(|bucket| bucket.index);

        let snapshot_query = snapshot.queries.first();
        let query_changed = match (&raw.query, snapshot_query) {
            (None, None) => false,
            (Some(_), None) | (None, Some(_)) => true,
            (Some(previous), Some(current)) => !previous.matches(current),
        };
        let query = if query_changed {
            let formatted = snapshot_query.map(|query| WebQuery {
                target: query.target.to_string(),
                candidates: query
                    .candidates
                    .iter()
                    .map(|id| label_for(*id, labels))
                    .collect(),
                requested: query
                    .requested
                    .iter()
                    .map(|id| label_for(*id, labels))
                    .collect(),
                failed: query
                    .failed
                    .iter()
                    .map(|id| label_for(*id, labels))
                    .collect(),
                in_flight: query.in_flight.len(),
            });
            raw.query = snapshot_query.map(RawQuery::from_snapshot);
            Some(formatted)
        } else {
            None
        };

        let sessions = (raw.sessions != snapshot.sessions.len()).then(|| snapshot.sessions.len());
        if let Some(value) = sessions {
            raw.sessions = value;
        }
        let dials = (raw.dials != snapshot.dials.len()).then(|| snapshot.dials.len());
        if let Some(value) = dials {
            raw.dials = value;
        }

        let estimator = web_estimator(&snapshot);
        let estimator_delta = if raw.estimator != estimator {
            raw.estimator = estimator.clone();
            Some(estimator)
        } else {
            None
        };

        if buckets.is_empty()
            && query.is_none()
            && sessions.is_none()
            && dials.is_none()
            && estimator_delta.is_none()
        {
            None
        } else {
            Some(WebNodeDelta {
                buckets,
                query,
                sessions,
                dials,
                estimator: estimator_delta,
            })
        }
    }
}

fn web_estimator(snapshot: &CoreSnapshot) -> Option<WebEstimator> {
    Some(WebEstimator {
        radius: snapshot.secure_radius?,
        dht_size: snapshot.dht_size_estimate?,
        dht_size_std_dev_bps: snapshot.dht_size_std_dev_bps?,
    })
}

fn convert_node(
    actor: ActorId,
    snapshot: &CoreSnapshot,
    labels: &BTreeMap<EndpointId, String>,
) -> WebNode {
    let buckets = snapshot
        .routing
        .buckets
        .iter()
        .map(|bucket| WebBucket {
            index: bucket.index,
            entries: bucket
                .entries
                .iter()
                .map(|entry| {
                    WebRoute(
                        label_for(entry.id(), labels),
                        duration_text(entry.last_seen()),
                    )
                })
                .collect(),
        })
        .collect();

    let query = snapshot.queries.first().map(|query| WebQuery {
        target: query.target.to_string(),
        candidates: query
            .candidates
            .iter()
            .map(|id| label_for(*id, labels))
            .collect(),
        requested: query
            .requested
            .iter()
            .map(|id| label_for(*id, labels))
            .collect(),
        failed: query
            .failed
            .iter()
            .map(|id| label_for(*id, labels))
            .collect(),
        in_flight: query.in_flight.len(),
    });

    WebNode {
        actor: actor.get(),
        revision: snapshot.revision,
        buckets,
        query,
        sessions: snapshot.sessions.len(),
        dials: snapshot.dials.len(),
        estimator: web_estimator(snapshot),
    }
}
