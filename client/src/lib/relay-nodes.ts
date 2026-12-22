// Only public node IDs. Each signalling server owns its own namespace.
export const validNode = (id: string) => /^[A-Za-z0-9_.-]{1,32}$/.test(id);
const key = (server: string) => "airhand.turn.v1." + server;
export function relayNodes(server: string): string[] {
  try {
    const ids: unknown = JSON.parse(localStorage.getItem(key(server)) ?? "[]");
    return Array.isArray(ids) ? ids.filter(id => typeof id === "string" && validNode(id)).slice(0, 6) : [];
  } catch { return []; }
}
export function saveNodes(server: string, ids: string[]) {
  localStorage.setItem(key(server), JSON.stringify(ids));
}

export function sessionRelays(policy: string, server: string): string[] {
  if (policy === "cloudflareOnly") return ["cloudflare"];
  if (policy === "relayOnly") return [];
  const ids = relayNodes(server);
  if (policy !== "auto" || ids.includes("cloudflare")) return ids;
  return ["cloudflare", ...ids].slice(0, 6);
}
