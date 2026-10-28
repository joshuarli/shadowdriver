import type { Tab } from "shadowdriver";
import { WebApiError, InstagramHttpError } from "./errors.ts";
import { http_request_json } from "./http_retry.ts";
import { array, object } from "./types.ts";

export const INSTAGRAM_APP_ID = "936619743392459";
export const INSTAGRAM_WEB_ASBD_ID = "359341";
export const API_USER_AGENT = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
export type Cookies = Readonly<Record<string, string>>;

export async function instagram_cookie_values(tab: Tab): Promise<Cookies> {
  const values: Record<string, string> = {};
  for (const raw of await tab.get_cookies()) {
    const cookie = object(raw);
    const domain = String(cookie.domain ?? "").replace(/^\./, "");
    if (domain !== "instagram.com" && !domain.endsWith(".instagram.com")) continue;
    if (typeof cookie.name === "string" && typeof cookie.value === "string") values[cookie.name] = cookie.value;
  }
  return values;
}

/** Saved collections are private to the logged-in account; refuse to scan or download them while logged out. */
export async function require_session(tab: Tab, action: string): Promise<void> {
  const cookies = await instagram_cookie_values(tab);
  if (!cookies.sessionid) throw new Error(`Instagram login required to ${action}; run 'pnpm start login' first`);
}

export function auth_headers(cookies: Cookies, referer: string): Record<string, string> {
  if (!cookies.sessionid || !cookies.csrftoken) throw new WebApiError("Instagram web API requires authenticated browser cookies");
  return {
    Accept: "*/*", Cookie: Object.entries(cookies).filter(([, value]) => value).sort(([a], [b]) => a.localeCompare(b)).map(([name, value]) => `${name}=${value}`).join("; "),
    Origin: "https://www.instagram.com", Referer: referer, "User-Agent": API_USER_AGENT,
    "X-ASBD-ID": INSTAGRAM_WEB_ASBD_ID, "X-CSRFToken": cookies.csrftoken,
    "X-IG-App-ID": INSTAGRAM_APP_ID, "X-IG-WWW-Claim": "0", "X-Requested-With": "XMLHttpRequest",
  };
}

export async function request_json(url: string, cookies: Cookies, referer: string, label: string, signal?: AbortSignal): Promise<Record<string, unknown>> {
  const target = new URL(url);
  if (target.origin !== "https://www.instagram.com" || !target.pathname.startsWith("/api/v1/")) throw new WebApiError("authenticated API URL must be an Instagram web v1 endpoint");
  try {
    const value = await http_request_json(url, auth_headers(cookies, referer), signal);
    if (value === null || typeof value !== "object" || Array.isArray(value)) throw new WebApiError(`${label} response was not a JSON object`, 0, null, url);
    return object(value);
  } catch (error) {
    if (error instanceof WebApiError) throw error;
    if (error instanceof InstagramHttpError) throw new WebApiError(`${label} HTTP ${error.status}`, error.status, error.retry_after, url);
    signal?.throwIfAborted();
    throw new WebApiError(`${label} request failed: ${String(error)}`, 0, null, url);
  }
}

export async function profile_id(username: string, cookies: Cookies, signal?: AbortSignal): Promise<string> {
  const referer = `https://www.instagram.com/${username}/`;
  try {
    const data = await request_json(`https://www.instagram.com/api/v1/users/web_profile_info/?username=${encodeURIComponent(username)}`, cookies, referer, "profile info", signal);
    const id = object(object(data.data).user).id;
    if (!id) throw new WebApiError(`profile info did not include an id for @${username}`);
    return String(id);
  } catch (error) {
    if (!(error instanceof WebApiError) || ![400, 429].includes(error.status)) throw error;
    const data = await request_json(`https://www.instagram.com/api/v1/feed/user/${encodeURIComponent(username)}/username/?count=1`, cookies, referer, "profile feed", signal);
    for (const candidate of [data.user, ...array(data.items).map((item) => object(item).user)]) {
      const user = object(candidate);
      if (user.pk || user.id) return String(user.pk || user.id);
    }
    throw new WebApiError(`profile feed did not include an id for @${username}`);
  }
}
