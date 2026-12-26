//! AbrTunnel core (abrtc) — TCP + Noise (PSK) + multiplexed streams.
//!
//! Protocol (after a Noise_NNpsk0 handshake keyed by the shared token):
//!   frame = [type u8][stream_id u32][payload...]   (length-prefixed, encrypted)
//!   OPEN  -> server asks client to dial service `name` and join it to stream_id
//!   DATA  -> bytes of that stream
//!   FIN   -> close stream
//!   PING  -> keepalive (echoed)
//!
//! Both directions may multiplex over the single encrypted connection.
//! Server binds public services (e.g. 127.0.0.1:1080), client dials local
//! targets (e.g. 127.0.0.1:1080 of xray).

use anyhow::{anyhow, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};

const T_OPEN: u8 = 1;
const T_DATA: u8 = 2;
const T_FIN: u8 = 3;
const T_PING: u8 = 4;
const T_HELLO: u8 = 6;
const PROTO_VER: u8 = 2;
const MAX_FRAME: usize = 65535 + 64;
const NOISE: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_CONNECTIONS: usize = 64;
const MAX_STREAMS: usize = 256;
const MAX_HANDSHAKES: usize = 16;

static CONN_SEM: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
static HS_SEM: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
fn conn_sem() -> &'static Arc<tokio::sync::Semaphore> {
    CONN_SEM.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS)))
}
fn hs_sem() -> &'static Arc<tokio::sync::Semaphore> {
    HS_SEM.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(MAX_HANDSHAKES)))
}


fn rnd() -> u64 {
    use std::io::Read;
    use std::sync::atomic::{AtomicU64, Ordering};
    static S: AtomicU64 = AtomicU64::new(0);
    let mut x = S.load(Ordering::Relaxed);
    if x == 0 {
        let mut b = [0u8; 8];
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let _ = f.read_exact(&mut b);
        }
        x = u64::from_le_bytes(b) | 1;
    }
    let z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    S.store(z, Ordering::Relaxed);
    let mut z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// DATA payload: [u16 data_len][data][random padding 0..32]
fn pad(data: &[u8]) -> Vec<u8> {
    if data.len() > 65535 {
        return data.to_vec();
    }
    let mut v = Vec::with_capacity(2 + data.len() + 32);
    v.extend_from_slice(&(data.len() as u16).to_be_bytes());
    v.extend_from_slice(data);
    let mut r = rnd();
    r ^= r << 13;
    r ^= r >> 7;
    r ^= r << 17;
    let extra = (r % 9) as usize;
    for i in 0..extra {
        v.push((r >> (i % 8)) as u8);
    }
    v
}

fn unpad(p: &[u8]) -> &[u8] {
    if p.len() >= 2 {
        let n = u16::from_be_bytes([p[0], p[1]]) as usize;
        if n + 2 <= p.len() {
            return &p[2..2 + n];
        }
    }
    p
}

fn tune_socket(sock: &TcpStream) {
    use std::os::unix::io::AsRawFd;
    let _ = sock.set_nodelay(true);
    let fd = sock.as_raw_fd();
    unsafe {
        let t: libc::c_int = 25_000; // TCP_USER_TIMEOUT ms
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            18,
            &t as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as u32,
        );
        let n: libc::c_int = 16 * 1024; // TCP_NOTSENT_LOWAT
        libc::setsockopt(
            fd,
            libc::IPPROTO_TCP,
            25,
            &n as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as u32,
        );
    }
}

async fn drain_batch(rx: &mut mpsc::Receiver<Vec<u8>>, first: Vec<u8>) -> Vec<Vec<u8>> {
    let mut v = vec![first];
    let mut bytes: usize = v[0].len();
    while bytes < 128 * 1024 {
        match rx.try_recv() {
            Ok(m) => {
                bytes += m.len();
                v.push(m);
            }
            Err(_) => break,
        }
    }
    v
}

async fn write_many(
    wr: &mut OwnedWriteHalf,
    tr: &Arc<Mutex<snow::TransportState>>,
    msgs: &[Vec<u8>],
) -> Result<()> {
    let mut out = Vec::with_capacity(msgs.iter().map(|m| m.len() + 68).sum());
    for m in msgs {
        let mut ct = vec![0u8; m.len() + 64];
        let n = {
            let mut t = tr.lock().await;
            t.write_message(m, &mut ct)?
        };
        out.extend_from_slice(&(n as u32).to_be_bytes());
        out.extend_from_slice(&ct[..n]);
    }
    wr.write_all(&out).await?;
    Ok(())
}

fn psk_from(token: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"abrtunnel-v1:");
    h.update(token.as_bytes());
    let out = h.finalize();
    let mut k = [0u8; 32];
    k.copy_from_slice(&out);
    k
}

fn frame(t: u8, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(5 + payload.len());
    v.push(t);
    v.extend_from_slice(&id.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

// ─────────────────────────── secure framing ───────────────────────────

async fn read_frame(
    rd: &mut OwnedReadHalf,
    tr: &Arc<Mutex<snow::TransportState>>,
) -> Result<Vec<u8>> {
    let mut lb = [0u8; 4];
    rd.read_exact(&mut lb).await?;
    let len = u32::from_be_bytes(lb) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(anyhow!("bad frame length {len}"));
    }
    let mut ct = vec![0u8; len];
    rd.read_exact(&mut ct).await?;
    let mut out = vec![0u8; len];
    let n = {
        let mut t = tr.lock().await;
        t.read_message(&ct, &mut out)?
    };
    out.truncate(n);
    Ok(out)
}

async fn write_frame(
    wr: &mut OwnedWriteHalf,
    tr: &Arc<Mutex<snow::TransportState>>,
    plain: &[u8],
) -> Result<()> {
    let mut ct = vec![0u8; plain.len() + 64];
    let n = {
        let mut t = tr.lock().await;
        t.write_message(plain, &mut ct)?
    };
    let mut out = Vec::with_capacity(4 + n);
    out.extend_from_slice(&(n as u32).to_be_bytes());
    out.extend_from_slice(&ct[..n]);
    wr.write_all(&out).await?;
    Ok(())
}

// ─────────────────────────── handshake ───────────────────────────

async fn hs_initiator(sock: &mut TcpStream, psk: &[u8; 32]) -> Result<snow::TransportState> {
    let params = NOISE.parse()?;
    let mut hs = snow::Builder::new(params).psk(0, psk).build_initiator()?;
    let mut buf = vec![0u8; 1024];
    let n = hs.write_message(&[], &mut buf)?;
    sock.write_all(&(n as u16).to_be_bytes()).await?;
    sock.write_all(&buf[..n]).await?;

    let mut lb = [0u8; 2];
    sock.read_exact(&mut lb).await?;
    let len = u16::from_be_bytes(lb) as usize;
    let mut rbuf = vec![0u8; len];
    sock.read_exact(&mut rbuf).await?;
    let mut out = vec![0u8; 1024];
    hs.read_message(&rbuf, &mut out)?;
    Ok(hs.into_transport_mode()?)
}

async fn hs_responder(sock: &mut TcpStream, psk: &[u8; 32]) -> Result<snow::TransportState> {
    let params = NOISE.parse()?;
    let mut hs = snow::Builder::new(params).psk(0, psk).build_responder()?;
    let mut lb = [0u8; 2];
    sock.read_exact(&mut lb).await?;
    let len = u16::from_be_bytes(lb) as usize;
    let mut rbuf = vec![0u8; len];
    sock.read_exact(&mut rbuf).await?;
    let mut out = vec![0u8; 1024];
    hs.read_message(&rbuf, &mut out)?;

    let mut buf = vec![0u8; 1024];
    let n = hs.write_message(&[], &mut buf)?;
    sock.write_all(&(n as u16).to_be_bytes()).await?;
    sock.write_all(&buf[..n]).await?;
    Ok(hs.into_transport_mode()?)
}

// ─────────────────────────── server ───────────────────────────

struct ServerCtx {
    tx: mpsc::Sender<Vec<u8>>,
    streams: Mutex<HashMap<u32, mpsc::Sender<Vec<u8>>>>,
    next_id: AtomicU32,
}

async fn handle_visitor(
    visitor: TcpStream,
    name: String,
    ctx: Arc<ServerCtx>,
) {
    if ctx.streams.lock().await.len() >= MAX_STREAMS {
        return;
    }
    let id = ctx.next_id.fetch_add(1, Ordering::Relaxed);
    let (vtx, mut vrx) = mpsc::channel::<Vec<u8>>(256);
    ctx.streams.lock().await.insert(id, vtx);
    let _ = ctx.tx.send(frame(T_OPEN, id, name.as_bytes())).await;

    let (mut vr, mut vw) = visitor.into_split();

    // visitor -> tunnel (half-close: FIN only; the map entry is removed when the peer's FIN arrives)
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 60000];
        loop {
            match vr.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(frame(T_DATA, id, &pad(&buf[..n]))).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = tx.send(frame(T_FIN, id, &[])).await;
    });

    // tunnel -> visitor
    tokio::spawn(async move {
        while let Some(d) = vrx.recv().await {
            if vw.write_all(&d).await.is_err() {
                break;
            }
        }
        let _ = vw.shutdown().await;
    });
}

async fn server_conn(
    mut sock: TcpStream,
    psk: [u8; 32],
    active: Arc<Mutex<Option<Arc<ServerCtx>>>>,
) -> Result<()> {
    let tr = {
        let _p = hs_sem()
            .acquire()
            .await
            .map_err(|_| anyhow!("handshake limiter closed"))?;
        tokio::time::timeout(HANDSHAKE_TIMEOUT, hs_responder(&mut sock, &psk))
            .await
            .map_err(|_| anyhow!("handshake timeout"))??
    };
    let (mut rd, wr) = sock.into_split();
    let tr = Arc::new(Mutex::new(tr));
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(512);

    let trw = tr.clone();
    tokio::spawn(async move {
        let mut w = wr;
        while let Some(msg) = rx.recv().await {
            let batch = drain_batch(&mut rx, msg).await;
            if write_many(&mut w, &trw, &batch).await.is_err() {
                break;
            }
        }
    });

    let ctx = Arc::new(ServerCtx {
        tx: tx.clone(),
        streams: Mutex::new(HashMap::new()),
        next_id: AtomicU32::new(1),
    });
    *active.lock().await = Some(ctx.clone());
    let _ = tx.send(frame(T_HELLO, 0, &[PROTO_VER])).await;

    let res: Result<()> = async {
        loop {
            let f = tokio::time::timeout(IDLE_TIMEOUT, read_frame(&mut rd, &tr))
                .await
                .map_err(|_| anyhow!("idle timeout"))??;
            if f.len() < 5 {
                continue;
            }
            let t = f[0];
            let id = u32::from_be_bytes([f[1], f[2], f[3], f[4]]);
            let payload = &f[5..];
            match t {
                T_DATA => {
                    let d = unpad(payload).to_vec();
                    let s = ctx.streams.lock().await.get(&id).cloned();
                    if let Some(s) = s {
                        let _ = s.send(d).await;
                    }
                }
                T_FIN => {
                    ctx.streams.lock().await.remove(&id);
                }
                T_PING => {
                    let _ = ctx.tx.send(frame(T_PING, id, &[])).await;
                }
                _ => {}
            }
        }
    }
    .await;

    {
        let mut a = active.lock().await;
        let cur = a.clone();
        if let Some(c) = cur {
            if Arc::ptr_eq(&c, &ctx) {
                *a = None;
            }
        }
    }
    res
}

async fn run_server(bind: String, token: String, services: HashMap<String, String>) -> Result<()> {
    let psk = psk_from(&token);
    let active: Arc<Mutex<Option<Arc<ServerCtx>>>> = Arc::new(Mutex::new(None));

    // bind the public service ports ONCE (survive client reconnects)
    for (name, b) in services.iter() {
        let l2 = TcpListener::bind(b)
            .await
            .map_err(|e| anyhow!("bind {b}: {e}"))?;
        let name = name.clone();
        let active = active.clone();
        tokio::spawn(async move {
            loop {
                match l2.accept().await {
                    Ok((v, _)) => {
                        let ctx = active.lock().await.clone();
                        if let Some(ctx) = ctx {
                            let name = name.clone();
                            tokio::spawn(async move {
                                handle_visitor(v, name, ctx).await;
                            });
                        }
                    }
                    Err(_) => break,
                }
            }
        });
    }

    let l = TcpListener::bind(&bind)
        .await
        .map_err(|e| anyhow!("bind {bind}: {e}"))?;
    eprintln!("abrtc server listening on {bind}");
    for (n, b) in services.iter() {
        eprintln!("  service {n} -> listen {b}");
    }
    loop {
        let (sock, peer) = match l.accept().await {
            Ok(v) => v,
            Err(e) => {
                eprintln!("server: accept error: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        tune_socket(&sock);
        let permit = match conn_sem().clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => {
                drop(sock);
                continue;
            }
        };
        let active = active.clone();
        tokio::spawn(async move {
            let _permit = permit;
            if let Err(e) = server_conn(sock, psk, active).await {
                eprintln!("server: conn {peer} ended: {e}");
            }
        });
    }
}

// ─────────────────────────── client ───────────────────────────

async fn client_once(
    remote: &str,
    psk: [u8; 32],
    targets: Arc<HashMap<String, String>>,
) -> Result<()> {
    let mut sock = TcpStream::connect(remote)
        .await
        .map_err(|e| anyhow!("connect {remote}: {e}"))?;
    tune_socket(&sock);
    let tr = {
        let _p = hs_sem()
            .acquire()
            .await
            .map_err(|_| anyhow!("handshake limiter closed"))?;
        tokio::time::timeout(HANDSHAKE_TIMEOUT, hs_initiator(&mut sock, &psk))
            .await
            .map_err(|_| anyhow!("handshake timeout"))??
    };
    let (mut rd, wr) = sock.into_split();
    let tr = Arc::new(Mutex::new(tr));
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(512);

    let trw = tr.clone();
    tokio::spawn(async move {
        let mut w = wr;
        while let Some(msg) = rx.recv().await {
            let batch = drain_batch(&mut rx, msg).await;
            if write_many(&mut w, &trw, &batch).await.is_err() {
                break;
            }
        }
    });

    let streams: Arc<Mutex<HashMap<u32, mpsc::Sender<Vec<u8>>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let _ = tx.send(frame(T_HELLO, 0, &[PROTO_VER])).await;

    // keepalive with jitter (18s..28s)
    {
        let txp = tx.clone();
        tokio::spawn(async move {
            loop {
                let j = 18 + (rnd() % 11);
                tokio::time::sleep(Duration::from_secs(j)).await;
                if txp.send(frame(T_PING, 0, &[])).await.is_err() {
                    break;
                }
            }
        });
    }

    loop {
        let f = tokio::time::timeout(IDLE_TIMEOUT, read_frame(&mut rd, &tr))
                .await
                .map_err(|_| anyhow!("idle timeout"))??;
        if f.len() < 5 {
            continue;
        }
        let t = f[0];
        let id = u32::from_be_bytes([f[1], f[2], f[3], f[4]]);
        let payload = &f[5..];
        match t {
            T_OPEN => {
                if streams.lock().await.len() >= MAX_STREAMS {
                    let _ = tx.send(frame(T_FIN, id, &[])).await;
                    continue;
                }
                let name = String::from_utf8_lossy(payload).to_string();
                let target = match targets.get(&name) {
                    Some(t) => t.clone(),
                    None => {
                        eprintln!("client: no target for service '{name}'");
                        let _ = tx.send(frame(T_FIN, id, &[])).await;
                        continue;
                    }
                };
                match TcpStream::connect(&target).await {
                    Ok(ts) => {
                        let (mut trd, mut twr) = ts.into_split();
                        let (ttx, mut trx) = mpsc::channel::<Vec<u8>>(256);
                        streams.lock().await.insert(id, ttx);
                        // tunnel -> target
                        tokio::spawn(async move {
                            while let Some(d) = trx.recv().await {
                                if twr.write_all(&d).await.is_err() {
                                    break;
                                }
                            }
                            let _ = twr.shutdown().await;
                        });
                        // target -> tunnel
                        let tx2 = tx.clone();
                        tokio::spawn(async move {
                            let mut buf = [0u8; 60000];
                            loop {
                                match trd.read(&mut buf).await {
                                    Ok(0) | Err(_) => break,
                                    Ok(n) => {
                                        if tx2
                                            .send(frame(T_DATA, id, &pad(&buf[..n])))
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                }
                            }
                            let _ = tx2.send(frame(T_FIN, id, &[])).await;
                        });
                    }
                    Err(e) => {
                        eprintln!("client: dial {target}: {e}");
                        let _ = tx.send(frame(T_FIN, id, &[])).await;
                    }
                }
            }
            T_DATA => {
                let d = unpad(payload).to_vec();
                let s = streams.lock().await.get(&id).cloned();
                if let Some(s) = s {
                    let _ = s.send(d).await;
                }
            }
            T_FIN => {
                streams.lock().await.remove(&id);
            }
            T_PING => {}
            T_HELLO => {
                if payload.first().copied() != Some(PROTO_VER) {
                    eprintln!("client: peer protocol {:?} (ours {PROTO_VER})", payload.first());
                }
            }
            _ => {}
        }
    }
}

async fn run_client(remote: String, token: String, targets: HashMap<String, String>) -> Result<()> {
    let psk = psk_from(&token);
    let targets = Arc::new(targets);
    let remotes: Vec<String> = remote
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if remotes.is_empty() {
        return Err(anyhow!("no --remote given"));
    }
    eprintln!("abrtc client -> {}", remotes.join(", "));
    for (n, a) in targets.iter() {
        eprintln!("  service {n} -> dial {a}");
    }
    let mut i = 0usize;
    loop {
        let r = &remotes[i % remotes.len()];
        match client_once(r, psk, targets.clone()).await {
            Ok(()) => eprintln!("client: {r} disconnected; trying next in 2s"),
            Err(e) => eprintln!("client: {r}: {e}; trying next in 2s"),
        }
        i += 1;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ─────────────────────────── CLI ───────────────────────────

fn usage() -> ! {
    eprintln!(
        "abrtc {} — AbrTunnel core (TCP + Noise PSK + mux)\n\n\
         USAGE:\n  \
         abrtc server --bind 0.0.0.0:4000 (--token TOKEN | --token-file FILE | ABRT_TOKEN=...) --service NAME=LISTEN_ADDR [...]\n  \
         abrtc client --remote IP:PORT (--token TOKEN | --token-file FILE | ABRT_TOKEN=...) --service NAME=TARGET_ADDR [...]\n\n\
         abrtc --version\n\n\
         NOTE: on the server a service's address is where visitors connect (bound locally);\n\
         \x20     on the client it is where the traffic is forwarded to.",
        env!("CARGO_PKG_VERSION")
    );
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        usage();
    }
    let role = args[1].clone();
    let mut bind = String::new();
    let mut remote = String::new();
    let mut token = String::new();
    let mut token_file = String::new();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("abrtc {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let mut services: HashMap<String, String> = HashMap::new();

    let mut i = 2;
    while i < args.len() {
        let key = args[i].as_str();
        let val = args.get(i + 1).cloned().unwrap_or_default();
        match key {
            "--bind" => bind = val,
            "--remote" => remote = val,
            "--token" => token = val,
            "--token-file" => token_file = val,
            "--service" => {
                if let Some((n, a)) = val.split_once('=') {
                    services.insert(n.to_string(), a.to_string());
                } else {
                    eprintln!("bad --service '{val}' (need NAME=ADDR)");
                    usage();
                }
            }
            "-h" | "--help" => usage(),
            other => {
                eprintln!("unknown argument: {other}");
                usage();
            }
        }
        i += 2;
    }

    if token.is_empty() {
        if !token_file.is_empty() {
            token = std::fs::read_to_string(&token_file)
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
        } else if let Ok(t) = std::env::var("ABRT_TOKEN") {
            token = t.trim().to_string();
        }
    }
    if token.is_empty() || services.is_empty() {
        eprintln!("--token and at least one --service are required");
        usage();
    }

    let res = match role.as_str() {
        "server" => {
            if bind.is_empty() {
                eprintln!("server needs --bind");
                usage();
            }
            run_server(bind, token, services).await
        }
        "client" => {
            if remote.is_empty() {
                eprintln!("client needs --remote");
                usage();
            }
            run_client(remote, token, services).await
        }
        _ => usage(),
    };
    if let Err(e) = res {
        eprintln!("fatal: {e}");
        std::process::exit(1);
    }
}
