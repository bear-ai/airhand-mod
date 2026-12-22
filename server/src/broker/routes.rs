//! Optional TURN rendezvous on the already authenticated signalling connection.
//! No new control codes or shared signalling private keys.
use super::Broker;
use airhand_link::wire::{read_packet, write_frame};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use quinn::{Connection, RecvStream, SendStream};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    sync::Semaphore,
    task::JoinSet,
    time::{Instant, timeout},
};

const TTL: u64 = 3600;
type Stream = (SendStream, RecvStream);
struct Leg {
    at: Instant,
    stream: Stream,
    ids: Vec<String>,
}
#[derive(Default)]
pub(super) struct Pair {
    pending: [Option<Leg>; 2],
    issued: Option<Instant>,
    retry: [Option<Leg>; 2],
    last_retry: Option<Instant>,
    retry_count: u32,
}
struct Node {
    id: String,
    addr: String,
    secret: String,
}
struct Pool {
    codes: Vec<u32>,
    active: Option<String>,
    analytics: Option<admin::Analytics>,
    nodes: Vec<Node>,
    api: Arc<Semaphore>,
}

fn cloudflare_for_sessions() -> bool {
    std::env::var("AIRHAND_CLOUDFLARE_ACCESS").as_deref() == Ok("sessions")
}

// Both legs must belong to the same started session. Keep other TURN
// providers behind the existing fixed-code allowlist, including mixed requests.
fn allow_node(id: &str, listed: bool, sessions: bool) -> bool {
    listed || (sessions && id == "cloudflare")
}

#[test]
fn session_access_is_scoped_to_cloudflare() {
    assert!(allow_node("cloudflare", false, true));
    assert!(!allow_node("cloudflare", false, false));
    assert!(!allow_node("vps", false, true));
    assert!(allow_node("vps", true, true));
    assert!(allow_node("vps", true, false));
}

impl Pool {
    fn parse(v: Value) -> Result<Self> {
        let codes: Vec<u32> = serde_json::from_value(v["allowedFixedCodes"].clone())?;
        ensure!(
            codes.len() <= 1024
                && codes
                    .iter()
                    .all(|c| (airhand_proto::CODE_MIN..=airhand_proto::CODE_MAX).contains(c)),
            "expected allowed fixed codes"
        );
        let mut nodes: Vec<Node> = vec![];
        for n in v["nodes"].as_array().context("expected nodes")? {
            let get = |k: &str| {
                n[k].as_str()
                    .filter(|s| !s.is_empty())
                    .context("missing TURN property")
                    .map(String::from)
            };
            let id = get("id")?;
            ensure!(
                id.len() <= 32
                    && id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                    && (id == "cloudflare" || nodes.iter().all(|x| x.id != id)),
                "invalid or duplicate node"
            );
            let addr = if id == "cloudflare" {
                let key = get("keyId")?;
                ensure!(
                    key.len() <= 128 && nodes.iter().all(|n| n.id != "cloudflare" || n.addr != key)
                );
                ensure!(key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
                key
            } else {
                let addr = get("address")?;
                let a: SocketAddr = addr.parse().context("expected TURN IPv4:port")?;
                ensure!(a.is_ipv4() && a.port() >= 1024);
                addr
            };
            let secret = get("secret")?;
            ensure!(
                (24..=512).contains(&secret.len()) && secret.bytes().all(|b| b.is_ascii_graphic()),
                "TURN secret too short"
            );
            nodes.push(Node { id, addr, secret });
        }
        let cloud: Vec<_> = nodes.iter().filter(|n| n.id == "cloudflare").collect();
        ensure!(
            cloud.len() <= 32 && nodes.len() - cloud.len() + usize::from(!cloud.is_empty()) <= 6
        );
        let active = match v["activeKey"].as_str() {
            Some(id) => {
                ensure!(cloud.iter().any(|n| n.addr == id));
                Some(id.to_owned())
            }
            None => cloud.first().map(|n| n.addr.clone()),
        };
        let analytics = admin::Analytics::parse(&v["analytics"])?;
        Ok(Self {
            codes,
            active,
            analytics,
            nodes,
            api: Arc::new(Semaphore::new(8)),
        })
    }
}

impl Node {
    fn issue(&self) -> Result<Value> {
        if self.id == "cloudflare" {
            let url = format!(
                "https://rtc.live.cloudflare.com/v1/turn/keys/{}/credentials/generate-ice-servers",
                self.addr
            );
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(10)))
                .build()
                .into();
            let v: Value = agent
                .post(url)
                .header("Authorization", format!("Bearer {}", self.secret))
                .send_json(json!({"ttl":TTL}))?
                .body_mut()
                .with_config()
                .limit(32768)
                .read_json()?;
            let s = v["iceServers"]
                .as_array()
                .and_then(|a| {
                    a.iter().find(|x| {
                        x["urls"].as_array().is_some_and(|u| {
                            u.iter()
                                .any(|x| x == "turn:turn.cloudflare.com:3478?transport=udp")
                        })
                    })
                })
                .context("missing Cloudflare TURN UDP")?;
            return Ok(json!([
                self.id,
                "turn.cloudflare.com:3478",
                s["username"].as_str().context("username")?,
                s["credential"].as_str().context("credential")?
            ]));
        }
        // coturn --use-auth-secret (TURN REST API).
        let user = format!(
            "{}:{:016x}",
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() + TTL,
            rand::random::<u64>()
        );
        let key = ring::hmac::Key::new(
            ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY,
            self.secret.as_bytes(),
        );
        let password = STANDARD.encode(ring::hmac::sign(&key, user.as_bytes()).as_ref());
        Ok(json!([self.id, self.addr, user, password]))
    }
}

pub(super) async fn serve(b: Arc<Broker>, store: Arc<Store>, conn: Connection, cid: u64) {
    let mut jobs = JoinSet::new();
    loop {
        tokio::select! {
            Some(_)=jobs.join_next()=>{},
            s=conn.accept_bi(),if jobs.len()<8=>{
                let Ok(stream)=s else{break};
                jobs.spawn(timeout(Duration::from_secs(55),join(b.clone(),store.current.read().unwrap().clone(),cid,stream)));
            }
        }
    }
}

async fn join(b: Arc<Broker>, pool: Arc<Pool>, cid: u64, mut stream: Stream) -> Result<()> {
    let data = timeout(Duration::from_secs(3), read_packet(&mut stream.1, 512))
        .await??
        .context("missing request")?;
    let (magic, sid, ids): (String, u64, Vec<String>) = serde_json::from_slice(&data)?;
    let retry = magic == "routes/cf/2";
    ensure!((magic == "routes/1" && ids.len() <= 6) || (retry && ids == ["cloudflare"]));
    let sessions_enabled = cloudflare_for_sessions();
    let ([mut host, mut ctrl], mut ended, listed) = {
        let mut sessions = b.sessions.lock();
        let s = sessions.get_mut(&sid).context("closed")?;
        ensure!(s.started());
        let listed = pool.codes.contains(&s.code) && b.bindings.lock().contains(s.code);
        ensure!(listed || (sessions_enabled && pool.active.is_some()));
        let side = if s.host.0 == cid {
            0
        } else {
            ensure!(s.ctrl.0 == cid);
            1
        };
        if side == 1 {
            ensure!(
                ids.iter()
                    .any(|id| allow_node(id, listed, sessions_enabled))
            );
        }
        let p = &mut s.routes;
        // The host parks a single retry leg. Only a matching controller
        // request can trigger issuance, never a host polling on its own.
        let pending = if retry {
            ensure!(pool.active.is_some());
            &mut p.retry
        } else {
            ensure!(
                p.issued
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2900))
            );
            &mut p.pending
        };
        for (i, leg) in pending.iter_mut().enumerate() {
            if leg.as_ref().is_some_and(|l| {
                l.at.elapsed() > Duration::from_secs(if retry && i == 0 { 3100 } else { 20 })
            }) {
                *leg = None;
            }
        }
        if retry && side == 0 {
            pending[0] = None;
        }
        ensure!(pending[side].is_none());
        pending[side] = Some(Leg {
            stream,
            at: Instant::now(),
            ids,
        });
        if pending[1 - side].is_none() {
            return Ok(());
        }
        let legs = pending.each_mut().map(|l| l.take().unwrap());
        if retry {
            if p.last_retry
                .is_some_and(|t| t.elapsed() > Duration::from_secs(90))
            {
                p.retry_count = 0;
            }
            ensure!(p.last_retry.is_none_or(
                |t| t.elapsed() >= Duration::from_secs(if p.retry_count >= 3 { 25 } else { 2 })
            ));
            p.last_retry = Some(Instant::now());
            p.retry_count = p.retry_count.saturating_add(1);
        } else {
            p.issued = Some(Instant::now());
            p.retry_count = 0;
            p.last_retry = None;
        }
        (legs, s.ended.subscribe(), listed)
    };
    let permit = pool.api.clone().try_acquire_owned()?;
    let ids = std::mem::take(&mut ctrl.ids);
    let issue = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut a = vec![];
        let mut b = vec![];
        for node in &pool.nodes {
            if !allow_node(&node.id, listed, sessions_enabled)
                || !ids.contains(&node.id)
                || (node.id == "cloudflare" && pool.active.as_ref() != Some(&node.addr))
            {
                continue;
            }
            if let (Ok(x), Ok(y)) = (node.issue(), node.issue()) {
                a.push(x);
                b.push(y)
            } else {
                tracing::warn!(node=%node.id,"TURN credentials unavailable");
            }
        }
        (a, b)
    });
    let (a, c) = tokio::select! { _=ended.changed()=>return Ok(()), r=issue=>r? };
    let len = a.len();
    tracing::info!(
        retry,
        count = len,
        cloudflare = a.iter().any(|n| n[0] == "cloudflare"),
        "TURN credentials issued"
    );
    async fn allocate(s: &mut Stream, creds: Vec<Value>) -> Result<Vec<Option<SocketAddr>>> {
        write_frame(&mut s.0, &serde_json::to_vec(&creds)?).await?;
        Ok(serde_json::from_slice(
            &read_packet(&mut s.1, 1024).await?.context("closed")?,
        )?)
    }
    let (ha, ca) = tokio::try_join!(allocate(&mut host.stream, a), allocate(&mut ctrl.stream, c))?;
    ensure!(ha.len() == len && ca.len() == len);
    tracing::info!(
        retry,
        paired = ha
            .iter()
            .zip(&ca)
            .filter(|(a, b)| a.is_some() && b.is_some())
            .count(),
        "TURN allocations exchanged"
    );
    write_frame(&mut host.stream.0, &serde_json::to_vec(&ca)?).await?;
    write_frame(&mut ctrl.stream.0, &serde_json::to_vec(&ha)?).await?;
    host.stream.0.finish()?;
    ctrl.stream.0.finish()?;
    Ok(())
}

#[path = "route_admin.rs"]
mod admin;
pub(crate) use admin::Store;
