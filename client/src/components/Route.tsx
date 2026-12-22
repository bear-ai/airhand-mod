import { useCallback, useId, useState } from "react";
import type { RoutePolicy, RouteStats } from "../lib/api";
import { useLang, useT } from "../lib/i18n";
import { store, useStore } from "../lib/store";
import { IconCheck, IconChevron, IconLink, IconServer, IconSettings } from "./Icons";
import { Popover } from "./Popover";

const POLICIES: RoutePolicy[] = ["auto", "preferDirect", "relayOnly", "cloudflareOnly"];

export function RoutePreference() {
  const t = useT();
  const failed = useStore((s) => s.routeSaveFailed);
  const route = useStore((s) => s.route);
  const id = useId();
  return (
    <fieldset className="route-options">
      <legend>{t("route.preference")}</legend>
      {POLICIES.map((policy) => (
        <label className="route-option" key={policy} htmlFor={`${id}-${policy}`}>
          <input type="radio" className="visually-hidden" id={`${id}-${policy}`} name={id} value={policy}
            checked={policy === route} onChange={() => store.setRoute(policy)}
            aria-labelledby={`${id}-${policy}-name`} aria-describedby={`${id}-${policy}-desc`} />
          <span>
            <span className="row-title" id={`${id}-${policy}-name`}>{t(`route.${policy}`)}</span>
            <span className="row-desc" id={`${id}-${policy}-desc`}>{t(`route.${policy}Hint`)}</span>
          </span>
          <IconCheck className="choice-check" />
        </label>
      ))}
      {failed && <span role="alert">{t("route.saveFailed")}</span>}
    </fieldset>
  );
}

function families(mask: number | null) {
  return mask === 3 ? "IPv4 · IPv6" : mask === 2 ? "IPv6" : mask === 1 ? "IPv4" : "—";
}

function latency(ms: number | null) {
  return ms === null ? "—" : `${ms < 10 ? ms.toFixed(1) : Math.round(ms)} ms`;
}

/** 当前媒体路径和选路偏好分开显示。单独窗口里只读诊断，不把用户切回主窗口。 */
const phases: Record<string, [string, string]> = {
  credentials: ["申请凭证", "Requesting credentials"],
  credentialsFailed: ["凭证未取得，请检查服务器和授权", "Credentials unavailable, check server and access"],
  allocating: ["分配 TURN 地址", "Allocating TURN address"],
  allocationTimeout: ["本端分配超时", "Local allocation timeout"],
  allocationFailed: ["本端分配失败", "Local allocation failed"],
  peerAllocation: ["对端未分配地址", "Peer allocation missing"],
  exchange: ["交换中继地址", "Exchanging addresses"],
  exchangeFailed: ["地址交换失败", "Address exchange failed"],
  handshake: ["QUIC 握手中", "QUIC handshake"],
  handshakeTimeout: ["QUIC 握手超时", "QUIC handshake timeout"],
  handshakeFailed: ["QUIC 握手失败", "QUIC handshake failed"],
  disconnected: ["线路已断开", "Disconnected"],
  ready: ["已连接", "Connected"],
};

export function RouteIndicator({ route, direct, target, popout = false }: {
  route?: RouteStats;
  direct: boolean;
  target: { focus(): void };
  popout?: boolean;
}) {
  const t = useT();
  const id = useId();
  const [open, setOpen] = useState(false);
  const close = useCallback(() => {
    setOpen(false);
    target.focus();
  }, [target]);
  const Icon = direct ? IconLink : IconServer;
  const m = route?.measurements;
  const node = route?.relayLabel;
  const preference = useStore((s) => s.route);
  const zh = useLang() === "zh";
  const cf = route?.relayIds?.includes("cloudflare") && route.policy !== "relayOnly";
  const stage = cf && route?.cfStage ? phases[route.cfStage]?.[zh ? 0 : 1] : undefined;
  const delay = route?.cfRetrySecs ?? 0;
  const forced = route?.policy === "cloudflareOnly";
  const blocked = forced && !node && (stage ? delay > 0 : route?.probesDone && !route.candidates?.[0]?.connected);
  const label = forced && !node ? t(blocked ? "route.blocked" : "route.pending") : node ? (node === "cloudflare" ? "Cloudflare TURN" : t("session.relayed") + " · " + node) : t(direct ? "session.direct" : "session.relayed");
  const rows = route ? [
    { name: t("session.direct"), q: route.directMs == null ? undefined : m?.direct,
      active: direct && !node && !forced, status: route.policy === "relayOnly" ? t("route.excluded") : route.directMs != null ? t("route.ready") : t(["waiting","punching","measuring"].includes(route.state) ? "route.probing" : "route.unavailable") },
    { name: t("route.primary"), q: m?.relay,
      active: !direct && !node && !forced, status: t("route.ready") },
    ...(route.policy === "relayOnly" ? [] : route.relayIds ?? []).map((name,i) => {
      const c = route.candidates?.[i];
      return { name: name === "cloudflare" ? "Cloudflare TURN" : name, q: c?.connected ? m?.extra[i] : undefined, active: route.relayNode === i,
        status: name === "cloudflare" && stage && !c?.connected ? (delay ? (zh ? "待重试" : "Retrying") : t("route.probing")) : c ? t(c.connected ? "route.ready" : "route.offline") : t(route.probesDone ? "route.unavailable" : "route.probing") };
    }),
  ] : [];
  return (
    <div className="menu-anchor route-anchor">
      <button type="button" className={`route-button ${direct ? "direct" : ""}`} aria-expanded={open}
        aria-controls={open ? id : undefined} aria-label={`${label} · ${t("route.title")}`} title={t("route.title")}
        onClick={() => setOpen(!open)}>
        <Icon size={14} /><span>{label}</span><IconChevron size={12} />
      </button>
      {open && (
        <Popover className="route-pop" onClose={close}>
          <section id={id} aria-labelledby={`${id}-title`}>
            <div className="route-head">
              <h2 className="pop-title" id={`${id}-title`}>{t("route.title")}</h2>
              {route && <span>{t(`route.${route.policy}`)}</span>}
            </div>
            <p role="status">{forced ? label : route && !node ? t(`route.state.${route.state}`) : label}</p>
            {!popout && route && preference !== route.policy && <p role="status">
              <strong>{t("route.next")} · {t(`route.${preference}`)}</strong><br/>{t("route.pendingChange")}
            </p>}
            {stage && <p className="route-note">
              <strong>Cloudflare TURN · {stage}</strong>
              {" · "}{zh ? `第 ${route?.cfAttempt} 次` : `Attempt ${route?.cfAttempt}`}
              {delay > 0 && (zh ? ` · ${delay} 秒后重试` : ` · Retry in ${delay}s`)}
            </p>}
            {blocked && !stage && <p>{t("route.advice")}</p>}
            {route && (
              <>
                <table className="route-grid">
                  <thead><tr><th>{t("route.name")}</th><th>RTT</th><th>{zh ? "抖动" : "Jitter"}</th><th>{t("route.loss")}</th><th>{t("route.status")}</th></tr></thead>
                  <tbody>{rows.map((r,i) => <tr key={i} className={r.active ? "selected" : ""}>
                    <td>{r.name}</td><td>{latency(r.q?.ms ?? null)}</td><td>{latency(r.q?.jitter ?? null)}</td>
                    <td>{r.q?.loss == null ? "—" : r.q.loss.toFixed(2) + "%"}</td>
                    <td>{r.active ? t("route.active") : r.status}</td>
                  </tr>)}</tbody>
                </table>
                <p className="route-note">{zh ? "近 30 秒端到端平均往返、相邻往返差值均值和探测超时率（2 秒）。— 表示暂无数据，两端均需升级。" : "30 s end-to-end means, absolute successive RTT differences and probe timeouts (2 s). — No data. Update both peers."}</p>
                <dl className="route-info">
                  <div><dt>{zh ? "画面传输估算 · 30 秒均值" : "Video transit estimate · 30 s mean"}</dt><dd>{latency(m?.video ?? null)} ({m?.samples ?? 0} {zh ? "帧" : "frames"})</dd></div>
                  <div><dt>{zh ? "到中继的单段 RTT" : "Single-leg RTT"}</dt><dd>{zh ? "控制端 / 被控端" : "Controller / Host"}</dd></div>
                  {rows.slice(1).map((r,i) => <div key={i}><dt>{r.name}</dt><dd>{latency((i === 0 ? route.relayLegMs : r.q?.local) ?? null)} / {latency(r.q?.peer ?? null)}</dd></div>)}
                  {route.round > 0 && <div><dt>{t("route.round")}</dt><dd>{route.round}</dd></div>}
                  {route.family && <div><dt>{t("route.family")}</dt><dd>IPv{route.family}</dd></div>}
                  <div><dt>{t("route.local")}</dt><dd>{families(route.localObserved)}</dd></div>
                  <div><dt>{t("route.peer")}</dt><dd>{families(route.peerObserved)}</dd></div>
                </dl>
                <p className="route-note">{zh ? "按主画面帧序号匹配发送与接收，不含解码和显示。网页测至网页后端。上下行不对称会影响估算。" : "Matched primary frames from send to receive (web backend for web). Excludes decode and display. Asymmetric paths can bias estimates."}</p>
              </>
            )}
            {!popout && (
              <button type="button" className="route-settings" onClick={() => {
                setOpen(false);
                store.openSettings("server");
              }}>
                <IconSettings size={15} />{t("route.preference")}
              </button>
            )}
          </section>
        </Popover>
      )}
    </div>
  );
}
