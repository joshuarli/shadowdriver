import type { Tab } from "shadowdriver";
import { HqVideoFetchError, WebApiError } from "./errors.ts";
import { instagram_cookie_values, request_json } from "./web_api.ts";
import { array, object, number } from "./types.ts";

export interface HqVideoTracks {
  readonly video_url: string;
  readonly audio_url: string;
  readonly width: number;
  readonly height: number;
  readonly video_bitrate: number;
  readonly audio_bitrate: number;
}

const ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

export function shortcode_to_media_id(shortcode: string): string {
  const value = shortcode.length > 28 ? shortcode.slice(0, -28) : shortcode;
  if (!value) throw new HqVideoFetchError("empty shortcode for media ID lookup");
  let result = 0n;
  for (const character of value) {
    const digit = ALPHABET.indexOf(character);
    if (digit < 0) throw new HqVideoFetchError("invalid shortcode for media ID lookup");
    result = result * 64n + BigInt(digit);
  }
  return String(result);
}

interface XmlNode {
  readonly name: string;
  readonly attributes: Readonly<Record<string, string>>;
  readonly children: XmlNode[];
  text: string;
}

function xml_text(value: string): string {
  return value.replace(/&(?:amp|lt|gt|quot|apos|#\d+|#x[\da-f]+);/gi, (entity) => {
    const named: Record<string, string> = { "&amp;": "&", "&lt;": "<", "&gt;": ">", "&quot;": '"', "&apos;": "'" };
    if (named[entity] !== undefined) return named[entity];
    const code = entity.toLowerCase().startsWith("&#x") ? Number.parseInt(entity.slice(3, -1), 16) : Number(entity.slice(2, -1));
    return code > 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff) ? String.fromCodePoint(code) : "";
  });
}

/** DASH parsing accepts elements and attributes only; declarations cannot define entities or fetch external data. */
function parse_xml(value: string): XmlNode | null {
  const root: XmlNode = { name: "", attributes: {}, children: [], text: "" };
  const stack = [root];
  const tokens = /<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!\[CDATA\[[\s\S]*?\]\]>|<[^>"']*(?:"[^"]*"|'[^']*')[^>]*>|<[^>]*>|[^<]+/g;
  let position = 0;
  for (const match of value.matchAll(tokens)) {
    if (match.index !== position) return null;
    position += match[0].length;
    const token = match[0];
    const parent = stack.at(-1);
    if (!parent) return null;
    if (token.startsWith("<!--") || token.startsWith("<?")) continue;
    if (token.startsWith("<![CDATA[")) { parent.text += token.slice(9, -3); continue; }
    if (token.startsWith("<!")) return null;
    if (!token.startsWith("<")) { parent.text += xml_text(token); continue; }
    if (token.startsWith("</")) {
      if (stack.length === 1 || parent.name !== token.slice(2, -1).trim()) return null;
      stack.pop();
      continue;
    }
    const opening = /^<([\w:.-]+)([\s\S]*?)\/?\s*>$/.exec(token);
    if (!opening?.[1]) return null;
    const attributes: Record<string, string> = {};
    const attrSource = opening[2] ?? "";
    for (const attribute of attrSource.matchAll(/([\w:.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')/g)) {
      if (attribute[1]) attributes[attribute[1]] = xml_text(attribute[2] ?? attribute[3] ?? "");
    }
    const node: XmlNode = { name: opening[1], attributes, children: [], text: "" };
    parent.children.push(node);
    if (!/\/\s*>$/.test(token)) stack.push(node);
  }
  return position === value.length && stack.length === 1 && root.children.length === 1 ? root : null;
}

function local_name(node: XmlNode): string { return node.name.split(":").at(-1) ?? node.name; }
function child_text(node: XmlNode, name: string): string | null { return node.children.find((child) => local_name(child) === name)?.text.trim() || null; }

export function parse_hq_video_tracks(manifest: string): HqVideoTracks | null {
  const root = parse_xml(manifest);
  if (!root) return null;
  interface Track { url: string; width: number; height: number; bandwidth: number; }
  const videos: Track[] = [];
  const audios: Track[] = [];
  function walk(node: XmlNode): void {
    if (local_name(node) === "AdaptationSet") {
      const attrs = node.attributes;
      for (const rep of node.children.filter((child) => local_name(child) === "Representation")) {
        const url = child_text(rep, "BaseURL") ?? child_text(node, "BaseURL");
        if (!url || !/^https?:\/\//.test(url)) continue;
        const width = number(rep.attributes.width) || number(attrs.width);
        const height = number(rep.attributes.height) || number(attrs.height);
        const codecs = rep.attributes.codecs ?? attrs.codecs ?? "";
        const type = (attrs.contentType ?? "").toLowerCase();
        const mime = (attrs.mimeType ?? "").toLowerCase();
        const track = { url, width, height, bandwidth: number(rep.attributes.bandwidth) };
        if (type === "audio" || mime.startsWith("audio/") || codecs.startsWith("mp4a")) audios.push(track);
        else if (type === "video" || mime.startsWith("video/") || width || height) videos.push(track);
      }
    }
    for (const child of node.children) walk(child);
  }
  walk(root);
  const video = videos.sort((a, b) => b.width * b.height - a.width * a.height || b.height - a.height || b.bandwidth - a.bandwidth)[0];
  const audio = audios.sort((a, b) => b.bandwidth - a.bandwidth)[0];
  return video && audio ? { video_url: video.url, audio_url: audio.url, width: video.width, height: video.height, video_bitrate: video.bandwidth, audio_bitrate: audio.bandwidth } : null;
}

export async function resolve_hq_video_tracks(tab: Tab, shortid: string, signal?: AbortSignal): Promise<HqVideoTracks | null> {
  try {
    const cookies = await instagram_cookie_values(tab);
    const data = await request_json(`https://www.instagram.com/api/v1/media/${shortcode_to_media_id(shortid)}/info/`, cookies, `https://www.instagram.com/p/${shortid}/`, "HQ video metadata", signal);
    const manifest = object(array(data.items)[0]).video_dash_manifest;
    return typeof manifest === "string" ? parse_hq_video_tracks(manifest) : null;
  } catch (error) {
    if (error instanceof WebApiError) throw new HqVideoFetchError(error.message, error.status, error.retry_after, error.url);
    throw error;
  }
}
