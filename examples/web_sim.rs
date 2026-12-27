//! Local web interface for the routing/bootstrap simulation.
//!
//! Run with:
//!
//! ```sh
//! cargo run --example web_sim --features harness
//! ```
//!
//! Then open <http://127.0.0.1:8080> for routing or
//! <http://127.0.0.1:8080/trust> for trust growth. The server serves the HTML,
//! CSS, and JavaScript frontend from `web/`, reloads it in open tabs when those
//! files change, and computes simulations on demand. No external web framework
//! or CDN is used.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::error::Error;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, UNIX_EPOCH};

use highline::core::{CoreSnapshot, DEFAULT_ALPHA};
use highline::harness::attack;
use highline::harness::preview::query_preview_in_world;
use highline::harness::scenario::{
    self, AttackParams, MaintenancePoll, Scenario, ScenarioConfig, ScenarioKind,
    measure_find_node_queries, sweep_convergence,
};
use highline::harness::sim::{ActorId, TraceRecord, World, WorldCheckpoint};
use highline::{EndpointId, Target};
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
const MAX_SYBILS: usize = 128;
const MAX_ATTACK_BUCKETS: usize = 8;
const MAX_ACTORS: usize = 400;
const PREVIEW_CHECKPOINT_INTERVAL: usize = 250;

#[derive(Serialize)]
struct SimulationResponse {
    run_id: u64,
    config: SimConfig,
    metrics: SimMetrics,
    actors: Vec<WebActor>,
    initial_nodes: Vec<WebNode>,
    frames: Vec<WebFrame>,
    settled: bool,
    /// Full attack report for the Sybil scenarios; `None` otherwise.
    attack: Option<serde_json::Value>,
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
    /// Actor-side `Command::Maintain` polling was enabled for 20 virtual minutes.
    maintenance: bool,
}

#[derive(Serialize)]
struct WebActor {
    actor: u64,
    label: String,
    identity: EndpointId,
    /// First frame index at which this actor should be visible.
    added_at: usize,
    /// Initial seed node, online at time zero.
    seed: bool,
    /// `member`, `sybil`, `victim`, or `newcomer`.
    role: String,
}

#[derive(Serialize)]
struct WebFrame {
    /// Trace record with simulated endpoint IDs replaced by short node labels.
    record: serde_json::Value,
    node: WebNode,
    /// Actors whose process is offline when this event is processed.
    offline_actors: Vec<u64>,
}

#[derive(Serialize)]
struct WebNode {
    actor: u64,
    revision: u64,
    buckets: Vec<WebBucket>,
    query: Option<WebQuery>,
    sessions: usize,
    dials: usize,
}

#[derive(Serialize)]
struct WebBucket {
    index: u8,
    entries: Vec<WebRoute>,
}

#[derive(Serialize)]
struct WebRoute {
    label: String,
    last_seen: Duration,
}

#[derive(Serialize)]
struct WebQuery {
    target: String,
    candidates: Vec<String>,
    requested: Vec<String>,
    failed: Vec<String>,
    in_flight: usize,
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
    checkpoints: Vec<(usize, WorldCheckpoint)>,
    /// Actors offline after each frame; not-yet-added actors are offline too.
    offline_by_frame: Vec<BTreeSet<EndpointId>>,
}

struct CachedSimulation {
    key: String,
    run_id: u64,
    body: String,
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

    fn cached(&self, key: &str) -> Option<String> {
        self.simulations
            .iter()
            .find(|entry| entry.key == key && self.runs.contains_key(&entry.run_id))
            .map(|entry| entry.body.clone())
    }

    fn cache(&mut self, key: String, run_id: u64, body: String) {
        self.simulations.retain(|entry| entry.key != key);
        self.simulations
            .push_back(CachedSimulation { key, run_id, body });
        while self.simulations.len() > MAX_CACHED_SIMULATIONS {
            self.simulations.pop_front();
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PreviewResponse {
    target_hex: String,
    bucket_size: usize,
    alpha: usize,
    rounds: usize,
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
            Ok(body) => respond(
                &mut stream,
                200,
                "OK",
                "application/json; charset=utf-8",
                body.as_bytes(),
            ),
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

fn respond(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), Box<dyn Error>> {
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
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

fn simulation_from_query(query: &str, store: &Mutex<RunStore>) -> Result<String, String> {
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
    // Maintenance is always enabled. Polling at the actual ping interval
    // avoids dozens of no-op Maintain commands per actor in the simulation.
    config.maintenance_poll = Some(MaintenancePoll {
        interval: Duration::from_secs(5 * 60),
        until: Duration::from_secs(20 * 60),
    });
    if kind.is_attack() {
        let sybils: usize = query_number(query, "sybils", k)?;
        let buckets: usize = query_number(query, "buckets", 6)?;
        match kind {
            ScenarioKind::VerticalTargetEclipse | ScenarioKind::VerticalTargetEclipseNaive => {
                if !(1..=MAX_SYBILS).contains(&sybils) {
                    return Err(format!("sybils must be between 1 and {MAX_SYBILS}"));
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
    let body = serde_json::to_string(&response).map_err(|error| error.to_string())?;
    store.cache(cache_key, run_id, body.clone());
    Ok(body)
}

fn run_simulation(
    config: ScenarioConfig,
) -> Result<(SimulationResponse, StoredRun), Box<dyn Error>> {
    let kind = config.kind;
    let scenario = Scenario::build(kind, config);
    let mut run = scenario::start(&scenario)?;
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
    for actor in &actor_ids {
        let snapshot = run.world.core(*actor)?.snapshot();
        initial_nodes.push(convert_node(*actor, &snapshot, &labels));
    }

    let mut added_at: Vec<Option<usize>> = vec![None; actor_ids.len()];
    let mut frames = Vec::new();
    let mut offline_by_frame = Vec::new();
    let mut checkpoints = Vec::new();

    while let Some(record) = run.world.step() {
        let frame_index = frames.len();
        if frame_index % PREVIEW_CHECKPOINT_INTERVAL == 0 {
            checkpoints.push((frame_index, run.world.state_checkpoint()));
        }
        let mut offline = Vec::new();
        let mut offline_identities = BTreeSet::new();
        for (index, actor) in actor_ids.iter().enumerate() {
            let is_online = run.world.is_online(*actor).unwrap_or(false);
            if is_online {
                if added_at[index].is_none() {
                    added_at[index] = Some(frame_index);
                }
            } else {
                offline.push(actor.get());
                offline_identities.insert(scenario.actors[index].identity);
            }
        }
        offline_by_frame.push(offline_identities);

        let snapshot = run.world.core(record.actor)?.snapshot();
        frames.push(WebFrame {
            node: convert_node(record.actor, &snapshot, &labels),
            record: compact_trace(&record, &labels_hex)?,
            offline_actors: offline,
        });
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

    let added_at: Vec<usize> = added_at
        .into_iter()
        .map(|index| index.unwrap_or(frames.len()))
        .collect();
    let settled = run.world.is_quiescent();
    let actors: Vec<WebActor> = scenario
        .actors
        .iter()
        .enumerate()
        .map(|(index, actor)| WebActor {
            actor: actor_ids[index].get(),
            label: actor.label.clone(),
            identity: actor.identity,
            added_at: added_at[index],
            seed: actor.seed,
            role: actor.role.name().to_string(),
        })
        .collect();

    let current_summary = measure_find_node_queries(&run.world, &actor_identity, scenario.config.k);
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

    let frame_count = frames.len();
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
                maintenance: scenario.config.maintenance_poll.is_some(),
            },
            metrics,
            actors,
            initial_nodes,
            frames,
            settled,
            attack,
        },
        StoredRun {
            frame_count,
            by_actor,
            by_identity,
            actor_ids: actor_ids_by_value,
            checkpoints,
            offline_by_frame,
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
        let offline = &run.offline_by_frame[frame];
        if offline.contains(&source_actor.identity) {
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
    for _ in checkpoint_index..frame {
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

fn compact_trace(
    record: &TraceRecord,
    labels_hex: &BTreeMap<String, String>,
) -> Result<serde_json::Value, serde_json::Error> {
    let mut value = serde_json::to_value(record)?;
    compact_value(&mut value, labels_hex);
    Ok(value)
}

fn compact_value(value: &mut serde_json::Value, labels_hex: &BTreeMap<String, String>) {
    match value {
        serde_json::Value::String(text) => {
            if let Some(label) = labels_hex.get(text) {
                *text = label.clone();
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                compact_value(item, labels_hex);
            }
        }
        serde_json::Value::Object(map) => {
            for child in map.values_mut() {
                compact_value(child, labels_hex);
            }
        }
        _ => {}
    }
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
                .map(|entry| WebRoute {
                    label: label_for(entry.id(), labels),
                    last_seen: entry.last_seen(),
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
    }
}
