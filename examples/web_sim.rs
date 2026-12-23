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
use std::thread;
use std::time::Duration;

use highline::EndpointId;
use highline::core::{Command, CoreSnapshot, DEFAULT_ALPHA};
use highline::sim::{ActorId, TraceRecord, World, identity_from_seed};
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

#[derive(Serialize)]
struct SimulationResponse {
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

fn main() -> Result<(), Box<dyn Error>> {
    let port = parse_port();
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    println!("Highline routing simulation: http://127.0.0.1:{port}");
    println!("Press Ctrl-C to stop.");

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                thread::spawn(move || {
                    if let Err(error) = handle_connection(stream) {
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

fn handle_connection(mut stream: TcpStream) -> Result<(), Box<dyn Error>> {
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
        "/api/simulate" => match simulation_from_query(query) {
            Ok(response) => match serde_json::to_vec(&response) {
                Ok(body) => respond(
                    &mut stream,
                    200,
                    "OK",
                    "application/json; charset=utf-8",
                    &body,
                ),
                Err(error) => {
                    let body = serde_json::json!({ "error": error.to_string() }).to_string();
                    respond(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        "application/json; charset=utf-8",
                        body.as_bytes(),
                    )
                }
            },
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

fn simulation_from_query(query: &str) -> Result<SimulationResponse, String> {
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
    run_simulation(nodes, seeds, latency, k, alpha).map_err(|error| error.to_string())
}

fn run_simulation(
    nodes: usize,
    seeds: usize,
    latency: u64,
    k: usize,
    alpha: usize,
) -> Result<SimulationResponse, Box<dyn Error>> {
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

    let frames = raw_frames
        .into_iter()
        .map(|raw| {
            Ok(WebFrame {
                node: convert_node(raw.record.actor, &raw.snapshot, &labels),
                record: compact_trace(&raw.record, &labels_hex)?,
            })
        })
        .collect::<Result<Vec<_>, serde_json::Error>>()?;

    Ok(SimulationResponse {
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
