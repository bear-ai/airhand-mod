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
    { name: t("session.direct"), ms: route.directMs, loss: route.directLoss,
      active: direct && !node && !forced, status: route.policy === "relayOnly" ? t("route.excluded") : route.directMs != null ? t("route.ready") : t(["waiting","punching","measuring"].includes(route.state) ? "route.probing" : "route.unavailable") },
    { name: t("route.primary"), ms: route.relayMs ?? route.relayLegMs, loss: route.relayLoss,
      active: !direct && !node && !forced, status: t("route.ready"), leg: route.relayMs == null && route.relayLegMs != null },
    ...(route.policy === "relayOnly" ? [] : route.relayIds ?? []).map((name,i) => {
      const c = route.candidates?.[i];
      return { name: name === "cloudflare" ? "Cloudflare TURN" : name, ms: c?.connected ? c.ms : null,
        loss: c?.connected ? c.loss : null, active: route.relayNode === i,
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
                  <thead><tr><th>{t("route.name")}</th><th>{t("route.latency")}</th><th>{t("route.loss")}</th><th>{t("route.status")}</th></tr></thead>
                  <tbody>{rows.map((r,i) => <tr key={i} className={r.active ? "selected" : ""}>
                    <td>{r.name}</td><td>{latency(r.ms ?? null)}{"leg" in r && r.leg ? "*" : ""}</td>
                    <td>{r.loss == null ? "—" : r.loss.toFixed(2) + "%"}</td>
                    <td>{r.active ? t("route.active") : r.status}</td>
                  </tr>)}</tbody>
                </table>
                <p className="route-note">{t("route.legend")}</p>
                <dl className="route-info">
                  {route.round > 0 && <div><dt>{t("route.round")}</dt><dd>{route.round}</dd></div>}
                  {route.family && <div><dt>{t("route.family")}</dt><dd>IPv{route.family}</dd></div>}
                  <div><dt>{t("route.local")}</dt><dd>{families(route.localObserved)}</dd></div>
                  <div><dt>{t("route.peer")}</dt><dd>{families(route.peerObserved)}</dd></div>
                </dl>
                <p className="route-note">{t("session.pathTitle")}</p>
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
