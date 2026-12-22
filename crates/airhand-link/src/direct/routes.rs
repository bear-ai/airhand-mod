//! Extra media paths. The original authenticated connection remains in charge
//! of identity, input, files, reconnect and fallback throughout a session.
use super::{
    Paths, Via,
    controller::Diagnostics,
    host::Session,
    tls::{self, Cert},
};
use crate::{
    host::{Acks, Outbox, Request},
    lanes::{self, Feed},
    tasks::OwnedTask,
    wire::{read_packet, write_frame},
};
use airhand_proto::{SessionLane, datagram, handshake::RoutePolicy, session::HostMsg};
use anyhow::{Context, Result, ensure};
use quinn::{Connection, Endpoint};
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    sync::mpsc,
    task::JoinSet,
    time::{Instant, timeout},
};
use turn::client::{Client, ClientConfig};
use webrtc_util::Conn;

const SECOND: Duration = Duration::from_secs(1);
const ROTATE: Duration = Duration::from_secs(3000);
type Ticket = (String, String, String, String);

struct Allocation {
    client: Arc<Client>,
    socket: Option<Arc<dyn Conn + Send + Sync>>,
}
impl Drop for Allocation {
    fn drop(&mut self) {
        let client = self.client.clone();
        let socket = self.socket.take();
        tokio::spawn(async move {
            if let Some(s) = socket {
                let _ = timeout(SECOND, s.close()).await;
            }
            let _ = client.close().await;
        });
    }
}

fn public(a: SocketAddr) -> bool {
    #[cfg(test)]
    if a.ip().is_loopback() {
        return true;
    }
    let std::net::IpAddr::V4(ip) = a.ip() else {
        return false;
    };
    let [x, y, _, _] = ip.octets();
    a.port() >= 1024
        && !ip.is_loopback()
        && !ip.is_private()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && x > 0
        && x < 224
        && !(x == 100 && (64..128).contains(&y))
        && !(x == 198 && (18..=19).contains(&y))
}

async fn allocate((_, addr, username, password): Ticket) -> Result<Allocation> {
    let server = tokio::net::lookup_host(addr)
        .await?
        .find(|a| public(*a))
        .context("no public TURN address")?;
    let socket = UdpSocket::bind("0.0.0.0:0").await?;
    let mut a = Allocation {
        client: Arc::new(
            Client::new(ClientConfig {
                stun_serv_addr: server.to_string(),
                turn_serv_addr: server.to_string(),
                username,
                password,
                realm: String::new(),
                software: String::new(),
                rto_in_ms: 200,
                conn: Arc::new(socket),
                vnet: None,
            })
            .await?,
        ),
        socket: None,
    };
    a.client.listen().await?;
    a.socket = Some(Arc::new(a.client.allocate().await?));
    Ok(a)
}

use crate::{clock::now_us, telemetry::Window};
use std::sync::atomic::{AtomicU16, Ordering as LegOrder};
struct Link {
    leg: Arc<AtomicU16>,
    _leg_task: OwnedTask<()>,
    id: String,
    conn: Connection,
    _bridge: OwnedTask<()>,
    _endpoint: Endpoint,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.conn.close(0u32.into(), b"route closed");
    }
}

async fn establish(
    id: String,
    a: Allocation,
    peer: SocketAddr,
    host: bool,
    cert: Cert,
    pin: [u8; 32],
) -> Result<Link> {
    ensure!(public(peer));
    let client = a.client.clone();
    let leg = Arc::new(AtomicU16::new(u16::MAX));
    let measured = leg.clone();
    let leg_task = OwnedTask(tokio::spawn(async move {
        loop {
            tokio::time::sleep(SECOND * 3).await;
            let start = Instant::now();
            let ms = if matches!(
                tokio::time::timeout(SECOND * 2, client.send_binding_request()).await,
                Ok(Ok(_))
            ) {
                start.elapsed().as_millis().min(65534) as u16
            } else {
                u16::MAX
            };
            measured.store(ms, LegOrder::Relaxed);
        }
    }));
    // A connected loopback socket bridges Quinn's UDP interface to a single
    // TURN allocation. No plaintext media or public listener on this bridge.
    let local = "127.0.0.1:0".parse()?;
    let mut transport = tls::transport();
    transport.initial_rtt(Duration::from_millis(500));
    transport.max_idle_timeout(Some((SECOND * 25).try_into()?));
    let transport = Arc::new(transport);
    let ep = if host {
        let mut cfg = tls::server_config(&cert)?;
        cfg.transport_config(transport.clone());
        Endpoint::server(cfg, local)?
    } else {
        Endpoint::client(local)?
    };
    let bridge = UdpSocket::bind(local).await?;
    bridge.connect(ep.local_addr()?).await?;
    let addr = bridge.local_addr()?;
    let task = OwnedTask(tokio::spawn(async move {
        let socket = a.socket.as_ref().unwrap();
        if socket.send_to(&[0], peer).await.is_err() {
            return;
        }
        let (mut tx, mut rx) = ([0u8; 2048], [0u8; 2048]);
        loop {
            tokio::select! {
                result=bridge.recv(&mut tx)=>{
                    let Ok(n)=result else{break};
                    if socket.send_to(&tx[..n],peer).await.is_err(){break}
                }
                result=socket.recv_from(&mut rx)=>{
                    let Ok((n,src))=result else{break};
                    if src==peer && n>1 && bridge.send(&rx[..n]).await.is_err(){break}
                }
            }
        }
    }));
    let conn = if host {
        let c = ep.accept().await.context("closed")?.await?;
        ensure!(tls::peer_fingerprint(&c) == Some(pin));
        c
    } else {
        let mut cfg = tls::client_config(&cert, pin)?;
        cfg.transport_config(transport);
        ep.connect_with(cfg, addr, tls::SERVER_NAME)?.await?
    };
    Ok(Link {
        leg,
        _leg_task: leg_task,
        id,
        conn,
        _bridge: task,
        _endpoint: ep,
    })
}

struct Side {
    session: u64,
    paths: Paths,
    cert: Cert,
    pin: [u8; 32],
    ids: Vec<String>,
}
const CF: &str = "cloudflare";
fn retry_delay(failures: u32) -> Duration {
    SECOND
        * match failures {
            1 => 3,
            2 => 6,
            3 => 12,
            _ => 30,
        }
}
fn phase(diag: Option<&Diagnostics>, value: &'static str) {
    if let Some(d) = diag {
        d.cf.lock().unwrap().0 = value;
    }
}
impl Side {
    async fn links(
        &self,
        host: bool,
        retry: bool,
        diag: Option<&Diagnostics>,
    ) -> Result<JoinSet<Result<Link>>> {
        let (mut send, mut recv) = timeout(SECOND * 8, self.paths.relay().open_bi()).await??;
        let req = if retry {
            serde_json::to_vec(&("routes/cf/2", self.session, [CF]))?
        } else {
            serde_json::to_vec(&("routes/1", self.session, &self.ids))?
        };
        write_frame(&mut send, &req).await?;
        let data = read_packet(&mut recv, 16384).await?.context("no tickets")?;
        let tickets: Vec<Ticket> = serde_json::from_slice(&data)?;
        ensure!(tickets.len() <= 6);
        if !tickets.iter().any(|t| t.0 == CF) {
            phase(diag, "credentialsFailed");
        }
        let mut jobs = JoinSet::new();
        let mut rows = Vec::new();
        for (i, ticket) in tickets.into_iter().enumerate() {
            ensure!((!retry || ticket.0 == CF) && (host || self.ids.contains(&ticket.0)));
            if ticket.0 == CF {
                phase(diag, "allocating");
            }
            rows.push((ticket.0.clone(), None));
            jobs.spawn(async move { (i, timeout(SECOND * 15, allocate(ticket)).await) });
        }
        while let Some(result) = jobs.join_next().await {
            if let Ok((i, r)) = result {
                let cf = rows[i].0 == CF;
                match r {
                    Ok(Ok(a)) => {
                        rows[i].1 = Some(a);
                        if cf {
                            phase(diag, "exchange");
                        }
                    }
                    Err(_) if cf => phase(diag, "allocationTimeout"),
                    _ if cf => phase(diag, "allocationFailed"),
                    _ => {}
                }
            }
        }
        let addresses: Vec<_> = rows
            .iter()
            .map(|(_, a)| a.as_ref()?.socket.as_ref()?.local_addr().ok())
            .collect();
        write_frame(&mut send, &serde_json::to_vec(&addresses)?).await?;
        send.finish()?;
        let peers: Vec<Option<SocketAddr>> =
            serde_json::from_slice(&read_packet(&mut recv, 1024).await?.context("no peers")?)?;
        ensure!(peers.len() == rows.len());
        let mut links = JoinSet::new();
        for ((id, a), peer) in rows.into_iter().zip(peers) {
            let cf = id == CF;
            if cf && a.is_some() && peer.is_none() {
                phase(diag, "peerAllocation");
            }
            if let (Some(a), Some(peer)) = (a, peer) {
                let d = diag.filter(|_| cf).cloned();
                phase(d.as_ref(), "handshake");
                let dial = establish(id, a, peer, host, self.cert.clone(), self.pin);
                links.spawn(async move {
                    let r = timeout(SECOND * 20, dial).await;
                    match &r {
                        Err(_) => phase(d.as_ref(), "handshakeTimeout"),
                        Ok(Err(_)) => phase(d.as_ref(), "handshakeFailed"),
                        _ => {}
                    }
                    r?
                });
            }
        }
        Ok(links)
    }
}

pub(super) fn controller(
    session: u64,
    paths: Paths,
    cert: Cert,
    pin: [u8; 32],
    feed: Feed,
    diag: Diagnostics,
    ids: Vec<String>,
) -> OwnedTask<()> {
    OwnedTask(tokio::spawn(async move {
        let s = Side {
            session,
            paths,
            cert,
            pin,
            ids,
        };
        let cf = s.ids.iter().position(|id| id == CF);
        loop {
            diag.reset_nodes(false);
            let cycle = async {
                let mut tasks = JoinSet::new();
                let mut failures = 0u32;
                let mut retry = false;
                loop {
                    let d = cf.map(|_| &diag);
                    *diag.cf.lock().unwrap() = ("credentials", failures.saturating_add(1), None);
                    let mut cloud = None;
                    match timeout(SECOND * 65, s.links(false, retry, d)).await {
                        Ok(Ok(mut links)) => {
                            while let Some(result) = links.join_next().await {
                                if let Ok(Ok(link)) = result {
                                    let Some(i) = s.ids.iter().position(|id| id == &link.id) else {
                                        continue;
                                    };
                                    if link.id == CF {
                                        cloud = Some(link.conn.clone());
                                        phase(d, "ready");
                                    }
                                    diag.nodes.lock().unwrap()[i] = Some(link.conn.clone());
                                    tasks.spawn(receive(
                                        link,
                                        session,
                                        feed.clone(),
                                        diag.clone(),
                                        i as u8,
                                        s.paths.clone(),
                                    ));
                                }
                            }
                        }
                        _ => {
                            let mut state = diag.cf.lock().unwrap();
                            state.0 = match state.0 {
                                "exchange" => "exchangeFailed",
                                "allocating" => "allocationTimeout",
                                _ => "credentialsFailed",
                            };
                        }
                    }
                    diag.finished
                        .store(true, std::sync::atomic::Ordering::Release);
                    let Some(i) = cf else {
                        std::future::pending::<()>().await;
                        return;
                    };
                    if let Some(c) = cloud {
                        c.closed().await;
                        failures = 0;
                        phase(d, "disconnected");
                    }
                    diag.nodes.lock().unwrap()[i] = None;
                    while tasks.try_join_next().is_some() {}
                    failures = failures.saturating_add(1);
                    let delay = retry_delay(failures);
                    {
                        let mut state = diag.cf.lock().unwrap();
                        state.2 = Some(std::time::Instant::now() + delay);
                        tracing::info!(
                            stage = state.0,
                            failures,
                            ?delay,
                            "Cloudflare TURN retry scheduled"
                        );
                    }
                    tokio::time::sleep(delay).await;
                    retry = true;
                }
            };
            let _ = timeout(ROTATE, cycle).await;
        }
    }))
}

// A 5-byte heartbeat is distinct from an Airhand datagram (at least 9 bytes).
async fn receive(link: Link, sid: u64, feed: Feed, diag: Diagnostics, index: u8, paths: Paths) {
    let c = &link.conn;
    let mut headers = JoinSet::new();
    let mut last_probe = Instant::now();
    loop {
        tokio::select! {
            _=tokio::time::sleep_until(last_probe+SECOND*12),if link.id==CF=>{
                c.close(0u32.into(),b"heartbeat timeout");break;
            }
            r=c.accept_uni(),if headers.len()<128=>{
                let Ok(stream)=r else{break};
                headers.spawn(lanes::header(stream));
            }
            Some(result)=headers.join_next()=>{
                if let Ok(Some((h,stream)))=result && h.session_id==sid && matches!(h.lane,SessionLane::Video(_)){
                    feed.stream(h.lane,stream,Via::Direct);
                }
            }
            r=c.read_datagram()=>{
                let Ok(d)=r else{break};
                if d.len()==8{paths.metrics().extra(index,&d,link.leg.load(LegOrder::Relaxed));}else if d.len()==5{
                    last_probe=Instant::now();
                    let mut active=diag.active.lock().unwrap();
                    if d[0]==1{*active=Some((index,std::time::Instant::now(),c.rtt().as_millis() as u32));}
                    else if active.is_some_and(|(i,_,_)|i==index){*active=None;}
                    let mut reply=d[1..].to_vec();
                    reply.extend_from_slice(&(paths.relay().rtt().as_millis().min(65535) as u16).to_le_bytes());
                    let _=c.send_datagram(reply.into());
                }else if datagram::session(&d)==Some(sid) && datagram::kind(&d)==Some(datagram::AUDIO){
                    feed.datagram(d,Via::Direct);
                }
            }
        }
    }
}

struct Media {
    paths: Paths,
    out: Outbox,
    acks: Arc<OnceLock<Arc<dyn Acks>>>,
    keyframe: mpsc::WeakSender<Request>,
    prefer: bool,
}
impl Media {
    fn switch(&self, link: Option<&Link>, lost: bool) {
        self.paths.extra(link.map(|l| l.conn.clone()));
        let direct = link.is_none() && self.paths.primary_media().is_some();
        let _ = self.out.send(&HostMsg::MediaPath { direct });
        if let Some(a) = self.acks.get() {
            a.path_changed(lost);
        }
        if (lost || self.paths.forced())
            && let Some(tx) = self.keyframe.upgrade()
        {
            let _ = tx.try_send(Request::Keyframe(None));
        }
        tracing::info!(node=?link.map(|l|&l.id),direct,"media route changed");
    }
}
impl Drop for Media {
    fn drop(&mut self) {
        self.paths.extra(None);
    }
}

pub(super) fn host(s: &Session, cert: Cert, pin: [u8; 32]) -> OwnedTask<()> {
    let side = Side {
        session: s.session_id,
        paths: s.paths.clone(),
        cert,
        pin,
        ids: vec![],
    };
    let media = Media {
        paths: s.paths.clone(),
        out: s.out.clone(),
        acks: s.acks.clone(),
        keyframe: s.keyframe.clone(),
        prefer: s.policy == RoutePolicy::PreferDirect,
    };
    OwnedTask(tokio::spawn(async move {
        loop {
            let (tx, rx) = mpsc::channel(8);
            let provider = async {
                let mut retry = false;
                let mut failures = 0u32;
                loop {
                    let limit = if retry { ROTATE } else { SECOND * 65 };
                    if let Ok(Ok(mut links)) = timeout(limit, side.links(true, retry, None)).await {
                        failures = 0;
                        while let Some(result) = links.join_next().await {
                            if let Ok(Ok(link)) = result
                                && tx.send(link).await.is_err()
                            {
                                return;
                            }
                        }
                    } else {
                        failures = failures.saturating_add(1);
                    }
                    // Wait for the controller to request another Cloudflare attempt.
                    // Legacy servers may reject the retry stream immediately.
                    if retry {
                        tokio::time::sleep(if failures == 0 {
                            SECOND
                        } else {
                            retry_delay(failures)
                        })
                        .await;
                    }
                    retry = true;
                }
            };
            let _ = timeout(ROTATE, async {
                tokio::join!(provider, monitor(&media, rx));
            })
            .await;
            if media.paths.has_extra() {
                media.switch(None, true);
            }
        }
    }))
}

struct Candidate {
    link: Link,
    samples: Window,
}
#[derive(Default)]
struct Choice {
    current: Option<usize>,
    pending: Option<usize>,
    wins: u8,
}
impl Choice {
    fn decide(&mut self, base: f64, scores: &[f64]) -> Option<bool> {
        let mut best = None;
        let mut min = base;
        for (i, &score) in scores.iter().enumerate() {
            if score + 4. < base && score < min {
                min = score;
                best = Some(i);
            }
        }
        let current = self.current.map_or(base, |i| scores[i]);
        let lost = !current.is_finite();
        if self.current == best || (!lost && min + 3. >= current) {
            self.wins = 0;
            return None;
        }
        if self.pending != best {
            self.pending = best;
            self.wins = 0;
        }
        self.wins += 1;
        if !lost && self.wins < 4 {
            return None;
        }
        self.wins = 0;
        self.current = best;
        Some(lost)
    }
}

async fn monitor(media: &Media, mut links: mpsc::Receiver<Link>) {
    let mut nodes: Vec<Candidate> = vec![];
    let (tx, mut rx) = mpsc::channel(64);
    let mut tasks = JoinSet::new();
    let mut choice = Choice::default();
    let mut interval = tokio::time::interval(Duration::from_millis(500));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut seq = 0u32;
    loop {
        tokio::select! {
            Some(link)=links.recv()=>{
                let i=nodes.iter().position(|n|n.link.id==link.id).unwrap_or(nodes.len());
                if choice.current==Some(i){media.switch(None,true);choice=Choice::default();}
                while tasks.try_join_next().is_some(){}
                let c=link.conn.clone();
                let tx=tx.clone();
                tasks.spawn(async move{
                    while let Ok(b)=c.read_datagram().await{
                        if b.len()==6 && tx.send((i,b,now_us())).await.is_err(){break}
                    }
                });
                let candidate=Candidate{link,samples:Window::default()};
                if i==nodes.len(){nodes.push(candidate)}else{nodes[i]=candidate}
            }
            Some((i,b,at))=rx.recv()=>{
                let reply=u32::from_le_bytes(b[..4].try_into().unwrap());
                let n=&mut nodes[i];
                n.samples.record(reply as u64,at);
            }
            _=interval.tick()=>{
                let direct=media.paths.primary_media();
                let now=now_us();
                let base=if media.prefer && direct.is_some(){0.}else{media.paths.metrics().base[usize::from(direct.is_some())].score(now)};
                let scores:Vec<_>=nodes.iter().map(|n|if (media.paths.forced() && n.link.id!="cloudflare") || n.link.conn.close_reason().is_some(){f64::INFINITY}else{n.samples.score(now)}).collect();
                if let Some(lost)=choice.decide(if media.paths.forced(){f64::INFINITY}else{base},&scores){
                    media.switch(choice.current.map(|i|&nodes[i].link),lost);
                }
                seq=seq.wrapping_add(1);

                for (i,n) in nodes.iter_mut().enumerate(){
                    n.samples.send(seq as u64,now);
                    let report=n.samples.quality(now).wire(n.link.leg.load(LegOrder::Relaxed));
                    let _=n.link.conn.send_datagram(report.into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>().into());
                    let mut probe=vec![u8::from(choice.current==Some(i))];
                    probe.extend_from_slice(&seq.to_le_bytes());
                    let _=n.link.conn.send_datagram(probe.into());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_and_duplicate_probes() {
        let mut s = Window::default();
        s.send(5, 0);
        s.send(6, 500000);
        s.record(5, 639000);
        s.record(5, 700000);
        s.record(6, 3000000);
        assert_eq!(s.quality(3000000).wire(0), [6390, u16::MAX, 5000, 0]);
    }
    #[test]
    fn bounded_retry_schedule() {
        assert_eq!(
            [1, 2, 3, 4, 100].map(|n| retry_delay(n).as_secs()),
            [3, 6, 12, 30, 30]
        );
    }
    #[test]
    fn forced_selection_waits_for_samples_and_clears_on_loss() {
        let mut choice = Choice::default();
        assert_eq!(choice.decide(f64::INFINITY, &[f64::INFINITY]), None);
        assert_eq!(choice.decide(f64::INFINITY, &[500.]), Some(true));
        assert_eq!(choice.current, Some(0));
        assert_eq!(choice.decide(f64::INFINITY, &[f64::INFINITY]), Some(true));
        assert_eq!(choice.current, None);
    }
    #[test]
    fn stability_and_fallback() {
        let mut a = Window::default();
        let mut b = Window::default();
        for i in 0..20 {
            let t = i * 500000;
            a.send(i, t);
            b.send(i, t);
            a.record(i, t + 50000);
            if i % 5 != 0 {
                b.record(i, t + 20000);
            }
        }
        let now = 10000000;
        assert!(a.score(now) < b.score(now));
        let mut c = Choice::default();
        for _ in 0..3 {
            assert_eq!(c.decide(90., &[a.score(now), b.score(now)]), None);
        }
        assert_eq!(c.decide(90., &[a.score(now), b.score(now)]), Some(false));
        assert_eq!(c.current, Some(0));
        let now = 14000000;
        assert_eq!(c.decide(90., &[a.score(now), b.score(now)]), Some(true));
        assert_eq!(c.current, None);
    }
}

#[cfg(test)]
#[tokio::test]
async fn turn_quic_pair() -> Result<()> {
    use turn::{
        auth::{AuthHandler, generate_auth_key},
        relay::relay_static::RelayAddressGeneratorStatic,
        server::{
            Server,
            config::{ConnConfig, ServerConfig},
        },
    };
    struct Local;
    impl AuthHandler for Local {
        fn auth_handle(
            &self,
            user: &str,
            realm: &str,
            _: SocketAddr,
        ) -> Result<Vec<u8>, turn::Error> {
            Ok(generate_auth_key(user, realm, "test-pass"))
        }
    }
    let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let addr = socket.local_addr()?.to_string();
    let server = Server::new(ServerConfig {
        conn_configs: vec![ConnConfig {
            conn: socket,
            relay_addr_generator: Box::new(RelayAddressGeneratorStatic {
                relay_address: "127.0.0.1".parse()?,
                address: "127.0.0.1".into(),
                net: Arc::new(webrtc_util::vnet::net::Net::new(None)),
            }),
        }],
        realm: "test".into(),
        auth_handler: Arc::new(Local),
        channel_bind_timeout: Duration::ZERO,
        alloc_close_notify: None,
    })
    .await?;
    let ticket = || {
        (
            "test".into(),
            addr.clone(),
            "test".into(),
            "test-pass".into(),
        )
    };
    let (a, b) = timeout(SECOND * 6, async {
        tokio::try_join!(allocate(ticket()), allocate(ticket()))
    })
    .await??;
    verify_pair(a, b).await?;
    server.close().await?;
    Ok(())
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires two short-lived TURN tickets on stdin"]
async fn live_turn_pair() -> Result<()> {
    let [x, y]: [Ticket; 2] = serde_json::from_reader(std::io::stdin())?;
    ensure!(
        [&x, &y]
            .iter()
            .all(|t| t.0 == CF && t.1 == "turn.cloudflare.com:3478")
    );
    let (a, b) = timeout(SECOND * 15, async {
        tokio::try_join!(allocate(x), allocate(y))
    })
    .await??;
    verify_pair(a, b).await
}

#[cfg(test)]
async fn verify_pair(a: Allocation, b: Allocation) -> Result<()> {
    let aa = a.socket.as_ref().unwrap().local_addr()?;
    let ba = b.socket.as_ref().unwrap().local_addr()?;
    let x = Cert::generate()?;
    let y = Cert::generate()?;
    let pin = x.fingerprint;
    let (h, c) = timeout(SECOND * 20, async {
        tokio::try_join!(
            establish("test".into(), a, ba, true, x, y.fingerprint),
            establish("test".into(), b, aa, false, y, pin)
        )
    })
    .await??;
    h.conn.send_datagram(bytes::Bytes::from_static(b"probe"))?;
    assert_eq!(
        timeout(SECOND * 3, c.conn.read_datagram()).await??.as_ref(),
        b"probe"
    );
    let mut stream = h.conn.open_uni().await?;
    let data = vec![57; 65536];
    stream.write_all(&data).await?;
    stream.finish()?;
    assert_eq!(
        timeout(SECOND * 5, async {
            c.conn
                .accept_uni()
                .await?
                .read_to_end(data.len())
                .await
                .map_err(anyhow::Error::from)
        })
        .await??,
        data
    );
    drop((h, c));
    Ok(())
}
