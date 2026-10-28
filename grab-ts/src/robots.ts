/** robots.txt parsing and matching, plus page-level robots meta helpers. */

import { trim_whitespace } from "./whitespace.ts";

export interface Rule {
  readonly pattern: string;
  readonly allow: boolean;
}

export const MAX_ROBOTS_BYTES = 512 * 1024;

/** A selected robots.txt user-agent group's crawl rules. Delay is seconds. */
export interface Matcher {
  readonly rules: readonly Rule[];
  readonly sitemaps: readonly string[];
  readonly crawlDelay: number;
}

interface Group {
  agents: string[];
  rules: Rule[];
  delay: number;
}

export function allowAll(): Matcher {
  return { rules: [], sitemaps: [], crawlDelay: 0 };
}

/** Parse robots.txt for the most specific matching agent group. */
export function parse(data: string, agent: string): Matcher {
  const groups: Group[] = [];
  let current: Group | undefined;
  const sitemaps: string[] = [];
  let startedRules = false;

  for (const line of lines(data)) {
    const field = splitField(stripComment(line));
    if (field === undefined) continue;
    const [rawKey, value] = field;
    const key = rawKey.toLowerCase();
    if (key === "user-agent") {
      if (current === undefined || startedRules) {
        if (current !== undefined) groups.push(current);
        current = { agents: [], rules: [], delay: 0 };
        startedRules = false;
      }
      current.agents.push(value.toLowerCase());
    } else if (key === "allow" && current !== undefined) {
      current.rules.push({ pattern: value, allow: true });
      startedRules = true;
    } else if (key === "disallow" && current !== undefined) {
      current.rules.push({ pattern: value, allow: false });
      startedRules = true;
    } else if (key === "crawl-delay" && current !== undefined) {
      const delay = parseDelay(value);
      if (delay !== undefined) current.delay = delay;
      startedRules = true;
    } else if (key === "sitemap" && value !== "") {
      sitemaps.push(value);
    }
  }
  if (current !== undefined) groups.push(current);

  const group = selectGroup(groups, agent.toLowerCase());
  return {
    rules: group?.rules ?? [],
    sitemaps,
    crawlDelay: group?.delay ?? 0,
  };
}

/** Whether a path is allowed by the matcher's longest matching rule. */
export function allowed(matcher: Matcher, path: string): boolean {
  const target = path || "/";
  let bestLength = -1;
  let bestAllow = true;
  for (const rule of matcher.rules) {
    if (rule.pattern === "" || !matchPattern(rule.pattern, target)) continue;
    const length = rule.pattern.length;
    if (length > bestLength || (length === bestLength && rule.allow)) {
      bestLength = length;
      bestAllow = rule.allow;
    }
  }
  return bestLength < 0 || bestAllow;
}

/** Match robots wildcards; a trailing `$` anchors to the end of the path. */
export function matchPattern(pattern: string, path: string): boolean {
  const anchored = pattern.endsWith("$");
  if (anchored) pattern = pattern.slice(0, -1);
  const segments = pattern.split("*");
  let position = 0;
  for (let index = 0; index < segments.length; index++) {
    const segment = segments[index]!;
    if (segment === "") continue;
    if (index === 0) {
      if (!path.startsWith(segment, position)) return false;
      position += segment.length;
      continue;
    }
    const found = path.indexOf(segment, position);
    if (found < 0) return false;
    position = found + segment.length;
  }
  if (anchored) {
    const last = [...segments].reverse().find((segment) => segment !== "");
    if (last !== undefined && !path.endsWith(last)) return false;
    if (!pattern.endsWith("*") && position !== path.length) return false;
  }
  return true;
}

/** Whether a robots meta tag contains the comma-separated `nofollow` token. */
export function metaRobotsNofollow(name: string, content: string): boolean {
  return name.toLowerCase() === "robots" && content.split(",").some((token) => trim_whitespace(token).toLowerCase() === "nofollow");
}

/** Whether page links should be enqueued under the robots policy. */
export function shouldEnqueuePageLinks(respectRobots: boolean, hasMetaNofollow: boolean): boolean {
  return !(respectRobots && hasMetaNofollow);
}

function selectGroup(groups: readonly Group[], agent: string): Group | undefined {
  let star: Group | undefined;
  let specific: Group | undefined;
  let bestLength = -1;
  for (const group of groups) {
    for (const candidate of group.agents) {
      if (candidate === "*") {
        star = group;
      } else if ((agent.startsWith(candidate) || agent.includes(candidate)) && candidate.length > bestLength) {
        bestLength = candidate.length;
        specific = group;
      }
    }
  }
  return specific ?? star;
}

function parseDelay(value: string): number | undefined {
  const normalized = trim_whitespace(value);
  if (!/^[+-]?(?:(?:\d(?:_?\d)*(?:\.(?:\d(?:_?\d)*)?)?|\.\d(?:_?\d)*)(?:[eE][+-]?\d(?:_?\d)*)?|inf(?:inity)?|nan)$/i.test(normalized)) return undefined;
  const delay = Number(normalized.replaceAll("_", ""));
  return Number.isFinite(delay) && delay > 0 && delay < 86_400_000_000_000 ? delay : undefined;
}

function lines(data: string): string[] {
  const result = data.split("\n");
  if (result.at(-1) === "") result.pop();
  return result.map((line) => line.endsWith("\r") ? line.slice(0, -1) : line);
}

function stripComment(line: string): string {
  const index = line.indexOf("#");
  return index < 0 ? line : line.slice(0, index);
}

function splitField(line: string): [string, string] | undefined {
  const trimmed = trim_whitespace(line);
  const colon = trimmed.indexOf(":");
  if (colon < 0) return undefined;
  const key = trim_whitespace(trimmed.slice(0, colon));
  if (key === "") return undefined;
  return [key, trim_whitespace(trimmed.slice(colon + 1))];
}

