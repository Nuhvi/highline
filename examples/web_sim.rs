//! Local web interface for the routing/bootstrap simulation.
//!
//! Run with:
//!
//! ```sh
//! cargo run --example web_sim
//! ```
//!
//! Then open <http://127.0.0.1:8080>. The server serves a self-contained HTML,
//! CSS, and JavaScript frontend and computes simulations on demand. No external
//! web framework or CDN is used.

use std::collections::BTreeMap;
use std::env;
use std::error::Error;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use highline::core::{Command, CoreSnapshot, DEFAULT_ALPHA};
use highline::preview::{closest_neighbors, lookup_preview};
use highline::sim::{ActorId, TraceRecord, World, identity_from_seed};
use highline::{EndpointId, Target};
use serde::Serialize;

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const STYLE_CSS: &str = include_str!("../web/style.css");

const DEFAULT_PORT: u16 = 8080;
const MIN_NODES: usize = 2;
const MAX_NODES: usize = 200;
const DEFAULT_K: usize = 8;
const MAX_K: usize = 64;
const MAX_ALPHA: usize = 64;
const MAX_STORED_RUNS: usize = 4;

#[derive(Serialize)]
struct SimulationResponse {
    run_id: u64,
    config: SimConfig,
    actors: Vec<WebActor>,
    initial_nodes: Vec<WebNode>,
    frames: Vec<WebFrame>,
    settled: bool,
}

#[derive(Serialize)]
struct SimConfig {
    nodes: usize,
    seeds: usize,
    latency: u64,
    k: usize,
    alpha: usize,
}

#[derive(Serialize)]
struct WebActor {
    actor: u64,
    label: String,
    identity: EndpointId,
    /// First frame index at which this actor should be visible.
    added_at: usize,
}

#[derive(Serialize)]
struct WebFrame {
    /// Trace record with simulated endpoint IDs replaced by short node labels.
    record: serde_json::Value,
    node: WebNode,
}

#[derive(Serialize)]
struct WebNode {
    actor: u64,
    revision: u64,
    buckets: Vec<WebBucket>,
    lookup: Option<WebLookup>,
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
    last_seen: u64,
}

#[derive(Serialize)]
struct WebLookup {
    target: String,
    candidates: Vec<String>,
    queried: Vec<String>,
    failed: Vec<String>,
    in_flight: usize,
}

struct RawFrame {
    record: TraceRecord,
    snapshot: CoreSnapshot,
}

struct PendingActor {
    actor: ActorId,
    identity: EndpointId,
    label: String,
    added_at: usize,
}

#[derive(Clone)]
struct StoredActor {
    actor: u64,
    identity: EndpointId,
}

struct StoredRun {
    k: usize,
    alpha: usize,
    by_actor: BTreeMap<u64, StoredActor>,
    by_identity: BTreeMap<EndpointId, u64>,
    initial_routes: BTreeMap<EndpointId, Vec<EndpointId>>,
    frame_routes: Vec<(EndpointId, Vec<EndpointId>)>,
}

#[derive(Default)]
struct RunStore {
    next_id: u64,
    runs: BTreeMap<u64, StoredRun>,
}

impl RunStore {
    fn insert(&mut self, run: StoredRun) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.runs.insert(id, run);
        while self.runs.len() > MAX_STORED_RUNS {
            let oldest = *self.runs.keys().next().expect("store is not empty");
            self.runs.remove(&oldest);
        }
        id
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
        "/" => respond(
            &mut stream,
            200,
            "OK",
            "text/html; charset=utf-8",
            INDEX_HTML.as_bytes(),
        ),
        "/app.js" => respond(
            &mut stream,
            200,
            "OK",
            "text/javascript; charset=utf-8",
            APP_JS.as_bytes(),
        ),
        "/style.css" => respond(
            &mut stream,
            200,
            "OK",
            "text/css; charset=utf-8",
            STYLE_CSS.as_bytes(),
        ),
        "/api/simulate" => match simulation_from_query(query, store) {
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

fn simulation_from_query(
    query: &str,
    store: &Mutex<RunStore>,
) -> Result<SimulationResponse, String> {
    let nodes: usize = query_number(query, "nodes", 12)?;
    let seeds: usize = query_number(query, "seeds", 2)?;
    let latency: u64 = query_number(query, "latency", 5)?;
    let k: usize = query_number(query, "k", DEFAULT_K)?;
    let alpha: usize = query_number(query, "alpha", DEFAULT_ALPHA)?;

    if !(MIN_NODES..=MAX_NODES).contains(&nodes) {
        return Err(format!("nodes must be between {MIN_NODES} and {MAX_NODES}"));
    }
    if seeds == 0 || seeds >= nodes {
        return Err("seeds must be at least 1 and smaller than nodes".to_string());
    }
    if latency == 0 || latency > 1000 {
        return Err("latency must be between 1 and 1000".to_string());
    }
    if k == 0 || k > MAX_K {
        return Err(format!("k must be between 1 and {MAX_K}"));
    }
    if alpha == 0 || alpha > MAX_ALPHA {
        return Err(format!("alpha must be between 1 and {MAX_ALPHA}"));
    }
    let (mut response, stored) =
        run_simulation(nodes, seeds, latency, k, alpha).map_err(|error| error.to_string())?;
    let run_id = store
        .lock()
        .map_err(|_| "simulation store lock poisoned".to_string())?
        .insert(stored);
    response.run_id = run_id;
    Ok(response)
}

fn run_simulation(
    nodes: usize,
    seeds: usize,
    latency: u64,
    k: usize,
    alpha: usize,
) -> Result<(SimulationResponse, StoredRun), Box<dyn Error>> {
    let mut world = World::with_params(latency, k, alpha);
    let mut pending_actors: Vec<PendingActor> = Vec::new();
    let mut initial_snapshots: Vec<(ActorId, CoreSnapshot)> = Vec::new();
    let mut raw_frames: Vec<RawFrame> = Vec::new();

    for index in 0..nodes {
        let mut seed = [0u8; 32];
        seed[..8].copy_from_slice(&(index as u64 + 1).to_le_bytes());
        let identity = identity_from_seed(seed);
        let added_at = raw_frames.len();
        let last_octet = u8::try_from(index + 1).expect("node limit fits in IPv4 octet");
        let address = IpAddr::V4(Ipv4Addr::new(198, 51, 100, last_octet));
        let actor = world.add_node(identity, address, 100);
        initial_snapshots.push((actor, world.core(actor)?.snapshot()));

        if !pending_actors.is_empty() {
            let seed_peers = pending_actors
                .iter()
                .take(seeds)
                .map(|actor| world.peer(actor.actor).cloned())
                .collect::<Result<Vec<_>, _>>()?;
            world.command(actor, world.now(), Command::Bootstrap { seeds: seed_peers })?;
        }

        while let Some(record) = world.step() {
            let snapshot = world.core(record.actor)?.snapshot();
            raw_frames.push(RawFrame { record, snapshot });
        }

        pending_actors.push(PendingActor {
            actor,
            identity,
            label: format!("N{}", index + 1),
            added_at,
        });
    }

    let settled = world.snapshot().pending_events == 0
        && pending_actors.iter().all(|actor| {
            world
                .core(actor.actor)
                .map(|core| core.snapshot().lookup.is_none())
                .unwrap_or(false)
        });

    let labels: BTreeMap<EndpointId, String> = pending_actors
        .iter()
        .map(|actor| (actor.identity, actor.label.clone()))
        .collect();
    let labels_hex: BTreeMap<String, String> = labels
        .iter()
        .map(|(id, label)| (id.to_string(), label.clone()))
        .collect();

    let actors = pending_actors
        .iter()
        .map(|actor| WebActor {
            actor: actor.actor.get(),
            label: actor.label.clone(),
            identity: actor.identity,
            added_at: actor.added_at,
        })
        .collect();

    let initial_nodes = initial_snapshots
        .iter()
        .map(|(actor, snapshot)| convert_node(*actor, snapshot, &labels))
        .collect();

    let actor_identity: BTreeMap<ActorId, EndpointId> = pending_actors
        .iter()
        .map(|actor| (actor.actor, actor.identity))
        .collect();
    let initial_routes: BTreeMap<EndpointId, Vec<EndpointId>> = initial_snapshots
        .iter()
        .map(|(actor, snapshot)| (actor_identity[actor], routing_neighbors(snapshot)))
        .collect();
    let frame_routes: Vec<(EndpointId, Vec<EndpointId>)> = raw_frames
        .iter()
        .map(|frame| {
            (
                actor_identity[&frame.record.actor],
                routing_neighbors(&frame.snapshot),
            )
        })
        .collect();
    let stored_actors: Vec<StoredActor> = pending_actors
        .iter()
        .map(|actor| StoredActor {
            actor: actor.actor.get(),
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

    let frames = raw_frames
        .into_iter()
        .map(|raw| {
            Ok(WebFrame {
                node: convert_node(raw.record.actor, &raw.snapshot, &labels),
                record: compact_trace(&raw.record, &labels_hex)?,
            })
        })
        .collect::<Result<Vec<_>, serde_json::Error>>()?;

    Ok((
        SimulationResponse {
            run_id: 0,
            config: SimConfig {
                nodes,
                seeds,
                latency,
                k,
                alpha,
            },
            actors,
            initial_nodes,
            frames,
            settled,
        },
        StoredRun {
            k,
            alpha,
            by_actor,
            by_identity,
            initial_routes,
            frame_routes,
        },
    ))
}

fn routing_neighbors(snapshot: &CoreSnapshot) -> Vec<EndpointId> {
    snapshot
        .routing
        .buckets
        .iter()
        .flat_map(|bucket| bucket.entries.iter().map(|entry| entry.id()))
        .collect()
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

    let store = store
        .lock()
        .map_err(|_| "simulation store lock poisoned".to_string())?;
    let run = store
        .runs
        .get(&run_id)
        .ok_or_else(|| "simulation run expired; run the simulation again".to_string())?;
    if frame >= run.frame_routes.len() {
        return Err(format!("frame {frame} is outside this simulation run"));
    }
    let source_actor = run
        .by_actor
        .get(&source)
        .ok_or_else(|| format!("unknown source actor {source}"))?;

    let mut routes = run.initial_routes.clone();
    for (identity, neighbors) in run.frame_routes.iter().take(frame + 1) {
        routes.insert(*identity, neighbors.clone());
    }

    let preview = lookup_preview(source_actor.identity, target, &routes, run.k, run.alpha);
    let actor_id = |identity: EndpointId| -> Result<u64, String> {
        run.by_identity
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
    for (node, known) in closest_neighbors(&routes, target, source_actor.identity, run.alpha) {
        neighbors.insert(
            actor_id(node)?,
            known
                .into_iter()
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

    let lookup = snapshot.lookup.as_ref().map(|lookup| WebLookup {
        target: lookup.target.to_string(),
        candidates: lookup
            .candidates
            .iter()
            .map(|id| label_for(*id, labels))
            .collect(),
        queried: lookup
            .queried
            .iter()
            .map(|id| label_for(*id, labels))
            .collect(),
        failed: lookup
            .failed
            .iter()
            .map(|id| label_for(*id, labels))
            .collect(),
        in_flight: lookup.in_flight.len(),
    });

    WebNode {
        actor: actor.get(),
        revision: snapshot.revision,
        buckets,
        lookup,
        sessions: snapshot.sessions.len(),
        dials: snapshot.dials.len(),
    }
}
