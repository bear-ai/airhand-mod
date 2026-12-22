import { useCallback, useId, useState } from "react";
import type { RoutePolicy, RouteStats } from "../lib/api";
import { useT } from "../lib/i18n";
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
  const forced = route?.policy === "cloudflareOnly";
  const blocked = forced && !node && route?.probesDone && !route.candidates?.[0]?.connected;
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
        status: c ? t(c.connected ? "route.ready" : "route.offline") : t(route.probesDone ? "route.unavailable" : "route.probing") };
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
            {blocked && <p>{t("route.advice")}</p>}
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
