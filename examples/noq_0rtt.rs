//! Verify 0-RTT with raw noq (QUIC) connections.
//!
//! Run a server:
//!   cargo run --release --example noq_0rtt -- server --listen 127.0.0.1:4433
//!
//! Run a client in another terminal:
//!   cargo run --release --example noq_0rtt -- client --addr 127.0.0.1:4433 --ca noq-0rtt-cert.der
//!
//! The first round performs a full handshake. Following rounds should use 0-RTT;
//! the server logs `is_0rtt=true` and the client prints `accepted 0-RTT`.

use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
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
        #[arg(long, conflicts_with = "insecure")]
        ca: Option<PathBuf>,
        /// Skip certificate verification (testing only).
        #[arg(long, conflicts_with = "ca")]
        insecure: bool,
        /// Number of connections to attempt.
        #[arg(long, default_value_t = 10)]
        rounds: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")))
        .init();

    match Args::parse().cmd {
        Cmd::Server {
            listen,
            cert_out,
            disable_0rtt,
        } => {
            let cert_out = cert_out.unwrap_or_else(default_cert_path);
            run_server(listen, cert_out, disable_0rtt).await
        }
        Cmd::Client {
            addr,
            server_name,
            ca,
            insecure,
            rounds,
        } => {
            let ca = if insecure {
                None
            } else {
                Some(ca.unwrap_or_else(default_cert_path))
            };
            run_client(addr, server_name, ca, insecure, rounds).await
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

async fn run_server(listen: SocketAddr, cert_out: PathBuf, disable_0rtt: bool) -> Result<()> {
    let (cert_der, key_der) = generate_self_signed_cert()?;
    if let Some(parent) = cert_out.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    fs::write(&cert_out, cert_der.as_ref())
        .with_context(|| format!("failed to write certificate to {}", cert_out.display()))?;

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
    println!(
        "[server] listening on {} (0-RTT {}), certificate written to {}",
        endpoint.local_addr()?,
        if disable_0rtt { "disabled" } else { "enabled" },
        cert_out.display()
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

fn generate_self_signed_cert() -> Result<(CertificateDer<'static>, PrivatePkcs8KeyDer<'static>)> {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()])?;
    let cert_der = cert.cert.der().clone();
    let key_der = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    Ok((cert_der, key_der))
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
    insecure: bool,
    rounds: usize,
) -> Result<()> {
    let endpoint = make_client_endpoint(addr, ca.as_deref(), insecure)?;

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
    insecure: bool,
) -> Result<Endpoint> {
    let mut tls_config = if insecure {
        rustls::ClientConfig::builder_with_provider(ring_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(SkipServerVerification::new())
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

/// Dummy verifier that accepts any server certificate. Testing only.
#[derive(Debug)]
struct SkipServerVerification(Arc<rustls::crypto::CryptoProvider>);

impl SkipServerVerification {
    fn new() -> Arc<Self> {
        Arc::new(Self(ring_provider()))
    }
}

impl ServerCertVerifier for SkipServerVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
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
            &self.0.signature_verification_algorithms,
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
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0
            .signature_verification_algorithms
            .supported_schemes()
    }
}
