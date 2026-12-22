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

struct Link {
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
    // A connected loopback socket bridges Quinn's UDP interface to a single
    // TURN allocation. No plaintext media or public listener on this bridge.
    let local = "127.0.0.1:0".parse()?;
    let ep = if host {
        Endpoint::server(tls::server_config(&cert)?, local)?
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
        ep.connect_with(tls::client_config(&cert, pin)?, addr, tls::SERVER_NAME)?
            .await?
    };
    Ok(Link {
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
impl Side {
    async fn links(&self, host: bool) -> Result<JoinSet<Result<Link>>> {
        // Legacy servers allow exactly one (already open) signalling stream.
        let (mut send, mut recv) = timeout(SECOND * 3, self.paths.relay().open_bi()).await??;
        write_frame(
            &mut send,
            &serde_json::to_vec(&("routes/1", self.session, &self.ids))?,
        )
        .await?;
        let data = read_packet(&mut recv, 16384).await?.context("no tickets")?;
        let tickets: Vec<Ticket> = serde_json::from_slice(&data)?;
        ensure!(!tickets.is_empty() && tickets.len() <= 6);
        let mut jobs = JoinSet::new();
        let mut rows = Vec::new();
        for (i, ticket) in tickets.into_iter().enumerate() {
            ensure!(host || self.ids.contains(&ticket.0));
            rows.push((ticket.0.clone(), None));
            jobs.spawn(async move { (i, timeout(SECOND * 6, allocate(ticket)).await) });
        }
        while let Some(result) = jobs.join_next().await {
            if let Ok((i, Ok(Ok(a)))) = result {
                rows[i].1 = Some(a);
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
        for ((id, a), p) in rows.into_iter().zip(peers) {
            if let (Some(a), Some(peer)) = (a, p) {
                let dial = establish(id, a, peer, host, self.cert.clone(), self.pin);
                links.spawn(async move { timeout(SECOND * 8, dial).await? });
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
        loop {
            let next = Instant::now() + ROTATE;
            diag.reset_nodes(false);
            let Ok(Ok(mut links)) = timeout(SECOND * 40, s.links(false)).await else {
                diag.reset_nodes(true);
                return;
            };
            let mut tasks = JoinSet::new();
            while let Some(result) = links.join_next().await {
                if let Ok(Ok(link)) = result {
                    let Some(i) = s.ids.iter().position(|id| id == &link.id) else {
                        continue;
                    };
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
            diag.finished
                .store(true, std::sync::atomic::Ordering::Release);
            tokio::time::sleep_until(next).await;
        }
    }))
}

// A 5-byte heartbeat is distinct from an Airhand datagram (at least 9 bytes).
async fn receive(link: Link, sid: u64, feed: Feed, diag: Diagnostics, index: u8, paths: Paths) {
    let c = &link.conn;
    let mut headers = JoinSet::new();
    loop {
        tokio::select! {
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
                if d.len()==5{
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
            let next = Instant::now() + ROTATE;
            let Ok(Ok(links)) = timeout(SECOND * 40, side.links(true)).await else {
                return;
            };
            let _ = tokio::time::timeout_at(next, monitor(&media, links)).await;
            if media.paths.has_extra() {
                media.switch(None, true);
            }
            tokio::time::sleep_until(next).await;
        }
    }))
}

#[derive(Default)]
struct Samples {
    window: std::collections::VecDeque<Option<f64>>,
}
impl Samples {
    fn add(&mut self, v: Option<f64>) {
        if self.window.len() >= 20 {
            self.window.pop_front();
        }
        self.window.push_back(v);
    }
    fn score(&self) -> f64 {
        let times: Vec<_> = self.window.iter().flatten().copied().collect();
        if times.len() < 4 || self.window.iter().rev().take(4).all(Option::is_none) {
            return f64::INFINITY;
        }
        let avg = times.iter().sum::<f64>() / times.len() as f64;
        let jitter =
            times.windows(2).map(|p| (p[0] - p[1]).abs()).sum::<f64>() / (times.len() - 1) as f64;
        avg + 1.5 * jitter + 500. * (1. - times.len() as f64 / self.window.len() as f64)
    }
}

struct Candidate {
    link: Link,
    samples: Samples,
    remote_ms: u16,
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

async fn monitor(media: &Media, mut links: JoinSet<Result<Link>>) {
    let mut nodes: Vec<Candidate> = vec![];
    let (tx, mut rx) = mpsc::channel(64);
    let mut tasks = JoinSet::new();
    let mut choice = Choice::default();
    let mut interval = tokio::time::interval(Duration::from_millis(500));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut seq = 0u32;
    let mut sent = Instant::now();
    let mut base_samples = Samples::default();
    let mut base_id = None;
    loop {
        tokio::select! {
            Some(Ok(Ok(link)))=links.join_next(),if !links.is_empty()=>{
                let i=nodes.len();
                let c=link.conn.clone();
                let tx=tx.clone();
                tasks.spawn(async move{
                    while let Ok(b)=c.read_datagram().await{
                        if b.len()==6 && tx.send((i,b,Instant::now())).await.is_err(){break}
                    }
                });
                nodes.push(Candidate{link,samples:Samples::default(),remote_ms:0});
            }
            Some((i,b,at))=rx.recv()=>{
                if b[..4]==seq.to_le_bytes() {
                    let n=&mut nodes[i];
                    n.remote_ms=u16::from_le_bytes([b[4],b[5]]);
                    if let Some(last)=n.samples.window.back_mut() && last.is_none(){*last=Some(at.saturating_duration_since(sent).as_secs_f64()*1000.);}
                }
            }
            _=interval.tick()=>{
                let direct=media.paths.primary_media();
                let primary=direct.as_ref().unwrap_or(media.paths.relay());
                if base_id!=Some(primary.stable_id()){base_samples=Samples::default();base_id=Some(primary.stable_id());}
                let remote=if direct.is_some(){0}else{nodes.iter().filter(|n|n.samples.score().is_finite()).map(|n|n.remote_ms).min().unwrap_or_default()};
                base_samples.add(Some(primary.rtt().as_secs_f64()*1000.+remote as f64));
                let base=if (media.prefer && direct.is_some()) || base_samples.window.len()<4 {0.}else{base_samples.score()};
                let scores:Vec<_>=nodes.iter().map(|n|if (media.paths.forced() && n.link.id!="cloudflare") || n.link.conn.close_reason().is_some(){f64::INFINITY}else{n.samples.score()}).collect();
                if let Some(lost)=choice.decide(if media.paths.forced(){f64::INFINITY}else{base},&scores){
                    media.switch(choice.current.map(|i|&nodes[i].link),lost);
                }
                seq=seq.wrapping_add(1);
                sent=Instant::now();
                for (i,n) in nodes.iter_mut().enumerate(){
                    n.samples.add(None);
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
        let mut a = Samples::default();
        let mut b = Samples::default();
        for i in 0..20 {
            a.add(Some(50.));
            b.add(if i % 5 == 0 { None } else { Some(20.) });
        }
        assert!(a.score() < b.score());
        let mut c = Choice::default();
        for _ in 0..3 {
            assert_eq!(c.decide(90., &[a.score(), b.score()]), None);
        }
        assert_eq!(c.decide(90., &[a.score(), b.score()]), Some(false));
        assert_eq!(c.current, Some(0));
        for _ in 0..4 {
            a.add(None);
        }
        assert_eq!(c.decide(90., &[a.score(), b.score()]), Some(true));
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
    let aa = a.socket.as_ref().unwrap().local_addr()?;
    let ba = b.socket.as_ref().unwrap().local_addr()?;
    let x = Cert::generate()?;
    let y = Cert::generate()?;
    let pin = x.fingerprint;
    let (h, c) = timeout(SECOND * 8, async {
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
    server.close().await?;
    Ok(())
}
