//! Experiment with iroh endpoints for transport, portmapping, and NAT traversal.
//!
//! This example replaces the manual UPnP handling in `noq_portmapper` with
//! iroh's endpoint implementation. By default iroh handles direct UDP,
//! portmapping (UPnP/PCP/NAT-PMP), relay-assisted hole punching, and relay
//! fallback.
//!
//! Modes:
//! - default: relays + direct paths + hole punching + portmapping
//! - `--no-relay`: direct IP paths only; relays and hole punching are disabled
//! - `--relay-only`: relay paths only; direct IP paths and hole punching are disabled
//! - `--no-portmapper`: disables UPnP/PCP/NAT-PMP while keeping the rest
//!
//! Server:
//!   cargo run --example iroh_endpoint -- server
//!
//! Client (on the VPS or another machine):
//!   cargo run --example iroh_endpoint -- client --ticket <TICKET>

use std::{
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use clap::{Parser, Subcommand};
use iroh::{
    Endpoint, EndpointAddr, RelayMode, SecretKey, Watcher,
    endpoint::{Connection, PortmapperConfig, presets},
};
use tracing_subscriber::EnvFilter;

const ALPN: &[u8] = b"highline-iroh-endpoint/v1";
const TICKET_PREFIX: &str = "hli1";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const RELAY_ONLINE_TIMEOUT: Duration = Duration::from_secs(30);
const PING_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Parser)]
struct Args {
    /// Disable relays and hole punching; use direct IP paths only.
    #[arg(long, global = true)]
    no_relay: bool,

    /// Disable direct IP transports; use relays only (no direct path or hole punching).
    #[arg(long, global = true, conflicts_with = "no_relay")]
    relay_only: bool,

    /// Disable the iroh portmapper (UPnP/PCP/NAT-PMP).
    #[arg(long, global = true)]
    no_portmapper: bool,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Bind an iroh endpoint and answer ping streams with pong.
    Server {
        /// Secret key file. Defaults to
        /// `<crate>/examples/data/iroh-endpoint.key`.
        #[arg(long)]
        key_file: Option<PathBuf>,

        /// Generate a new secret key, replacing the file if it exists.
        #[arg(long)]
        regenerate: bool,
    },

    /// Connect to an iroh endpoint using its ticket and run ping/pong rounds.
    Client {
        /// Ticket printed by the server.
        #[arg(long)]
        ticket: String,

        /// Number of ping/pong rounds over the connection.
        #[arg(long, default_value_t = 5)]
        rounds: usize,

        /// While still on a relay path, wait up to this many seconds for a
        /// direct path (hole punching) to become selected. 0 disables waiting.
        #[arg(long, default_value_t = 10)]
        direct_timeout_secs: u64,
    },
}

#[derive(Clone, Copy)]
struct NetOptions {
    no_relay: bool,
    relay_only: bool,
    no_portmapper: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .init();

    let args = Args::parse();
    let net = NetOptions {
        no_relay: args.no_relay,
        relay_only: args.relay_only,
        no_portmapper: args.no_portmapper,
    };

    match args.cmd {
        Cmd::Server {
            key_file,
            regenerate,
        } => run_server(net, key_file, regenerate).await,
        Cmd::Client {
            ticket,
            rounds,
            direct_timeout_secs,
        } => run_client(net, &ticket, rounds, direct_timeout_secs).await,
    }
}

/// Location for experiment data, anchored to the crate root so it does not
/// depend on the process working directory.
fn default_key_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("data")
        .join("iroh-endpoint.key")
}

fn load_or_generate_secret_key(path: &PathBuf, regenerate: bool) -> Result<SecretKey> {
    if !regenerate && path.exists() {
        let bytes =
            fs::read(path).with_context(|| format!("failed to read key {}", path.display()))?;
        ensure!(
            bytes.len() == 32,
            "key file {} must contain exactly 32 bytes, got {}",
            path.display(),
            bytes.len()
        );
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow!("key file {} must contain exactly 32 bytes", path.display()))?;
        return Ok(SecretKey::from_bytes(&bytes));
    }

    let key = SecretKey::generate();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    fs::write(path, key.to_bytes())
        .with_context(|| format!("failed to write key to {}", path.display()))?;
    Ok(key)
}

async fn bind_endpoint(
    net: NetOptions,
    secret_key: SecretKey,
    accept_incoming: bool,
) -> Result<Endpoint> {
    let mut builder = Endpoint::builder(presets::Minimal)
        .secret_key(secret_key)
        .portmapper_config(if net.no_portmapper {
            PortmapperConfig::Disabled
        } else {
            PortmapperConfig::default()
        });

    if accept_incoming {
        builder = builder.alpns(vec![ALPN.to_vec()]);
    }

    builder = if net.no_relay {
        builder.relay_mode(RelayMode::Disabled)
    } else {
        builder.relay_mode(RelayMode::Default)
    };

    if net.relay_only {
        builder = builder.clear_ip_transports();
    }

    builder.bind().await.context("failed to bind iroh endpoint")
}

fn describe_mode(net: NetOptions) -> String {
    let relay = if net.no_relay {
        "disabled (direct only, no hole punching)"
    } else if net.relay_only {
        "relay only (no direct paths, no hole punching)"
    } else {
        "enabled (direct + hole punching + relay fallback)"
    };
    let portmapper = if net.no_portmapper {
        "disabled"
    } else {
        "enabled"
    };
    format!("relay={relay}, portmapper={portmapper}")
}

async fn run_server(net: NetOptions, key_file: Option<PathBuf>, regenerate: bool) -> Result<()> {
    let key_path = key_file.unwrap_or_else(default_key_path);
    let secret_key = load_or_generate_secret_key(&key_path, regenerate)?;
    let endpoint = bind_endpoint(net, secret_key, true).await?;

    println!("[server] key file: {}", key_path.display());
    println!("[server] endpoint id: {}", endpoint.id());
    println!("[server] mode: {}", describe_mode(net));

    if !net.no_relay {
        match tokio::time::timeout(RELAY_ONLINE_TIMEOUT, endpoint.online()).await {
            Ok(()) => {}
            Err(_) => eprintln!(
                "[server] warning: relay not connected within {}s; ticket may omit relay URL",
                RELAY_ONLINE_TIMEOUT.as_secs()
            ),
        }
    }

    // Give the initial net report / portmapper a moment to publish external
    // direct addresses before printing the ticket.
    tokio::time::sleep(Duration::from_millis(500)).await;
    print_ticket(&endpoint)?;

    // Addresses can change after the relay connects or the portmapper finds a
    // mapping, so print an updated ticket whenever iroh's address changes.
    let watcher_endpoint = endpoint.clone();
    tokio::spawn(async move {
        let mut watcher = watcher_endpoint.watch_addr();
        let mut last = watcher.get();
        while let Ok(current) = watcher.updated().await {
            if current == last {
                continue;
            }
            last = current;
            match encode_ticket(&last) {
                Ok(ticket) => {
                    println!();
                    println!("[server] endpoint addresses changed");
                    println!("[server] ticket: {ticket}");
                }
                Err(err) => eprintln!("[server] failed to encode updated ticket: {err:#}"),
            }
        }
    });

    println!("[server] waiting for connections... (Ctrl-C to stop)");

    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                println!("\n[server] shutting down");
                break;
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                let accepting = match incoming.accept() {
                    Ok(accepting) => accepting,
                    Err(err) => {
                        eprintln!("[server] incoming connection rejected: {err}");
                        continue;
                    }
                };
                let connection = match accepting.await {
                    Ok(connection) => connection,
                    Err(err) => {
                        eprintln!("[server] accept failed: {err:#}");
                        continue;
                    }
                };
                tokio::spawn(async move {
                    handle_connection(connection).await;
                });
            }
        }
    }

    endpoint.close().await;
    Ok(())
}

fn print_ticket(endpoint: &Endpoint) -> Result<()> {
    let addr = endpoint.addr();
    let ticket = encode_ticket(&addr)?;
    let relays = addr
        .relay_urls()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let ips = addr.ip_addrs().map(ToString::to_string).collect::<Vec<_>>();

    println!();
    println!(
        "[server] relay urls: {}",
        if relays.is_empty() {
            "none".to_string()
        } else {
            relays.join(", ")
        }
    );
    println!(
        "[server] direct addresses: {}",
        if ips.is_empty() {
            "none".to_string()
        } else {
            ips.join(", ")
        }
    );
    println!();
    println!("[server] ticket: {ticket}");
    println!();
    println!("On the other machine:");
    println!("  cargo run --example iroh_endpoint -- client --ticket {ticket}");
    println!();
    Ok(())
}

async fn handle_connection(connection: Connection) {
    let remote = connection.remote_id();
    println!(
        "[server] connection from {remote}; paths: {}",
        describe_paths(&connection)
    );

    loop {
        let (mut send, mut recv) = match connection.accept_bi().await {
            Ok(stream) => stream,
            Err(err) => {
                println!("[server] connection from {remote} ended: {err}");
                return;
            }
        };
        let is_0rtt = recv.is_0rtt();

        let data = match tokio::time::timeout(PING_TIMEOUT, recv.read_to_end(64)).await {
            Ok(Ok(data)) => data,
            Ok(Err(err)) => {
                eprintln!("[server] stream error from {remote}: {err}");
                continue;
            }
            Err(_) => {
                eprintln!("[server] timed out reading stream from {remote}");
                continue;
            }
        };

        if data != b"ping" {
            eprintln!(
                "[server] unexpected payload from {remote}: {:?}",
                String::from_utf8_lossy(&data)
            );
            let _ = send.write_all(b"error").await;
            let _ = send.finish();
            continue;
        }

        println!(
            "[server] ping from {remote} (is_0rtt={is_0rtt}); paths: {}",
            describe_paths(&connection)
        );
        if let Err(err) = send.write_all(b"pong").await {
            eprintln!("[server] failed to write pong to {remote}: {err}");
            continue;
        }
        if let Err(err) = send.finish() {
            eprintln!("[server] failed to finish pong to {remote}: {err}");
        }
    }
}

async fn run_client(
    net: NetOptions,
    ticket: &str,
    rounds: usize,
    direct_timeout_secs: u64,
) -> Result<()> {
    let addr = decode_ticket(ticket)?;
    ensure!(
        !addr.is_empty(),
        "ticket contains no addresses or relay URL"
    );

    let endpoint = bind_endpoint(net, SecretKey::generate(), false).await?;
    println!("[client] endpoint id: {}", endpoint.id());
    println!("[client] target: {}", describe_addr(&addr));
    println!("[client] mode: {}", describe_mode(net));

    let connection = tokio::time::timeout(CONNECT_TIMEOUT, endpoint.connect(addr, ALPN))
        .await
        .context("timed out connecting to endpoint")?
        .context("failed to connect to endpoint")?;

    println!("[client] connected to {}", connection.remote_id());
    println!("[client] initial paths: {}", describe_paths(&connection));

    let total_started = Instant::now();
    for round in 0..rounds {
        let started = Instant::now();
        let (mut send, mut recv) = connection
            .open_bi()
            .await
            .context("failed to open bidirectional stream")?;
        send.write_all(b"ping").await?;
        send.finish()?;
        let response = tokio::time::timeout(PING_TIMEOUT, recv.read_to_end(64))
            .await
            .context("timed out waiting for pong")?
            .context("failed to read pong")?;
        ensure!(
            response == b"pong",
            "unexpected response: {:?}",
            String::from_utf8_lossy(&response)
        );
        println!(
            "round {round:>2}: {:>8.2} ms; selected: {}",
            started.elapsed().as_secs_f64() * 1000.0,
            selected_path(&connection)
        );
    }

    if direct_timeout_secs > 0 && !has_selected_direct(&connection) {
        println!(
            "[client] waiting up to {direct_timeout_secs}s for a direct path (hole punching)..."
        );
        let deadline = Instant::now() + Duration::from_secs(direct_timeout_secs);
        let mut last = describe_paths(&connection);
        while Instant::now() < deadline && !has_selected_direct(&connection) {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let current = describe_paths(&connection);
            if current != last {
                println!("[client] paths changed: {current}");
                last = current;
            }
        }
    }

    let final_paths = describe_paths(&connection);
    println!("[client] final paths: {final_paths}");
    if has_selected_direct(&connection) {
        println!("[client] selected path is direct");
    } else {
        println!("[client] selected path is not direct");
    }
    println!(
        "[client] total: {:.2} ms for {rounds} ping round(s)",
        total_started.elapsed().as_secs_f64() * 1000.0
    );

    connection.close(0u32.into(), b"done");
    endpoint.close().await;
    Ok(())
}

fn describe_addr(addr: &EndpointAddr) -> String {
    let relays = addr
        .relay_urls()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let ips = addr.ip_addrs().map(ToString::to_string).collect::<Vec<_>>();
    format!(
        "id={} relays=[{}] ips=[{}]",
        addr.id,
        relays.join(", "),
        ips.join(", ")
    )
}

fn describe_paths(connection: &Connection) -> String {
    let paths = connection.paths();
    if paths.is_empty() {
        return "none".to_string();
    }
    paths
        .iter()
        .map(|path| {
            let kind = if path.is_ip() {
                "direct"
            } else if path.is_relay() {
                "relay"
            } else {
                "other"
            };
            let selected = if path.is_selected() {
                " [selected]"
            } else {
                ""
            };
            format!(
                "{kind} {} rtt={:.2}ms{selected}",
                path.remote_addr(),
                path.rtt().as_secs_f64() * 1000.0
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn selected_path(connection: &Connection) -> String {
    let paths = connection.paths();
    let mut selected = paths.iter().filter(|path| path.is_selected());
    let Some(path) = selected.next() else {
        return "none".to_string();
    };
    let kind = if path.is_ip() {
        "direct"
    } else if path.is_relay() {
        "relay"
    } else {
        "other"
    };
    format!(
        "{kind} {} rtt={:.2}ms",
        path.remote_addr(),
        path.rtt().as_secs_f64() * 1000.0
    )
}

fn has_selected_direct(connection: &Connection) -> bool {
    let paths = connection.paths();
    paths.iter().any(|path| path.is_selected() && path.is_ip())
}

fn encode_ticket(addr: &EndpointAddr) -> Result<String> {
    let bytes = postcard::to_vec(addr).context("failed to serialize endpoint address")?;
    Ok(format!(
        "{TICKET_PREFIX}{}",
        data_encoding::BASE32_NOPAD.encode(&bytes).to_lowercase()
    ))
}

fn decode_ticket(text: &str) -> Result<EndpointAddr> {
    let body = text
        .trim()
        .strip_prefix(TICKET_PREFIX)
        .with_context(|| format!("ticket must start with {TICKET_PREFIX}"))?;
    let upper = body.to_uppercase();
    let bytes = data_encoding::BASE32_NOPAD
        .decode(upper.as_bytes())
        .context("invalid base32 in ticket")?;
    let (addr, rest): (EndpointAddr, &[u8]) = postcard::take_from_bytes(&bytes)
        .map_err(|err| anyhow!("failed to decode endpoint address: {err}"))?;
    ensure!(rest.is_empty(), "trailing bytes in ticket");
    Ok(addr)
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        let mut sighup = signal(SignalKind::hangup()).expect("install SIGHUP handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
            _ = sighup.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
