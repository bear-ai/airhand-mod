import { useState } from "react";
import { useLang } from "../lib/i18n";
import { relayNodes, saveNodes, validNode } from "../lib/relay-nodes";

export function RelayNodes({ server }: { server: string }) {
  const zh = useLang() === "zh";
  const [nodes, setNodes] = useState(() => relayNodes(server));
  const [adding, setAdding] = useState(false);
  const [input, setInput] = useState("");
  const [failed, setFailed] = useState(false);
  const id = input.trim();
  const valid = validNode(id) && !nodes.includes(id);
  function update(next: string[]) {
    try { saveNodes(server, next); } catch { setFailed(true); return; }
    setFailed(false); setNodes(next); setInput(""); setAdding(false);
  }
  return <div className="row stack">
    <strong className="row-title">{zh ? "数据中继节点" : "Media relays"} · {server}</strong>
    <div className="row-desc">{zh
      ? "自动模式已包含 Cloudflare TURN，无需添加。最多同时探测 5 个自建节点。下次连接生效。"
      : "Auto includes Cloudflare TURN and up to five custom nodes. Applies on reconnect."}</div>
    {nodes.map(node => <div className="row" key={node}>
      <span className="mono">{node === "cloudflare" ? "Cloudflare TURN" : node}</span>
      <button type="button" className="danger-ghost" onClick={() => update(nodes.filter(x => x !== node))}>{zh ? "移除" : "Remove"}</button>
    </div>)}
    {adding ? <form className="field" onSubmit={e => { e.preventDefault(); if (valid) update([...nodes, id]); }}>
      <label>{zh ? "主服务器管理员提供的节点 ID" : "Node ID from the main server administrator"}
        <input autoFocus value={input} maxLength={32} onChange={e => setInput(e.target.value)} placeholder="cloudflare / hk-01" />
      </label>
      <div className="row-desc">{zh ? "仅填节点 ID，不填地址或密钥。未获授权或不可用的节点会被跳过。" : "Enter an ID only. Never paste a secret. Unavailable or unauthorized nodes are skipped."}</div>
      <div className="row">
        {!nodes.includes("cloudflare") && <button type="button" className="ghost-btn small" onClick={() => setInput("cloudflare")}>Cloudflare TURN</button>}
        <button type="button" className="ghost-btn small" onClick={() => { setAdding(false); setInput(""); }}>{zh ? "取消" : "Cancel"}</button>
        <button className="primary-btn" disabled={!valid}>{zh ? "添加" : "Add"}</button>
      </div>
    </form> : <button type="button" className="ghost-btn small" disabled={nodes.length >= 6} onClick={() => setAdding(true)}>{zh ? "添加中继节点" : "Add media relay"}</button>}
    {failed && <span role="alert">{zh ? "本地保存失败" : "Failed to save locally"}</span>}
  </div>;
}
