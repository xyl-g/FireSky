export interface RemoteServerConfig {
  url: string;
  token: string;
}

export const STORAGE_URL_KEY = "firesky.remoteServerUrl";
export const STORAGE_TOKEN_KEY = "firesky.remoteServerToken";

export function normalizeServerUrl(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("服务器地址无效，请输入完整的 http:// 或 https:// 地址。");
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    throw new Error("服务器地址仅支持 http:// 或 https:// 协议。");
  }
  if (parsed.username || parsed.password || parsed.search || parsed.hash) {
    throw new Error("服务器地址不能包含账号密码、查询参数或锚点。");
  }
  const cleanPath = parsed.pathname.replace(/\/+$/, "");
  return `${parsed.origin}${cleanPath}`;
}

export function parsePairingUri(raw: string): RemoteServerConfig {
  const trimmed = raw.trim();
  if (!trimmed) {
    throw new Error("请粘贴 firesky://connect?url=...&token=... 配对链接。");
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error("配对链接格式无效，应为 firesky://connect?url=...&token=...");
  }
  const schemeOk = parsed.protocol.toLowerCase() === "firesky:";
  const host = parsed.hostname.toLowerCase();
  const path = parsed.pathname.replace(/^\/+/, "").toLowerCase();
  const targetOk = host === "connect" || (!host && path === "connect");
  if (!schemeOk || !targetOk) {
    throw new Error("配对链接格式无效，应为 firesky://connect?url=...&token=...");
  }
  const rawUrl = parsed.searchParams.get("url") ?? "";
  const url = normalizeServerUrl(rawUrl);
  if (!url) {
    throw new Error("配对链接缺少有效的服务器地址（url 参数）。");
  }
  const token = (parsed.searchParams.get("token") ?? "").trim();
  return { url, token };
}

export function isMixedContentBlocked(pageProtocol: string, targetUrl: string): boolean {
  if (pageProtocol !== "https:" || !targetUrl) return false;
  try {
    const parsed = new URL(targetUrl);
    if (parsed.protocol !== "http:") return false;
    const host = parsed.hostname.toLowerCase().replace(/^\[|\]$/g, "");
    return host !== "localhost" && host !== "127.0.0.1" && host !== "::1";
  } catch {
    return false;
  }
}

export function buildApiUrl(baseUrl: string, path: string): string {
  return baseUrl ? `${baseUrl}${path}` : path;
}

export function loadRemoteConfig(
  storage?: Pick<Storage, "getItem">,
  defaultUrl = "",
  defaultToken = "",
): RemoteServerConfig {
  let storedUrl: string | null = null;
  let storedToken = "";
  if (storage) {
    try {
      storedUrl = storage.getItem(STORAGE_URL_KEY) ?? null;
      storedToken = storage.getItem(STORAGE_TOKEN_KEY) ?? "";
    } catch {
      storedUrl = null;
      storedToken = "";
    }
  }
  let url = "";
  try {
    url = normalizeServerUrl(storedUrl ?? defaultUrl);
  } catch {
    url = "";
  }
  // A saved server owns its credentials; never send the public default token to another host.
  return { url, token: url ? (storedUrl !== null ? storedToken : defaultToken).trim() : "" };
}

export function saveRemoteConfig(
  storage: Pick<Storage, "setItem" | "removeItem"> | undefined,
  config: RemoteServerConfig,
): RemoteServerConfig {
  const url = normalizeServerUrl(config.url);
  const token = config.token.trim();
  const normalized: RemoteServerConfig = { url, token: url ? token : "" };
  if (storage) {
    try {
      if (normalized.url) {
        storage.setItem(STORAGE_URL_KEY, normalized.url);
        if (normalized.token) storage.setItem(STORAGE_TOKEN_KEY, normalized.token);
        else storage.removeItem(STORAGE_TOKEN_KEY);
      } else {
        storage.setItem(STORAGE_URL_KEY, "");
        storage.removeItem(STORAGE_TOKEN_KEY);
      }
    } catch {
      // Optional browser storage.
    }
  }
  return normalized;
}

export function clearRemoteConfig(storage?: Pick<Storage, "removeItem">): void {
  if (!storage) return;
  try {
    storage.removeItem(STORAGE_URL_KEY);
    storage.removeItem(STORAGE_TOKEN_KEY);
  } catch {
    // Optional browser storage.
  }
}
