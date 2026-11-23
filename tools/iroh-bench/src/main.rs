//! Measures iroh against TLS over TCP for media-like streams.
//!
//! Phase 0's measurement ([pairing.md](../../specs/pairing.md#measuring-the-transport)):
//! `serve` runs on the machine being measured and answers both transports;
//! `fetch` runs on the other end and prints one JSON line per result.
//!
//! The protocol is the same on both transports. A stream carries requests one
//! after another: an 8-byte big-endian length, answered by that many bytes.
//! The length `u64::MAX` asks instead for the server's CPU time so far, in
//! microseconds, so a step can report what it cost the server.
//!
//! Every result names the cipher suite its connection used (`cipher_used`).
//! rustls reports it for TLS over TCP; iroh doesn't, so its QUIC packet keys
//! are counted per suite instead ([`Counted`]).

use std::{
    net::SocketAddr,
    path::PathBuf,
    str::FromStr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand, ValueEnum};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr,
    endpoint::{Connection, presets},
};
use serde::Serialize;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        self, CipherSuite, CipherSuiteCommon, ClientConfig, ServerConfig, SupportedCipherSuite,
        Tls13CipherSuite,
        crypto::{
            CryptoProvider,
            cipher::{AeadKey, Iv},
        },
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
        quic,
    },
};

// musl's own allocator is slow under threads; mimalloc keeps the numbers about the transport.
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

const ALPN: &[u8] = b"bosh/bench/1";
const CPU_REQUEST: u64 = u64::MAX;
const BLOCK: usize = 1 << 20;
static DATA: [u8; BLOCK] = [0xA5; BLOCK];

#[derive(Parser)]
#[command(about = "Measures iroh against TLS over TCP for media-like streams")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Answer both transports until stopped.
    Serve {
        /// UDP port for iroh.
        #[arg(long, default_value_t = 7700)]
        iroh_port: u16,
        /// TCP port for TLS.
        #[arg(long, default_value_t = 7701)]
        tls_port: u16,
        #[command(flatten)]
        net: NetArgs,
        /// Keep the iroh key here, so the endpoint id stays the same across runs.
        #[arg(long, default_value = "bench.key")]
        key_file: PathBuf,
    },
    /// Measure against a server.
    Fetch {
        #[arg(long, value_enum)]
        transport: Transport,
        /// TLS: the server's host:port. iroh: a direct address to try (repeatable).
        #[arg(long)]
        addr: Vec<SocketAddr>,
        /// iroh: the server's endpoint id.
        #[arg(long)]
        id: Option<EndpointId>,
        /// iroh: the relay the server is reachable through, as its `serve` line reports.
        #[arg(long)]
        remote_relay: Option<RelayUrl>,
        /// A label copied into every result line.
        #[arg(long, default_value = "")]
        label: String,
        /// iroh, bulk and ramp: separate connections, each from its own endpoint (as
        /// several servers pulling from one source), with the streams or players
        /// shared out among them in turn. TLS already opens one per stream.
        #[arg(long, default_value_t = 1)]
        connections: usize,
        #[command(flatten)]
        net: NetArgs,
        #[command(subcommand)]
        mode: Mode,
    },
}

#[derive(clap::Args, Clone)]
struct NetArgs {
    /// Relay: "none", "n0" for n0's public relays, or a relay URL.
    #[arg(long, default_value = "none")]
    relay: String,
    /// iroh: use the relay only, with no direct paths.
    #[arg(long)]
    relay_only: bool,
    /// Preferred cipher, on both transports.
    #[arg(long, value_enum, default_value_t = Cipher::Default)]
    cipher: Cipher,
    /// iroh: a PEM CA certificate to trust for the relay's QUIC address discovery,
    /// for a relay of our own with a certificate from a private CA.
    #[arg(long)]
    relay_ca: Option<PathBuf>,
}

#[derive(Clone, Copy, ValueEnum, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Transport {
    Iroh,
    Tls,
}

#[derive(Clone, Copy, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
enum Cipher {
    /// rustls's own order (AES-256-GCM first).
    Default,
    Aes128,
    Chacha,
}

#[derive(Subcommand, Clone)]
enum Mode {
    /// Streams fetching as fast as they can.
    Bulk {
        #[arg(long, default_value_t = 1)]
        streams: usize,
        #[arg(long, default_value_t = 15)]
        secs: u64,
    },
    /// Paced players at a bitrate, more each step, until one stalls.
    Ramp {
        #[arg(long)]
        rate_mbps: f64,
        /// Player counts to try, in order.
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "1,2,3,4,6,8,10,12,16,20,24,32"
        )]
        steps: Vec<usize>,
        #[arg(long, default_value_t = 40)]
        step_secs: u64,
        /// Seconds of video in each fetched chunk.
        #[arg(long, default_value_t = 6.0)]
        chunk_secs: f64,
        /// How far ahead of playback a player fetches.
        #[arg(long, default_value_t = 18.0)]
        ahead_secs: f64,
    },
    /// Connection setup, time to the first byte, and (iroh) time to a direct path.
    Setup {
        #[arg(long, default_value_t = 10)]
        count: usize,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    rustls::crypto::ring::default_provider()
        .install_default()
        .map_err(|_| anyhow!("crypto provider already installed"))?;
    match Cli::parse().command {
        Command::Serve {
            iroh_port,
            tls_port,
            net,
            key_file,
        } => serve(iroh_port, tls_port, net, key_file).await,
        Command::Fetch {
            transport,
            addr,
            id,
            remote_relay,
            label,
            connections,
            net,
            mode,
        } => {
            let target = Target {
                transport,
                addrs: addr,
                id,
                remote_relay,
                net,
            };
            fetch(target, label, connections, mode).await
        }
    }
}

// ---------- shared ----------

fn cpu_micros() -> u64 {
    // SAFETY: getrusage writes into the zeroed struct we own.
    unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut ru);
        let t = |tv: libc::timeval| tv.tv_sec as u64 * 1_000_000 + tv.tv_usec as u64;
        t(ru.ru_utime) + t(ru.ru_stime)
    }
}

fn provider(cipher: Cipher) -> CryptoProvider {
    use rustls::crypto::ring::cipher_suite::*;
    let mut p = rustls::crypto::ring::default_provider();
    match cipher {
        Cipher::Default => {}
        // QUIC needs AES-128-GCM available for its initial packets, so it stays in the list.
        Cipher::Aes128 => p.cipher_suites = vec![TLS13_AES_128_GCM_SHA256],
        Cipher::Chacha => {
            p.cipher_suites = vec![TLS13_CHACHA20_POLY1305_SHA256, TLS13_AES_128_GCM_SHA256]
        }
    }
    p.cipher_suites = p.cipher_suites.into_iter().map(counted).collect();
    p
}

/// A suite's QUIC algorithm, counting the packet keys made with it.
///
/// QUIC's initial packets always use AES-128-GCM, whatever is negotiated; the
/// handshake's and the data's keys use the negotiated suite. So the suite in
/// use is the one other than AES-128-GCM with keys made, or AES-128-GCM if
/// there is none.
struct Counted {
    suite: CipherSuite,
    inner: &'static dyn quic::Algorithm,
    keys: AtomicU64,
}

static COUNTED: Mutex<Vec<&'static Counted>> = Mutex::new(Vec::new());

impl quic::Algorithm for Counted {
    fn packet_key(&self, key: AeadKey, iv: Iv) -> Box<dyn quic::PacketKey> {
        self.keys.fetch_add(1, Ordering::Relaxed);
        self.inner.packet_key(key, iv)
    }
    fn header_protection_key(&self, key: AeadKey) -> Box<dyn quic::HeaderProtectionKey> {
        self.inner.header_protection_key(key)
    }
    fn aead_key_len(&self) -> usize {
        self.inner.aead_key_len()
    }
    fn fips(&self) -> bool {
        self.inner.fips()
    }
}

/// Wraps a suite's QUIC algorithm in a [`Counted`]. The bench makes a handful
/// of providers per run, so leaking them is fine.
fn counted(s: SupportedCipherSuite) -> SupportedCipherSuite {
    let SupportedCipherSuite::Tls13(t) = s else {
        return s;
    };
    let Some(inner) = t.quic else { return s };
    let c: &'static Counted = Box::leak(Box::new(Counted {
        suite: t.common.suite,
        inner,
        keys: AtomicU64::new(0),
    }));
    COUNTED.lock().unwrap().push(c);
    SupportedCipherSuite::Tls13(Box::leak(Box::new(Tls13CipherSuite {
        common: CipherSuiteCommon {
            suite: t.common.suite,
            hash_provider: t.common.hash_provider,
            confidentiality_limit: t.common.confidentiality_limit,
        },
        hkdf_provider: t.hkdf_provider,
        aead_alg: t.aead_alg,
        quic: Some(c),
    })))
}

/// The suites iroh made data keys with in this process, as "+"-joined names.
fn iroh_suites() -> String {
    let mut used: Vec<CipherSuite> = Vec::new();
    for c in COUNTED.lock().unwrap().iter() {
        if c.keys.load(Ordering::Relaxed) > 0 && !used.contains(&c.suite) {
            used.push(c.suite);
        }
    }
    if used.len() > 1 {
        used.retain(|&s| s != CipherSuite::TLS13_AES_128_GCM_SHA256);
    }
    suite_names(&used)
}

fn suite_names(suites: &[CipherSuite]) -> String {
    suites
        .iter()
        .map(|s| match s {
            CipherSuite::TLS13_AES_128_GCM_SHA256 => "aes128".to_string(),
            CipherSuite::TLS13_AES_256_GCM_SHA384 => "aes256".to_string(),
            CipherSuite::TLS13_CHACHA20_POLY1305_SHA256 => "chacha".to_string(),
            other => format!("{other:?}"),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn relay_mode(relay: &str) -> Result<RelayMode> {
    Ok(match relay {
        "none" => RelayMode::Disabled,
        "n0" => RelayMode::Default,
        url => RelayMode::Custom(RelayMap::from_iter([RelayUrl::from_str(url)?])),
    })
}

async fn endpoint(net: &NetArgs, port: u16, key: SecretKey) -> Result<Endpoint> {
    let mut b = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .crypto_provider(Arc::new(provider(net.cipher)))
        .relay_mode(relay_mode(&net.relay)?)
        .alpns(vec![ALPN.to_vec()])
        .clear_ip_transports();
    if let Some(path) = &net.relay_ca {
        use rustls::pki_types::pem::PemObject;
        let roots = CertificateDer::pem_file_iter(path)
            .with_context(|| format!("reading {}", path.display()))?
            .collect::<Result<Vec<_>, _>>()?;
        b = b.ca_tls_config(iroh::tls::CaTlsConfig::custom_roots(roots));
    }
    if !net.relay_only {
        b = b
            .bind_addr(SocketAddr::from(([0, 0, 0, 0], port)))
            .map_err(|e| anyhow!("{e}"))?;
    }
    let ep = b.bind().await.map_err(|e| anyhow!("binding iroh: {e:#}"))?;
    if net.relay != "none" {
        tokio::time::timeout(Duration::from_secs(10), ep.online())
            .await
            .context("relay not reached within 10 s")?;
    }
    Ok(ep)
}

// ---------- serve ----------

async fn serve(iroh_port: u16, tls_port: u16, net: NetArgs, key_file: PathBuf) -> Result<()> {
    let key = match std::fs::read_to_string(&key_file) {
        Ok(s) => SecretKey::from_str(s.trim()).context("reading key file")?,
        Err(_) => {
            let k = SecretKey::generate();
            let hex: String = k.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
            std::fs::write(&key_file, hex)?;
            k
        }
    };
    let ep = endpoint(&net, iroh_port, key).await?;

    let cert = rcgen::generate_simple_self_signed(vec!["bench".into()])?;
    let tls = ServerConfig::builder_with_provider(Arc::new(provider(net.cipher)))
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.cert.der().clone()],
            PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
        )?;
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let listener = TcpListener::bind(("0.0.0.0", tls_port)).await?;

    let addr = ep.addr();
    println!(
        "{}",
        serde_json::json!({
            "serving": true,
            "id": ep.id().to_string(),
            "iroh_addrs": addr.ip_addrs().map(|a| a.to_string()).collect::<Vec<_>>(),
            "relay": addr.relay_urls().next().map(|u| u.to_string()),
            "tls_port": tls_port,
            "cpus": std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0),
        })
    );

    let iroh_task = tokio::spawn(async move {
        while let Some(incoming) = ep.accept().await {
            tokio::spawn(async move {
                let Ok(accepting) = incoming.accept() else {
                    return;
                };
                let Ok(conn) = accepting.await else { return };
                while let Ok((send, recv)) = conn.accept_bi().await {
                    tokio::spawn(answer(recv, send));
                }
            });
        }
    });
    let tls_task = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let _ = tcp.set_nodelay(true);
                if let Ok(stream) = acceptor.accept(tcp).await {
                    let (r, w) = tokio::io::split(stream);
                    let _ = answer(r, w).await;
                }
            });
        }
    });
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = iroh_task => {}
        _ = tls_task => {}
    }
    Ok(())
}

async fn answer(
    mut r: impl AsyncRead + Unpin,
    mut w: impl AsyncWrite + Unpin,
) -> std::io::Result<()> {
    loop {
        let len = match r.read_u64().await {
            Ok(len) => len,
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        if len == CPU_REQUEST {
            w.write_u64(cpu_micros()).await?;
        } else {
            let mut left = len;
            while left > 0 {
                let n = left.min(BLOCK as u64) as usize;
                w.write_all(&DATA[..n]).await?;
                left -= n as u64;
            }
        }
        w.flush().await?;
    }
}

// ---------- fetch ----------

struct Target {
    transport: Transport,
    addrs: Vec<SocketAddr>,
    id: Option<EndpointId>,
    remote_relay: Option<RelayUrl>,
    net: NetArgs,
}

type Reader = Box<dyn AsyncRead + Unpin + Send>;
type Writer = Box<dyn AsyncWrite + Unpin + Send>;

#[derive(Clone)]
enum Conn {
    Iroh(Connection),
    Tls(SocketAddr, Arc<ClientConfig>),
}

impl Conn {
    /// Opens a stream, with the suite TLS over TCP negotiated for it (iroh's is
    /// per process, from [`iroh_suites`]).
    async fn open(&self) -> Result<(Reader, Writer, Option<String>)> {
        Ok(match self {
            Conn::Iroh(c) => {
                let (s, r) = c.open_bi().await?;
                (Box::new(r), Box::new(s), None)
            }
            Conn::Tls(addr, cfg) => {
                let tcp = TcpStream::connect(addr).await?;
                tcp.set_nodelay(true)?;
                let tls = TlsConnector::from(cfg.clone())
                    .connect(ServerName::try_from("bench")?, tcp)
                    .await?;
                let suite = tls
                    .get_ref()
                    .1
                    .negotiated_cipher_suite()
                    .map(|s| suite_names(&[s.suite()]));
                let (r, w) = tokio::io::split(tls);
                (Box::new(r), Box::new(w), suite)
            }
        })
    }

    /// The selected path: "direct", "relay" or "tcp", with iroh's round trip.
    fn path(&self) -> (String, Option<f64>) {
        match self {
            Conn::Tls(..) => ("tcp".into(), None),
            Conn::Iroh(c) => {
                let paths = c.paths();
                match paths.iter().find(|p| p.is_selected()) {
                    Some(p) => {
                        let kind = match p.remote_addr() {
                            TransportAddr::Ip(_) => "direct",
                            TransportAddr::Relay(_) => "relay",
                            _ => "other",
                        };
                        (kind.into(), c.rtt(p.id()).map(|d| d.as_secs_f64() * 1e3))
                    }
                    None => ("none".into(), None),
                }
            }
        }
    }
}

struct Stream {
    r: Reader,
    w: Writer,
    buf: Vec<u8>,
    suite: Option<String>,
}

impl Stream {
    async fn open(conn: &Conn) -> Result<Self> {
        let (r, w, suite) = conn.open().await?;
        Ok(Self {
            r,
            w,
            buf: vec![0; 256 * 1024],
            suite,
        })
    }

    /// The cipher suite this stream's connection used.
    fn cipher_used(&self) -> String {
        self.suite.clone().unwrap_or_else(iroh_suites)
    }

    async fn get(&mut self, len: u64) -> Result<()> {
        self.w.write_u64(len).await?;
        self.w.flush().await?;
        let mut left = len;
        while left > 0 {
            let want = left.min(self.buf.len() as u64) as usize;
            let n = self.r.read(&mut self.buf[..want]).await?;
            if n == 0 {
                bail!("server closed the stream");
            }
            left -= n as u64;
        }
        Ok(())
    }

    async fn server_cpu(&mut self) -> Result<u64> {
        self.w.write_u64(CPU_REQUEST).await?;
        self.w.flush().await?;
        Ok(self.r.read_u64().await?)
    }
}

async fn connect(t: &Target, ep: Option<&Endpoint>) -> Result<Conn> {
    match t.transport {
        Transport::Tls => {
            let addr = *t
                .addrs
                .first()
                .context("--addr host:port is needed for tls")?;
            let p = Arc::new(provider(t.net.cipher));
            let cfg = ClientConfig::builder_with_provider(p.clone())
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AnyCert(p)))
                .with_no_client_auth();
            Ok(Conn::Tls(addr, Arc::new(cfg)))
        }
        Transport::Iroh => {
            let ep = ep.context("no endpoint")?;
            let id = t.id.context("--id is needed for iroh")?;
            let mut addrs: Vec<TransportAddr> =
                t.addrs.iter().map(|a| TransportAddr::Ip(*a)).collect();
            if let RelayMode::Custom(map) = relay_mode(&t.net.relay)? {
                addrs.extend(map.urls::<Vec<_>>().into_iter().map(TransportAddr::Relay));
            }
            if let Some(url) = &t.remote_relay {
                let relay = TransportAddr::Relay(url.clone());
                if !addrs.contains(&relay) {
                    addrs.push(relay);
                }
            }
            let conn = ep
                .connect(EndpointAddr::from_parts(id, addrs), ALPN)
                .await
                .map_err(|e| anyhow!("connecting: {e:#}"))?;
            Ok(Conn::Iroh(conn))
        }
    }
}

/// One connection per endpoint for iroh; one TLS "connection" (its config) for TLS.
async fn connect_all(t: &Target, n: usize) -> Result<(Vec<Endpoint>, Vec<Conn>)> {
    let mut eps = Vec::new();
    let mut conns = Vec::new();
    match t.transport {
        Transport::Tls => conns.push(connect(t, None).await?),
        Transport::Iroh => {
            for _ in 0..n {
                let ep = endpoint(&t.net, 0, SecretKey::generate()).await?;
                conns.push(connect(t, Some(&ep)).await?);
                eps.push(ep);
            }
        }
    }
    for c in &conns {
        settle(c).await;
    }
    Ok((eps, conns))
}

/// The first connection's path and round trip, and how many of them all are direct.
fn paths(conns: &[Conn]) -> serde_json::Value {
    let (path, rtt) = conns[0].path();
    let direct = conns.iter().filter(|c| c.path().0 == "direct").count();
    serde_json::json!({ "path": path, "rtt_ms": rtt, "direct_connections": direct })
}

async fn fetch(t: Target, label: String, connections: usize, mode: Mode) -> Result<()> {
    if connections == 0 {
        bail!("--connections must be at least 1");
    }
    if connections > 1 && t.transport == Transport::Tls {
        bail!("--connections is for iroh; TLS already opens one connection per stream");
    }
    if connections > 1 && matches!(mode, Mode::Setup { .. }) {
        bail!("--connections is for bulk and ramp");
    }
    let base = serde_json::json!({
        "label": label,
        "transport": t.transport,
        "cipher": t.net.cipher,
        "relay": t.net.relay,
        "relay_only": t.net.relay_only,
        "connections": connections,
    });
    let emit = |kind: &str, v: serde_json::Value| {
        let mut out = base.clone();
        out["kind"] = kind.into();
        out.as_object_mut()
            .unwrap()
            .extend(v.as_object().unwrap().clone());
        println!("{out}");
    };

    let mut eps = Vec::new();
    match mode {
        Mode::Setup { count } => {
            let ep = match t.transport {
                Transport::Iroh => Some(endpoint(&t.net, 0, SecretKey::generate()).await?),
                Transport::Tls => None,
            };
            for i in 0..count {
                let start = Instant::now();
                let conn = connect(&t, ep.as_ref()).await?;
                let mut s = Stream::open(&conn).await?;
                s.get(1).await?;
                let first_byte = start.elapsed();
                let mut to_direct = None;
                if let Conn::Iroh(_) = conn {
                    let until = Instant::now() + Duration::from_secs(10);
                    while Instant::now() < until {
                        if conn.path().0 == "direct" {
                            to_direct = Some(start.elapsed().as_secs_f64() * 1e3);
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
                let (path, rtt) = conn.path();
                emit(
                    "setup",
                    serde_json::json!({
                        "i": i,
                        "first_byte_ms": first_byte.as_secs_f64() * 1e3,
                        "direct_after_ms": to_direct,
                        "path": path,
                        "rtt_ms": rtt,
                        "cipher_used": s.cipher_used(),
                    }),
                );
                if let Conn::Iroh(c) = &conn {
                    c.close(0u32.into(), b"done");
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            eps.extend(ep);
        }
        Mode::Bulk { streams, secs } => {
            let (e, conns) = connect_all(&t, connections).await?;
            eps = e;
            let mut ctl = Stream::open(&conns[0]).await?;
            let (s0, c0, t0) = (ctl.server_cpu().await?, cpu_micros(), Instant::now());
            let deadline = t0 + Duration::from_secs(secs);
            let mut tasks = Vec::new();
            for i in 0..streams {
                let conn = conns[i % conns.len()].clone();
                tasks.push(tokio::spawn(async move {
                    let mut s = Stream::open(&conn).await?;
                    let mut bytes = 0u64;
                    while Instant::now() < deadline {
                        s.get(8 << 20).await?;
                        bytes += 8 << 20;
                    }
                    anyhow::Ok(bytes)
                }));
            }
            let mut bytes = 0;
            for task in tasks {
                bytes += task.await??;
            }
            let wall = t0.elapsed().as_secs_f64();
            let (s1, c1) = (ctl.server_cpu().await?, cpu_micros());
            let mut v = serde_json::json!({
                "streams": streams,
                "secs": wall,
                "mbps": bytes as f64 * 8.0 / wall / 1e6,
                "server_cpu_pct": (s1 - s0) as f64 / 1e4 / wall,
                "client_cpu_pct": (c1 - c0) as f64 / 1e4 / wall,
                "cipher_used": ctl.cipher_used(),
            });
            v.as_object_mut()
                .unwrap()
                .extend(paths(&conns).as_object().unwrap().clone());
            emit("bulk", v);
        }
        Mode::Ramp {
            rate_mbps,
            steps,
            step_secs,
            chunk_secs,
            ahead_secs,
        } => {
            let (e, conns) = connect_all(&t, connections).await?;
            eps = e;
            let mut ctl = Stream::open(&conns[0]).await?;
            let mut best = 0;
            for &players in &steps {
                let (s0, c0, t0) = (ctl.server_cpu().await?, cpu_micros(), Instant::now());
                let deadline = t0 + Duration::from_secs(step_secs);
                let mut tasks = Vec::new();
                for i in 0..players {
                    let conn = conns[i % conns.len()].clone();
                    tasks.push(tokio::spawn(async move {
                        play(&conn, rate_mbps, chunk_secs, ahead_secs, deadline).await
                    }));
                }
                let mut sum = Played::default();
                for task in tasks {
                    let p = task.await??;
                    sum.bytes += p.bytes;
                    sum.stalls += p.stalls;
                    sum.stalled_secs += p.stalled_secs;
                    sum.startup_secs = sum.startup_secs.max(p.startup_secs);
                }
                let wall = t0.elapsed().as_secs_f64();
                let (s1, c1) = (ctl.server_cpu().await?, cpu_micros());
                let ok = sum.stalls == 0;
                let mut v = serde_json::json!({
                    "rate_mbps": rate_mbps,
                    "players": players,
                    "ok": ok,
                    "stalls": sum.stalls,
                    "stalled_secs": sum.stalled_secs,
                    "worst_startup_secs": sum.startup_secs,
                    "mbps": sum.bytes as f64 * 8.0 / wall / 1e6,
                    "server_cpu_pct": (s1 - s0) as f64 / 1e4 / wall,
                    "client_cpu_pct": (c1 - c0) as f64 / 1e4 / wall,
                    "cipher_used": ctl.cipher_used(),
                });
                v.as_object_mut()
                    .unwrap()
                    .extend(paths(&conns).as_object().unwrap().clone());
                emit("ramp", v);
                if !ok {
                    break;
                }
                best = players;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            emit(
                "ramp_result",
                serde_json::json!({ "rate_mbps": rate_mbps, "most_players": best }),
            );
        }
    }
    for ep in eps {
        ep.close().await;
    }
    Ok(())
}

/// Waits briefly for iroh to settle on a path before measuring.
async fn settle(conn: &Conn) {
    if let Conn::Iroh(_) = conn {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && conn.path().0 != "direct" {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

#[derive(Default)]
struct Played {
    bytes: u64,
    stalls: u32,
    stalled_secs: f64,
    startup_secs: f64,
}

/// One player: fetches chunks of `chunk_secs` of video at `rate_mbps`, at most
/// `ahead_secs` ahead of playback. A chunk that arrives after its playing time
/// is a stall; playback waits for it, as a real player would.
async fn play(
    conn: &Conn,
    rate_mbps: f64,
    chunk_secs: f64,
    ahead_secs: f64,
    deadline: Instant,
) -> Result<Played> {
    let mut s = Stream::open(conn).await?;
    let chunk = (rate_mbps * 1e6 / 8.0 * chunk_secs) as u64;
    let start = Instant::now();
    s.get(chunk).await?;
    let mut out = Played {
        bytes: chunk,
        startup_secs: start.elapsed().as_secs_f64(),
        ..Default::default()
    };
    let mut play_start = Instant::now();
    let mut i = 1u32;
    while Instant::now() < deadline {
        let due = play_start + Duration::from_secs_f64(chunk_secs * i as f64);
        let earliest = due
            .checked_sub(Duration::from_secs_f64(ahead_secs))
            .unwrap_or(due);
        if Instant::now() < earliest {
            tokio::time::sleep_until(earliest.into()).await;
            if Instant::now() >= deadline {
                break;
            }
        }
        s.get(chunk).await?;
        out.bytes += chunk;
        let done = Instant::now();
        if done > due {
            out.stalls += 1;
            out.stalled_secs += (done - due).as_secs_f64();
            play_start += done - due;
        }
        i += 1;
    }
    Ok(out)
}

/// Accepts the server's self-signed certificate; the bench measures cost, not trust.
#[derive(Debug)]
struct AnyCert(Arc<CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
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
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
