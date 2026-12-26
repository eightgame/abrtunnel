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
const MAX_FRAME: usize = 65535 + 64;
const NOISE: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";


fn rnd() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 ^ d.as_secs())
        .unwrap_or(0)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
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
    let extra = (r % 33) as usize;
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
    wr.flush().await?;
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
    let id = ctx.next_id.fetch_add(1, Ordering::Relaxed);
    let (vtx, mut vrx) = mpsc::channel::<Vec<u8>>(256);
    ctx.streams.lock().await.insert(id, vtx);
    let _ = ctx.tx.send(frame(T_OPEN, id, name.as_bytes())).await;

    let (mut vr, mut vw) = visitor.into_split();

    // visitor -> tunnel
    let tx = ctx.tx.clone();
    let ctx2 = ctx.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 32768];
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
        ctx2.streams.lock().await.remove(&id);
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
    let tr = hs_responder(&mut sock, &psk).await?;
    let (mut rd, wr) = sock.into_split();
    let tr = Arc::new(Mutex::new(tr));
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(512);

    let trw = tr.clone();
    tokio::spawn(async move {
        let mut w = wr;
        while let Some(msg) = rx.recv().await {
            if write_frame(&mut w, &trw, &msg).await.is_err() {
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

    let res: Result<()> = async {
        loop {
            let f = read_frame(&mut rd, &tr).await?;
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
        let (sock, peer) = l.accept().await?;
        let active = active.clone();
        tokio::spawn(async move {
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
    let tr = hs_initiator(&mut sock, &psk).await?;
    let (mut rd, wr) = sock.into_split();
    let tr = Arc::new(Mutex::new(tr));
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(512);

    let trw = tr.clone();
    tokio::spawn(async move {
        let mut w = wr;
        while let Some(msg) = rx.recv().await {
            if write_frame(&mut w, &trw, &msg).await.is_err() {
                break;
            }
        }
    });

    let streams: Arc<Mutex<HashMap<u32, mpsc::Sender<Vec<u8>>>>> =
        Arc::new(Mutex::new(HashMap::new()));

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
        let f = read_frame(&mut rd, &tr).await?;
        if f.len() < 5 {
            continue;
        }
        let t = f[0];
        let id = u32::from_be_bytes([f[1], f[2], f[3], f[4]]);
        let payload = &f[5..];
        match t {
            T_OPEN => {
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
                        let streams2 = streams.clone();
                        tokio::spawn(async move {
                            let mut buf = [0u8; 32768];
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
                            streams2.lock().await.remove(&id);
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
            _ => {}
        }
    }
}

async fn run_client(remote: String, token: String, targets: HashMap<String, String>) -> Result<()> {
    let psk = psk_from(&token);
    let targets = Arc::new(targets);
    eprintln!("abrtc client -> {remote}");
    for (n, a) in targets.iter() {
        eprintln!("  service {n} -> dial {a}");
    }
    loop {
        if let Err(e) = client_once(&remote, psk, targets.clone()).await {
            eprintln!("client: {e}; reconnecting in 2s");
        } else {
            eprintln!("client: disconnected; reconnecting in 2s");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

// ─────────────────────────── CLI ───────────────────────────

fn usage() -> ! {
    eprintln!(
        "abrtc {} — AbrTunnel core (TCP + Noise PSK + mux)\n\n\
         USAGE:\n  \
         abrtc server --bind 0.0.0.0:4000 --token TOKEN --service NAME=LISTEN_ADDR [--service ...]\n  \
         abrtc client --remote IP:PORT --token TOKEN --service NAME=TARGET_ADDR [--service ...]\n\n\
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
    let mut services: HashMap<String, String> = HashMap::new();

    let mut i = 2;
    while i < args.len() {
        let key = args[i].as_str();
        let val = args.get(i + 1).cloned().unwrap_or_default();
        match key {
            "--bind" => bind = val,
            "--remote" => remote = val,
            "--token" => token = val,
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
