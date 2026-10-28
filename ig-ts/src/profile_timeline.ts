import type { ScrapedPost } from "./types.ts";
import { array, object, number, text } from "./types.ts";
import { delay, ProfileTimelineUnavailableError, WebApiError } from "./errors.ts";
import { request_json } from "./web_api.ts";
import type { Cookies } from "./web_api.ts";

export const PLACEHOLDER_URL = /(?:rsrc\.php|\/null\.(?:jpg|png|gif|webp))(?:$|[?#])/;

function best_variant(candidates: unknown): string | null {
  let best: string | null = null;
  let area = -1;
  for (const item of array(candidates)) {
    const node = object(item);
    if (typeof node.url !== "string" || node.url === "" || PLACEHOLDER_URL.test(node.url)) continue;
    const size = number(node.width) * number(node.height);
    if (size > area) { area = size; best = node.url; }
  }
  return best;
}

export function post_from_timeline_node(raw: unknown, username_hint: string | null = null): ScrapedPost | null {
  const node = object(raw);
  const shortid = text(node.code);
  if (!shortid || !/^[A-Za-z0-9_-]+$/.test(shortid)) return null;
  const username = text(object(node.user).username) ?? username_hint;
  const firstEdge = object(array(object(node.edge_media_to_caption).edges)[0]);
  const caption = text(object(node.caption).text) ?? text(object(firstEdge.node).text);
  const carousel = array(node.carousel_media);
  if (node.media_type === 8 || carousel.length > 0) {
    const urls = carousel.map((child) => {
      const item = object(child);
      return item.media_type === 2 ? best_variant(item.video_versions) : best_variant(object(item.image_versions2).candidates);
    });
    if (urls.every((url) => url === null)) return null;
    return { shortid, username, caption, post_type: "carousel", media_urls: urls.filter((url): url is string => url !== null) };
  }
  const video = node.media_type === 2 || node.product_type === "clips" || node.product_type === "igtv";
  const url = video ? best_variant(node.video_versions) : best_variant(object(node.image_versions2).candidates);
  return url === null ? null : { shortid, username, caption, post_type: video ? "video" : "image", media_urls: [url] };
}

export interface ProfilePostsPage {
  readonly posts: readonly ScrapedPost[];
  readonly end_cursor: string | null;
  readonly has_next_page: boolean;
}

/** The username feed avoids an independently rate-limited profile ID lookup. */
export async function fetch_profile_posts_page(username: string, cookies: Cookies, after: string | null = null, signal?: AbortSignal): Promise<ProfilePostsPage> {
  const query = new URLSearchParams({ count: "12" });
  if (after) query.set("max_id", after);
  const url = `https://www.instagram.com/api/v1/feed/user/${encodeURIComponent(username)}/username/?${query}`;
  for (let attempt = 0; attempt < 4; attempt++) {
    try {
      const data = await request_json(url, cookies, `https://www.instagram.com/${username}/`, "profile timeline", signal);
      if (!Array.isArray(data.items)) throw new ProfileTimelineUnavailableError("profile timeline response did not include items");
      return {
        posts: data.items.map((node) => post_from_timeline_node(node, username)).filter((post): post is ScrapedPost => post !== null),
        end_cursor: data.next_max_id ? String(data.next_max_id) : null,
        has_next_page: Boolean(data.more_available),
      };
    } catch (error) {
      if (!(error instanceof WebApiError)) throw error;
      if (![400, 408, 425, 500, 502, 503, 504].includes(error.status) || attempt === 3) {
        throw new ProfileTimelineUnavailableError(error.message, error.status, error.retry_after, error.url);
      }
      await delay(500 * 2 ** attempt, signal);
    }
  }
  throw new Error("unreachable timeline retry state");
}
