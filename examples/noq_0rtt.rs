use std::{
    fs,
    net::SocketAddr,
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
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
};
use tracing_subscriber::EnvFilter;

const ALPN: &[u8] = b"highline-0rtt-test/v1";

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Accept connections and echo one 8-byte ping per bidirectional stream.
    Server {
        /// UDP address to bind.
        #[arg(long, default_value = "127.0.0.1:4433")]
        listen: SocketAddr,
        /// Where to write the generated self-signed certificate (DER).
        /// Defaults to `<crate>/examples/data/noq-0rtt-cert.der`, independent of cwd.
        #[arg(long)]
        cert_out: Option<PathBuf>,
        /// Ignore an existing self-signed identity and generate a new one.
        #[arg(long)]
        regenerate: bool,
        /// Refuse 0-RTT early data (useful for checking the fallback path).
        #[arg(long)]
        disable_0rtt: bool,
    },
    /// Connect repeatedly to a server and report which attempts used 0-RTT.
    Client {
        /// Server UDP address.
        #[arg(long, default_value = "127.0.0.1:4433")]
        addr: SocketAddr,
        /// Server name to validate the certificate against.
        #[arg(long, default_value = "localhost")]
        server_name: String,
        /// Trusted server certificate (DER).
        /// Defaults to `<crate>/examples/data/noq-0rtt-cert.der`, independent of cwd.
        #[arg(long, conflicts_with = "pin")]
        ca: Option<PathBuf>,
        /// Pin the server's self-signed certificate by its BLAKE3 fingerprint
        /// (hex), without using a CA / trusted-certificate file.
        #[arg(long, conflicts_with = "ca")]
        pin: Option<String>,
        /// Number of connections to attempt.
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
            listen,
            cert_out,
            regenerate,
            disable_0rtt,
        } => {
            let cert_out = cert_out.unwrap_or_else(default_cert_path);
            run_server(listen, cert_out, regenerate, disable_0rtt).await
        }
        Cmd::Client {
            addr,
            server_name,
            ca,
            pin,
            rounds,
        } => {
            let ca = if pin.is_some() {
                None
            } else {
                Some(ca.unwrap_or_else(default_cert_path))
            };
            let pin = pin.as_deref().map(parse_fingerprint).transpose()?;
            run_client(addr, server_name, ca, pin, rounds).await
        }
    }
}

/// Location for experiment data, anchored to the crate root so it does not
/// depend on the process working directory.
fn default_cert_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("data")
        .join("noq-0rtt-cert.der")
}

async fn run_server(
    listen: SocketAddr,
    cert_out: PathBuf,
    regenerate: bool,
    disable_0rtt: bool,
) -> Result<()> {
    let key_out = key_path_for(&cert_out);
    let (cert_der, key_der) = load_or_generate_cert(&cert_out, &key_out, regenerate)?;
    let fingerprint = fingerprint_hex(&cert_der);

    let mut tls_config = rustls::ServerConfig::builder_with_provider(ring_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![cert_der], key_der.into())?;
    tls_config.alpn_protocols = vec![ALPN.to_vec()];
    // QUIC only permits 0 or u32::MAX here. Zero disables acceptance of early data.
    tls_config.max_early_data_size = if disable_0rtt { 0 } else { u32::MAX };

    let crypto = noq::crypto::rustls::QuicServerConfig::try_from(tls_config)?;
    let server_config = ServerConfig::with_crypto(Arc::new(crypto));

    let endpoint = Endpoint::server(server_config, listen)?;
    println!("[server] certificate: {}", cert_out.display());
    println!("[server] key: {}", key_out.display());
    println!("[server] certificate blake3 fingerprint: {fingerprint}");
    println!(
        "[server] listening on {} (0-RTT {})",
        endpoint.local_addr()?,
        if disable_0rtt { "disabled" } else { "enabled" },
    );

    while let Some(incoming) = endpoint.accept().await {
        tokio::spawn(async move {
            if let Err(err) = handle_incoming(incoming).await {
                eprintln!("[server] connection error: {err:#}");
            }
        });
    }
    Ok(())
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
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])?;
    let cert_der = cert.cert.der().clone();
    let key_der = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    Ok((cert_der, key_der))
}

fn fingerprint(cert_der: &CertificateDer<'_>) -> [u8; 32] {
    *blake3::hash(cert_der.as_ref()).as_bytes()
}

fn fingerprint_hex(cert_der: &CertificateDer<'_>) -> String {
    let fp = fingerprint(cert_der);
    fp.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_fingerprint(hex: &str) -> Result<[u8; 32]> {
    if hex.len() != 64 {
        bail!("fingerprint must be 64 hex characters, got {}", hex.len());
    }
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16)
            .with_context(|| format!("invalid hex in fingerprint: {hex}"))?;
    }
    Ok(out)
}

async fn handle_incoming(incoming: noq::Incoming) -> Result<()> {
    let connecting = incoming
        .accept()
        .map_err(|err| anyhow!("failed to accept incoming connection: {err}"))?;

    // On the server side into_0rtt() always succeeds; it enables 0.5-RTT data.
    let (connection, _zero_rtt_accepted) = connecting
        .into_0rtt()
        .map_err(|_| anyhow!("server into_0rtt unexpectedly failed"))?;

    while let Ok((send, recv)) = connection.accept_bi().await {
        let is_0rtt = recv.is_0rtt();
        let result = handle_stream(send, recv, is_0rtt).await;
        if let Err(err) = result {
            eprintln!("[server] stream error: {err:#}");
        }
    }

    // Keep the connection handle alive until the client closes it so that
    // session tickets are flushed and received.
    let _ = connection.closed().await;
    Ok(())
}

async fn handle_stream(mut send: SendStream, mut recv: RecvStream, is_0rtt: bool) -> Result<()> {
    let data = recv.read_to_end(64).await?;
    let ping = parse_ping(&data).unwrap_or(0);
    println!(
        "[server] stream: is_0rtt={is_0rtt} ping={ping} len={}",
        data.len()
    );
    send.write_all(&data).await?;
    send.finish()?;
    Ok(())
}

async fn run_client(
    addr: SocketAddr,
    server_name: String,
    ca: Option<PathBuf>,
    pin: Option<[u8; 32]>,
    rounds: usize,
) -> Result<()> {
    let endpoint = make_client_endpoint(addr, ca.as_deref(), pin)?;

    let mut accepted = 0usize;
    let mut rejected = 0usize;
    let mut full = 0usize;

    for round in 0..rounds {
        let started = Instant::now();
        let outcome = run_round(&endpoint, addr, &server_name, round as u64).await?;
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

        // Keep the connection around long enough to receive fresh session
        // tickets and let the handshake be confirmed before closing it.
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            outcome.connection.handshake_confirmed(),
        )
        .await;
        let rtt = outcome
            .connection
            .rtt(PathId::ZERO)
            .unwrap_or(Duration::from_millis(20));
        tokio::time::sleep(rtt * 2 + Duration::from_millis(20)).await;
        outcome.connection.close(0u32.into(), b"done");
    }

    println!(
        "summary: accepted={accepted} rejected={rejected} full_handshake={full} rounds={rounds}"
    );
    endpoint.wait_idle().await;
    Ok(())
}

fn make_client_endpoint(
    addr: SocketAddr,
    ca: Option<&std::path::Path>,
    pin: Option<[u8; 32]>,
) -> Result<Endpoint> {
    let mut tls_config = if let Some(fingerprint) = pin {
        rustls::ClientConfig::builder_with_provider(ring_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(PinnedCertVerifier::new(fingerprint))
            .with_no_client_auth()
    } else {
        let ca = ca.context("missing --ca")?;
        let cert_bytes = fs::read(ca)
            .with_context(|| format!("failed to read CA certificate {}", ca.display()))?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(cert_bytes))?;

        rustls::ClientConfig::builder_with_provider(ring_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_no_client_auth()
    };

    tls_config.alpn_protocols = vec![ALPN.to_vec()];
    // Required for sending 0-RTT data on outgoing connections.
    tls_config.enable_early_data = true;
    // In-memory ticket cache; the default is also 256 entries, set it explicitly.
    tls_config.resumption = rustls::client::Resumption::in_memory_sessions(256);

    let crypto = noq::crypto::rustls::QuicClientConfig::try_from(tls_config)?;
    let client_config = ClientConfig::new(Arc::new(crypto));

    let bind_addr: SocketAddr = if addr.is_ipv6() {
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

async fn run_round(
    endpoint: &Endpoint,
    addr: SocketAddr,
    server_name: &str,
    ping: u64,
) -> Result<RoundOutcome> {
    let connecting = endpoint
        .connect(addr, server_name)
        .with_context(|| format!("failed to start connection to {addr}"))?;

    match connecting.into_0rtt() {
        Ok((connection, zero_rtt_accepted)) => {
            let payload = ping.to_be_bytes();
            let (mut send, recv) = connection.open_bi().await?;

            // Send the request immediately, before waiting for the handshake to finish.
            let early_write = async {
                send.write_all(&payload).await?;
                send.finish()?;
                Ok::<(), anyhow::Error>(())
            }
            .await;

            let accepted = zero_rtt_accepted.await;
            if accepted {
                early_write.context("early write failed despite 0-RTT being accepted")?;
                let echo = read_echo(recv).await?;
                ensure!(echo == ping, "echo mismatch: sent {ping}, got {echo}");
                Ok(RoundOutcome {
                    kind: RoundKind::ZeroRttAccepted,
                    connection,
                })
            } else {
                // The server rejected our early data and discarded the stream.
                // The connection itself still completes its handshake; retry on
                // a fresh 1-RTT stream.
                drop(early_write);
                let (mut send, recv) = connection.open_bi().await?;
                send.write_all(&payload).await?;
                send.finish()?;
                let echo = read_echo(recv).await?;
                ensure!(echo == ping, "echo mismatch: sent {ping}, got {echo}");
                Ok(RoundOutcome {
                    kind: RoundKind::ZeroRttRejected,
                    connection,
                })
            }
        }
        Err(connecting) => {
            // No usable session ticket (first connection) or 0-RTT not possible.
            let connection = connecting.await?;
            let (mut send, recv) = connection.open_bi().await?;
            let payload = ping.to_be_bytes();
            send.write_all(&payload).await?;
            send.finish()?;
            let echo = read_echo(recv).await?;
            ensure!(echo == ping, "echo mismatch: sent {ping}, got {echo}");
            Ok(RoundOutcome {
                kind: RoundKind::FullHandshake,
                connection,
            })
        }
    }
}

async fn read_echo(mut recv: RecvStream) -> Result<u64> {
    let data = recv.read_to_end(8).await.map_err(|err| match err {
        ReadToEndError::Read(ReadError::ZeroRttRejected) => anyhow!("0-RTT rejected"),
        other => anyhow!("failed to read echo: {other}"),
    })?;
    let bytes: [u8; 8] = data
        .try_into()
        .map_err(|v: Vec<u8>| anyhow!("expected 8 bytes, got {}", v.len()))?;
    Ok(u64::from_be_bytes(bytes))
}

fn parse_ping(data: &[u8]) -> Option<u64> {
    let bytes: [u8; 8] = data.try_into().ok()?;
    Some(u64::from_be_bytes(bytes))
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
