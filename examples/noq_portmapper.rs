use std::{
    fs,
    io::{self, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6},
    num::NonZeroU16,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::{Parser, Subcommand};
use noq::{
    ClientConfig, Connection, Endpoint, PathId, ReadError, ReadToEndError, RecvStream, SendStream,
    ServerConfig,
};
use portmapper::{Client as PortmapperClient, Config, Protocol};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tracing_subscriber::EnvFilter;

const ALPN: &[u8] = b"highline-0rtt-portmapper/v1";
const SERVER_NAME: &str = "localhost";
const MAPPING_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const TICKET_PREFIX: &str = "hl1";
const TICKET_VERSION: u8 = 1;

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Bind a UDP QUIC server, open it via UPnP, and answer ping with pong.
    Server {
        /// Fixed local UDP port (default: random free port).
        #[arg(long)]
        port: Option<NonZeroU16>,
        /// Where to write the generated self-signed certificate (DER).
        /// Defaults to `<crate>/examples/data/noq-portmapper-cert.der`.
        #[arg(long)]
        cert_out: Option<PathBuf>,
        /// Ignore an existing self-signed identity and generate a new one.
        #[arg(long)]
        regenerate: bool,
        /// Skip UPnP and only listen locally.
        #[arg(long)]
        no_upnp: bool,
    },
    /// Ping a server using its ticket and report which attempts used 0-RTT.
    Client {
        /// Ticket printed by the server (addresses + certificate fingerprint).
        #[arg(long)]
        ticket: String,
        /// Number of ping/pong connections to attempt.
        #[arg(long, default_value_t = 10)]
        rounds: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .init();

    match Args::parse().cmd {
        Cmd::Server {
            port,
            cert_out,
            regenerate,
            no_upnp,
        } => {
            let cert_out = cert_out.unwrap_or_else(default_cert_path);
            run_server(port, cert_out, regenerate, no_upnp).await
        }
        Cmd::Client { ticket, rounds } => {
            let ticket = Ticket::decode(&ticket)?;
            run_client(ticket, rounds).await
        }
    }
}

/// Location for experiment data, anchored to the crate root so it does not
/// depend on the process working directory.
fn default_cert_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("data")
        .join("noq-portmapper-cert.der")
}

#[derive(Debug, Clone)]
struct Ticket {
    fingerprint: [u8; 32],
    addrs: Vec<SocketAddr>,
}

impl Ticket {
    fn encode(&self) -> String {
        let mut bytes = Vec::with_capacity(2 + 32 + 1 + self.addrs.len() * 19);
        bytes.push(TICKET_VERSION);
        bytes.extend_from_slice(&self.fingerprint);
        bytes.push(self.addrs.len() as u8);
        for addr in &self.addrs {
            match addr {
                SocketAddr::V4(addr) => {
                    bytes.push(4);
                    bytes.extend_from_slice(&addr.ip().octets());
                    bytes.extend_from_slice(&addr.port().to_be_bytes());
                }
                SocketAddr::V6(addr) => {
                    bytes.push(6);
                    bytes.extend_from_slice(&addr.ip().octets());
                    bytes.extend_from_slice(&addr.port().to_be_bytes());
                }
            }
        }
        format!(
            "{TICKET_PREFIX}{}",
            data_encoding::BASE32_NOPAD.encode(&bytes).to_lowercase()
        )
    }

    fn decode(text: &str) -> Result<Self> {
        let body = text
            .trim()
            .strip_prefix(TICKET_PREFIX)
            .with_context(|| format!("ticket must start with {TICKET_PREFIX}"))?;
        let upper = body.to_uppercase();
        let bytes = data_encoding::BASE32_NOPAD
            .decode(upper.as_bytes())
            .context("invalid base32 in ticket")?;
        let mut buf = bytes.as_slice();

        let version = take_u8(&mut buf)?;
        ensure!(
            version == TICKET_VERSION,
            "unsupported ticket version {version}"
        );
        let fingerprint: [u8; 32] = take(&mut buf, 32)?.try_into().expect("32 bytes");
        let count = take_u8(&mut buf)? as usize;
        let mut addrs = Vec::with_capacity(count);
        for _ in 0..count {
            let tag = take_u8(&mut buf)?;
            let addr = match tag {
                4 => {
                    let octets: [u8; 4] = take(&mut buf, 4)?.try_into().expect("4 bytes");
                    let port = u16::from_be_bytes(take(&mut buf, 2)?.try_into().expect("2 bytes"));
                    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(octets), port))
                }
                6 => {
                    let octets: [u8; 16] = take(&mut buf, 16)?.try_into().expect("16 bytes");
                    let port = u16::from_be_bytes(take(&mut buf, 2)?.try_into().expect("2 bytes"));
                    SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::from(octets), port, 0, 0))
                }
                other => bail!("unknown address tag {other} in ticket"),
            };
            addrs.push(addr);
        }
        ensure!(buf.is_empty(), "trailing bytes in ticket");
        Ok(Self { fingerprint, addrs })
    }
}

fn take<'a>(buf: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    if buf.len() < n {
        bail!("ticket is truncated");
    }
    let (head, tail) = buf.split_at(n);
    *buf = tail;
    Ok(head)
}

fn take_u8(buf: &mut &[u8]) -> Result<u8> {
    Ok(take(buf, 1)?[0])
}

async fn run_server(
    port: Option<NonZeroU16>,
    cert_out: PathBuf,
    regenerate: bool,
    no_upnp: bool,
) -> Result<()> {
    let key_out = key_path_for(&cert_out);
    let (cert_der, key_der) = load_or_generate_cert(&cert_out, &key_out, regenerate)?;
    let fp = fingerprint(&cert_der);

    let mut tls_config = rustls::ServerConfig::builder_with_provider(ring_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der.into())?;
    tls_config.alpn_protocols = vec![ALPN.to_vec()];
    tls_config.max_early_data_size = u32::MAX;

    let crypto = noq::crypto::rustls::QuicServerConfig::try_from(tls_config)?;
    let server_config = ServerConfig::with_crypto(Arc::new(crypto));

    let bind = SocketAddr::from(([0, 0, 0, 0], port.map(NonZeroU16::get).unwrap_or(0)));
    let endpoint = Endpoint::server(server_config, bind)?;
    let local = endpoint.local_addr()?;

    println!("[server] local UDP listener bound on {local}");
    println!("[server] certificate: {}", cert_out.display());
    println!("[server] key: {}", key_out.display());
    println!(
        "[server] certificate blake3 fingerprint: {}",
        hex_encode(&fp)
    );

    let mapping = if no_upnp {
        None
    } else {
        let config = Config {
            enable_upnp: true,
            enable_pcp: false,
            enable_nat_pmp: false,
            protocol: Protocol::Udp,
        };
        let client = PortmapperClient::new(config);
        let mut external_rx = client.watch_external_address();
        let local_port = NonZeroU16::new(local.port()).context("local port is zero")?;
        client.update_local_port(local_port);
        let external = wait_for_mapping(&client, &mut external_rx).await?;
        Some((client, external_rx, external))
    };

    let mut addrs = Vec::new();
    addrs.push(SocketAddr::from(([127, 0, 0, 1], local.port())));
    if let Some(ip) = local_ipv4() {
        let lan = SocketAddr::from((ip, local.port()));
        if !addrs.contains(&lan) {
            addrs.push(lan);
        }
    }
    if let Some((_, _, external)) = &mapping {
        let external = SocketAddr::V4(*external);
        if !addrs.contains(&external) {
            addrs.push(external);
        }
    }
    let ticket = Ticket {
        fingerprint: fp,
        addrs,
    }
    .encode();

    println!();
    if let Some((_, _, external)) = &mapping {
        println!("UPnP UDP mapping active");
        println!("  local:    0.0.0.0:{}", local.port());
        println!("  EXTERNAL: {}:{}", external.ip(), external.port());
        if let Some(ip) = local_ipv4() {
            println!("  LAN:      {ip}:{}", local.port());
        }
    } else {
        println!("UPnP disabled (--no-upnp)");
        println!("  local:    0.0.0.0:{}", local.port());
    }
    println!();
    println!("ticket: {ticket}");
    println!();
    println!("Ping from this machine or your VPS:");
    println!("  cargo run --release --example noq_portmapper -- client \\");
    println!("    --ticket {ticket} \\");
    println!("    --rounds 5");
    println!();
    println!("Waiting for incoming QUIC pings (Ctrl-C to stop and remove mapping)...");
    io::stdout().flush()?;

    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                println!("\nShutdown signal received, removing UPnP mapping...");
                break;
            }
            incoming = endpoint.accept() => {
                match incoming {
                    Some(incoming) => {
                        tokio::spawn(async move {
                            if let Err(err) = handle_incoming(incoming).await {
                                eprintln!("[server] connection error: {err:#}");
                            }
                        });
                    }
                    None => break,
                }
            }
        }
    }

    endpoint.close(0u32.into(), b"shutdown");
    if let Some((client, mut external_rx, _)) = mapping {
        client.deactivate();
        let wait_release = async {
            loop {
                let current = *external_rx.borrow_and_update();
                if current.is_none() {
                    break;
                }
                if external_rx.changed().await.is_err() {
                    break;
                }
            }
        };
        match tokio::time::timeout(Duration::from_secs(3), wait_release).await {
            Ok(()) => {
                // portmapper clears its watcher just before sending the UPnP
                // DeletePortMapping request; give the SOAP call time to finish.
                tokio::time::sleep(Duration::from_millis(750)).await;
                println!("UPnP mapping removed.");
            }
            Err(_) => eprintln!("warning: timed out waiting for mapping removal"),
        }
    }
    Ok(())
}

async fn wait_for_mapping(
    client: &PortmapperClient,
    external_rx: &mut watch::Receiver<Option<SocketAddrV4>>,
) -> Result<SocketAddrV4> {
    let deadline = Instant::now() + MAPPING_TIMEOUT;
    loop {
        let current = *external_rx.borrow_and_update();
        if let Some(addr) = current {
            return Ok(addr);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            bail!(
                "UPnP mapping did not succeed within {}s (try RUST_LOG=portmapper=debug)",
                MAPPING_TIMEOUT.as_secs()
            );
        }
        match tokio::time::timeout(remaining.min(RETRY_INTERVAL), external_rx.changed()).await {
            Ok(Ok(())) => continue,
            Ok(Err(_)) => bail!("portmapper service stopped unexpectedly"),
            Err(_) => {
                if Instant::now() >= deadline {
                    continue;
                }
                eprintln!("UPnP mapping not ready yet, retrying...");
                client.procure_mapping();
            }
        }
    }
}

fn key_path_for(cert_out: &std::path::Path) -> PathBuf {
    cert_out.with_extension("key.der")
}

fn load_or_generate_cert(
    cert_out: &std::path::Path,
    key_out: &std::path::Path,
    regenerate: bool,
) -> Result<(CertificateDer<'static>, PrivatePkcs8KeyDer<'static>)> {
    if !regenerate && cert_out.exists() && key_out.exists() {
        let cert_bytes = fs::read(cert_out)
            .with_context(|| format!("failed to read certificate {}", cert_out.display()))?;
        let key_bytes = fs::read(key_out)
            .with_context(|| format!("failed to read private key {}", key_out.display()))?;
        return Ok((
            CertificateDer::from(cert_bytes),
            PrivatePkcs8KeyDer::from(key_bytes),
        ));
    }

    let (cert_der, key_der) = generate_self_signed_cert()?;
    for path in [cert_out, key_out] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
    }
    fs::write(cert_out, cert_der.as_ref())
        .with_context(|| format!("failed to write certificate to {}", cert_out.display()))?;
    fs::write(key_out, key_der.secret_pkcs8_der())
        .with_context(|| format!("failed to write private key to {}", key_out.display()))?;
    Ok((cert_der, key_der))
}

fn generate_self_signed_cert() -> Result<(CertificateDer<'static>, PrivatePkcs8KeyDer<'static>)> {
    let cert = rcgen::generate_simple_self_signed(vec![SERVER_NAME.to_string()])?;
    let cert_der = cert.cert.der().clone();
    let key_der = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    Ok((cert_der, key_der))
}

fn fingerprint(cert_der: &CertificateDer<'_>) -> [u8; 32] {
    *blake3::hash(cert_der.as_ref()).as_bytes()
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn handle_incoming(incoming: noq::Incoming) -> Result<()> {
    let remote = incoming.remote_address();
    let connecting = incoming
        .accept()
        .map_err(|err| anyhow!("failed to accept incoming connection: {err}"))?;

    // On the server side into_0rtt() always succeeds; it enables 0.5-RTT data.
    let (connection, _zero_rtt_accepted) = connecting
        .into_0rtt()
        .map_err(|_| anyhow!("server into_0rtt unexpectedly failed"))?;
    println!("[server] incoming QUIC connection from {remote}");

    while let Ok((send, recv)) = connection.accept_bi().await {
        let is_0rtt = recv.is_0rtt();
        tokio::spawn(async move {
            if let Err(err) = handle_stream(send, recv, is_0rtt, remote).await {
                eprintln!("[server] stream error from {remote}: {err:#}");
            }
        });
    }

    // Keep the connection handle alive long enough for session tickets to be
    // delivered to the client.
    let _ = connection.closed().await;
    Ok(())
}

async fn handle_stream(
    mut send: SendStream,
    mut recv: RecvStream,
    is_0rtt: bool,
    remote: SocketAddr,
) -> Result<()> {
    let data = recv.read_to_end(16).await?;
    ensure!(
        data == b"ping",
        "unexpected payload from {remote}: {:?}",
        String::from_utf8_lossy(&data)
    );
    println!("[server] ping from {remote}: is_0rtt={is_0rtt}");
    send.write_all(b"pong").await?;
    send.finish()?;
    Ok(())
}

async fn run_client(ticket: Ticket, rounds: usize) -> Result<()> {
    ensure!(!ticket.addrs.is_empty(), "ticket contains no addresses");
    if rounds == 0 {
        return Ok(());
    }
    let endpoint = make_client_endpoint(&ticket)?;
    println!("[client] fingerprint: {}", hex_encode(&ticket.fingerprint));
    println!(
        "[client] addresses: {}",
        ticket
            .addrs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    );

    let mut accepted = 0usize;
    let mut rejected = 0usize;
    let mut full = 0usize;

    // Round 0 resolves which ticket address works (local or external) with a
    // full handshake, then pings over that connection.
    let started = Instant::now();
    let (addr, connection) = tokio::time::timeout(
        Duration::from_secs(10),
        connect_first(&endpoint, &ticket.addrs, SERVER_NAME),
    )
    .await
    .context("timed out connecting to any ticket address")??;
    println!("[client] connected via {addr}");
    ping_pong(&connection).await?;
    println!(
        "round  0: {:<17} {:>8.2} ms",
        RoundKind::FullHandshake.as_str(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    full += 1;
    settle_and_close(&connection).await;

    for round in 1..rounds {
        let started = Instant::now();
        let outcome = ping_round(&endpoint, addr).await?;
        let elapsed = started.elapsed();

        match outcome.kind {
            RoundKind::ZeroRttAccepted => accepted += 1,
            RoundKind::ZeroRttRejected => rejected += 1,
            RoundKind::FullHandshake => full += 1,
        }

        println!(
            "round {round:>2}: {:<17} {:>8.2} ms",
            outcome.kind.as_str(),
            elapsed.as_secs_f64() * 1000.0
        );
        settle_and_close(&outcome.connection).await;
    }

    println!(
        "summary: accepted={accepted} rejected={rejected} full_handshake={full} rounds={rounds}"
    );
    endpoint.wait_idle().await;
    Ok(())
}

async fn connect_first(
    endpoint: &Endpoint,
    addrs: &[SocketAddr],
    server_name: &str,
) -> Result<(SocketAddr, Connection)> {
    let mut tasks = JoinSet::new();
    let mut next = 0usize;
    let mut last_err: Option<anyhow::Error> = None;
    let mut stagger = tokio::time::interval(Duration::from_millis(250));
    stagger.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        if tasks.is_empty() && next >= addrs.len() {
            return Err(
                last_err.unwrap_or_else(|| anyhow!("could not connect to any ticket address"))
            );
        }
        tokio::select! {
            Some(res) = tasks.join_next(), if !tasks.is_empty() => {
                match res {
                    Ok(Ok((addr, connection))) => {
                        tasks.abort_all();
                        return Ok((addr, connection));
                    }
                    Ok(Err(err)) => last_err = Some(err),
                    Err(err) => last_err = Some(anyhow!("connect task failed: {err}")),
                }
            }
            _ = stagger.tick(), if next < addrs.len() => {
                let addr = addrs[next];
                next += 1;
                let endpoint = endpoint.clone();
                let server_name = server_name.to_string();
                tasks.spawn(async move {
                    let connecting = endpoint
                        .connect(addr, &server_name)
                        .with_context(|| format!("failed to start connection to {addr}"))?;
                    let connection = connecting
                        .await
                        .with_context(|| format!("failed to connect to {addr}"))?;
                    Ok::<(SocketAddr, Connection), anyhow::Error>((addr, connection))
                });
            }
        }
    }
}

fn make_client_endpoint(ticket: &Ticket) -> Result<Endpoint> {
    let mut tls_config = rustls::ClientConfig::builder_with_provider(ring_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(PinnedCertVerifier::new(ticket.fingerprint))
        .with_no_client_auth();

    tls_config.alpn_protocols = vec![ALPN.to_vec()];
    // Required for sending 0-RTT data on outgoing connections.
    tls_config.enable_early_data = true;
    // In-memory ticket cache; the default is also 256 entries, set it explicitly.
    tls_config.resumption = rustls::client::Resumption::in_memory_sessions(256);

    let crypto = noq::crypto::rustls::QuicClientConfig::try_from(tls_config)?;
    let client_config = ClientConfig::new(Arc::new(crypto));

    let bind_addr: SocketAddr = if ticket.addrs.iter().all(|addr| addr.is_ipv6()) {
        "[::]:0".parse()?
    } else {
        "0.0.0.0:0".parse()?
    };
    let endpoint = Endpoint::client(bind_addr)?;
    endpoint.set_default_client_config(client_config);
    Ok(endpoint)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RoundKind {
    ZeroRttAccepted,
    ZeroRttRejected,
    FullHandshake,
}

impl RoundKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::ZeroRttAccepted => "accepted 0-RTT",
            Self::ZeroRttRejected => "rejected 0-RTT",
            Self::FullHandshake => "full handshake",
        }
    }
}

struct RoundOutcome {
    kind: RoundKind,
    connection: Connection,
}

async fn ping_round(endpoint: &Endpoint, addr: SocketAddr) -> Result<RoundOutcome> {
    let connecting = endpoint
        .connect(addr, SERVER_NAME)
        .with_context(|| format!("failed to start connection to {addr}"))?;

    match connecting.into_0rtt() {
        Ok((connection, zero_rtt_accepted)) => {
            let (mut send, recv) = connection.open_bi().await?;

            // Send "ping" immediately, before waiting for the handshake to finish.
            let early_write = async {
                send.write_all(b"ping").await?;
                send.finish()?;
                Ok::<(), anyhow::Error>(())
            }
            .await;

            if zero_rtt_accepted.await {
                early_write.context("early write failed despite 0-RTT being accepted")?;
                expect_pong(read_pong(recv).await?)?;
                Ok(RoundOutcome {
                    kind: RoundKind::ZeroRttAccepted,
                    connection,
                })
            } else {
                // The server rejected our early data and discarded the stream.
                // The connection itself still completes its handshake; retry on
                // a fresh 1-RTT stream.
                drop(early_write);
                ping_pong(&connection).await?;
                Ok(RoundOutcome {
                    kind: RoundKind::ZeroRttRejected,
                    connection,
                })
            }
        }
        Err(connecting) => {
            // No usable session ticket (first connection) or 0-RTT not possible.
            let connection = connecting.await?;
            ping_pong(&connection).await?;
            Ok(RoundOutcome {
                kind: RoundKind::FullHandshake,
                connection,
            })
        }
    }
}

async fn ping_pong(connection: &Connection) -> Result<()> {
    let (mut send, recv) = connection.open_bi().await?;
    send.write_all(b"ping").await?;
    send.finish()?;
    expect_pong(read_pong(recv).await?)
}

async fn read_pong(mut recv: RecvStream) -> Result<Vec<u8>> {
    recv.read_to_end(16).await.map_err(|err| match err {
        ReadToEndError::Read(ReadError::ZeroRttRejected) => anyhow!("0-RTT rejected"),
        other => anyhow!("failed to read pong: {other}"),
    })
}

fn expect_pong(pong: Vec<u8>) -> Result<()> {
    ensure!(
        pong == b"pong",
        "expected pong, got {:?}",
        String::from_utf8_lossy(&pong)
    );
    Ok(())
}

async fn settle_and_close(connection: &Connection) {
    // Keep the connection around long enough to receive fresh session tickets
    // and let the handshake be confirmed before closing it.
    let _ = tokio::time::timeout(Duration::from_secs(2), connection.handshake_confirmed()).await;
    let rtt = connection
        .rtt(PathId::ZERO)
        .unwrap_or(Duration::from_millis(20));
    tokio::time::sleep(rtt * 2 + Duration::from_millis(20)).await;
    connection.close(0u32.into(), b"done");
}

#[allow(deprecated)]
fn ring_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Verifies that the presented self-signed certificate has a pinned BLAKE3
/// fingerprint, and still validates the TLS handshake signature.
#[derive(Debug)]
struct PinnedCertVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
    fingerprint: [u8; 32],
}

impl PinnedCertVerifier {
    fn new(fingerprint: [u8; 32]) -> Arc<Self> {
        Arc::new(Self {
            provider: ring_provider(),
            fingerprint,
        })
    }
}

impl ServerCertVerifier for PinnedCertVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let actual = fingerprint(end_entity);
        if actual == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "server certificate fingerprint mismatch".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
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

fn local_ipv4() -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    match sock.local_addr().ok()? {
        SocketAddr::V4(addr) => Some(*addr.ip()),
        SocketAddr::V6(_) => None,
    }
}
