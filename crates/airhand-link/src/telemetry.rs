//! Same-path echo statistics. Keep endpoint clocks independent until frame matching.
use crate::{clock::now_us, lanes::Via, paths::DatagramSender};
use airhand_proto::session::HostDatagram;
use serde::Serialize;
use std::{collections::VecDeque, time::Duration};
const PERIOD: u64 = 30_000_000;
const DEADLINE: u64 = 2_000_000;
pub(crate) const MARK: u64 = 1 << 63;
#[derive(Default, Clone, Copy, Debug, Serialize)]
pub struct Quality {
    ms: Option<f32>,
    jitter: Option<f32>,
    loss: Option<f32>,
    peer: Option<u16>,
    local: Option<u16>,
}
fn pack(x: Option<f32>) -> u16 {
    x.map_or(u16::MAX, |v| (v * 10.).round().min(65534.) as u16)
}
fn unpack(v: u16) -> Option<f32> {
    (v != u16::MAX).then_some(v as f32 / 10.)
}
impl Quality {
    pub(crate) fn wire(self, leg: u16) -> [u16; 4] {
        [
            pack(self.ms),
            pack(self.jitter),
            self.loss.map_or(u16::MAX, |v| (v * 100.).round() as u16),
            leg,
        ]
    }
    fn read([ms, jitter, loss, peer]: [u16; 4], local: u16) -> Self {
        Self {
            ms: unpack(ms),
            jitter: unpack(jitter),
            loss: (loss != u16::MAX).then_some(loss as f32 / 100.),
            peer: (peer != u16::MAX).then_some(peer),
            local: (local != u16::MAX).then_some(local),
        }
    }
}
#[derive(Default)]
pub(crate) struct Window(VecDeque<(u64, u64, Option<f32>)>);
impl Window {
    pub(crate) fn send(&mut self, id: u64, now: u64) {
        while self.0.len() >= 64
            || self
                .0
                .front()
                .is_some_and(|x| now.saturating_sub(x.1) >= PERIOD)
        {
            self.0.pop_front();
        }
        self.0.push_back((id, now, None));
    }
    pub(crate) fn record(&mut self, id: u64, now: u64) {
        if let Some((_, t, v)) = self.0.iter_mut().rev().find(|x| x.0 == id) {
            if now >= *t && now - *t < DEADLINE && v.is_none() {
                *v = Some((now - *t) as f32 / 1000.);
            }
        }
    }
    fn stats(&self, now: u64, span: u64) -> (Quality, usize) {
        let (mut n, mut lost, mut sum, mut delta, mut prev) =
            (0usize, 0usize, 0f32, 0f32, None::<f32>);
        for &(_, t, v) in &self.0 {
            let age = now.saturating_sub(t);
            if age >= span {
                continue;
            }
            if let Some(x) = v {
                sum += x;
                n += 1;
                if let Some(y) = prev {
                    delta += (x - y).abs()
                }
                prev = Some(x)
            } else if age >= DEADLINE {
                lost += 1
            }
        }
        (
            Quality {
                ms: (n > 0).then(|| sum / n as f32),
                jitter: (n > 1).then(|| delta / (n - 1) as f32),
                loss: (n + lost > 0).then(|| 100. * lost as f32 / (n + lost) as f32),
                ..Default::default()
            },
            n,
        )
    }
    pub(crate) fn quality(&self, now: u64) -> Quality {
        self.stats(now, PERIOD).0
    }
    pub(crate) fn score(&self, now: u64) -> f64 {
        let (q, n) = self.stats(now, 10_000_000);
        if n < 4
            || !self
                .0
                .iter()
                .rev()
                .any(|x| x.2.is_some() && now.saturating_sub(x.1) < 3_000_000)
        {
            return f64::INFINITY;
        }
        f64::from(q.ms.unwrap() + 1.5 * q.jitter.unwrap() + 5. * q.loss.unwrap())
    }
}
#[derive(Default, Clone, Copy, Debug, Serialize)]
pub struct Snapshot {
    relay: Quality,
    direct: Quality,
    extra: [Quality; 6],
    video: Option<f32>,
    samples: usize,
}
#[derive(Default)]
pub(crate) struct Metrics {
    pub base: [Window; 2],
    pub latest: Option<(u32, u64)>,
    report: Option<(u64, Quality, Quality)>,
    extra: [Option<(u64, Quality)>; 6],
    clocks: VecDeque<(u64, u64, i128)>,
    arrivals: VecDeque<(u32, u64)>,
    pending: VecDeque<(u32, i128)>,
    last: Option<u64>,
    video: VecDeque<(u64, f32)>,
}
impl Metrics {
    pub fn scores(&self) -> Option<(f64, f64)> {
        let now = now_us();
        let [r, d] = self.base.each_ref().map(|w| w.score(now));
        (r.is_finite() && d.is_finite()).then_some((r, d))
    }
    pub fn report(&self, ping: u64, leg: Duration) -> HostDatagram {
        let host = now_us();
        HostDatagram::Telemetry {
            ping,
            host,
            relay: self.base[0]
                .quality(host)
                .wire(leg.as_millis().min(65534) as u16),
            direct: self.base[1].quality(host).wire(u16::MAX),
            frame: self.latest,
        }
    }
    #[cfg(feature = "routes")]
    pub fn extra(&mut self, index: u8, data: &[u8], local: u16) {
        if let Some(e) = self.extra.get_mut(index as usize) {
            *e = Some((
                now_us(),
                Quality::read(
                    std::array::from_fn(|i| u16::from_le_bytes([data[2 * i], data[2 * i + 1]])),
                    local,
                ),
            ))
        }
    }
    fn sample(&mut self, arrival: u64, sent: i128) {
        let dt = arrival as i128 - sent;
        if (0..PERIOD as i128).contains(&dt) {
            if self.video.len() >= 120 {
                self.video.pop_front();
            }
            self.video.push_back((arrival, dt as f32 / 1000.));
        }
    }
    pub fn received(&mut self, seq: u32, now: u64) {
        if let Some(i) = self.pending.iter().position(|x| x.0 == seq) {
            let (_, sent) = self.pending.remove(i).unwrap();
            self.sample(now, sent);
        }
        if self.arrivals.len() >= 1024 {
            self.arrivals.pop_front();
        }
        self.arrivals.push_back((seq, now));
    }
    pub fn ingest(&mut self, m: HostDatagram, now: u64) {
        let HostDatagram::Telemetry {
            ping,
            host,
            relay,
            direct,
            frame,
        } = m
        else {
            return;
        };
        if ping > now || now - ping > 5_000_000 || self.clocks.back().is_some_and(|x| ping <= x.0) {
            return;
        }
        self.report = Some((
            now,
            Quality::read(relay, u16::MAX),
            Quality::read(direct, u16::MAX),
        ));
        while self.clocks.len() >= 120 || self.clocks.front().is_some_and(|x| now - x.0 >= PERIOD) {
            self.clocks.pop_front();
        }
        self.clocks.push_back((
            ping,
            now - ping,
            (now as i128 + ping as i128) / 2 - host as i128,
        ));
        let Some((seq, t)) = frame else { return };
        if self.last.is_some_and(|s| t <= s) || host.saturating_sub(t) >= PERIOD {
            return;
        }
        self.last = Some(t);
        let sent = t as i128 + self.clocks.iter().min_by_key(|x| x.1).unwrap().2;
        if let Some(&(_, arrival)) = self.arrivals.iter().rev().find(|x| x.0 == seq) {
            self.sample(arrival, sent)
        } else {
            if self.pending.len() >= 32 {
                self.pending.pop_front();
            }
            self.pending.push_back((seq, sent));
        }
    }
    pub fn snapshot(&self) -> Snapshot {
        let now = now_us();
        let mut s = Snapshot::default();
        if let Some((t, r, d)) = self.report {
            if now.saturating_sub(t) < 5_000_000 {
                s.relay = r;
                s.direct = d;
            }
        }
        s.extra = self.extra.map(|e| {
            e.filter(|x| now.saturating_sub(x.0) < 3_000_000)
                .map(|x| x.1)
                .unwrap_or_default()
        });
        let mut sum = 0.;
        for &(t, v) in &self.video {
            if now.saturating_sub(t) < PERIOD {
                sum += v;
                s.samples += 1;
            }
        }
        s.video = (s.samples > 0).then(|| sum / s.samples as f32);
        s
    }
}
pub(crate) async fn probe(sender: DatagramSender) {
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut id = None;
    loop {
        tick.tick().await;
        let p = sender.paths();
        let next = p.direct().map(|c| c.stable_id());
        if next != id {
            p.metrics().base[1] = Window::default();
            id = next;
        }
        for via in [Via::Relay, Via::Direct] {
            if via == Via::Direct && id.is_none() {
                continue;
            }
            let now = now_us();
            let t = now | MARK;
            p.metrics().base[via as usize].send(t, now);
            sender.send_on(via, &HostDatagram::Probe { t });
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn window_deadlines() {
        let mut w = Window::default();
        for i in 0..6 {
            let t = i * 500000;
            w.send(i, t);
            if i > 0 {
                w.record(i, t + 10000 * i);
                w.record(i, t + 200000)
            }
        }
        let q = w.quality(2600000);
        assert_eq!(q.ms, Some(30.));
        assert_eq!(q.jitter, Some(10.));
        assert!(w.score(2600000) > 125.);
        assert_eq!(w.quality(33000000).ms, None);
        assert!(w.score(6000000).is_infinite());
    }
    #[test]
    fn independent_clocks() {
        let mut m = Metrics::default();
        m.received(7, 950000);
        let r = HostDatagram::Telemetry {
            ping: 1000000,
            host: 5050000,
            relay: [0; 4],
            direct: [0; 4],
            frame: Some((7, 4900000)),
        };
        m.ingest(r, 1100000);
        m.ingest(r, 1200000);
        assert_eq!(m.video.len(), 1);
        assert_eq!(m.video[0].1, 50.);
    }
}
