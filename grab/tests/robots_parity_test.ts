import { allowed, allowAll, matchPattern, metaRobotsNofollow, parse, shouldEnqueuePageLinks } from "../src/robots.ts";
import { equal } from "./support.ts";

Deno.test("allow_all", () => {
  const matcher = allowAll();
  equal(matcher, { rules: [], sitemaps: [], crawlDelay: 0 });
  equal(allowed(matcher, "/anything"), true);
  equal(allowed(matcher, "/"), true);
});

Deno.test("disallow slash", () => {
  const matcher = parse("User-agent: *\nDisallow: /\n", "grab");
  equal(allowed(matcher, "/"), false);
  equal(allowed(matcher, "/anything"), false);
});

Deno.test("allow path and longer rule wins", () => {
  const matcher = parse("User-agent: *\nDisallow: /private\nAllow: /public\n", "grab");
  equal([allowed(matcher, "/private"), allowed(matcher, "/private/more"), allowed(matcher, "/public"), allowed(matcher, "/other")], [false, false, true, true]);
  const specific = parse("User-agent: *\nAllow: /foo/bar\nDisallow: /foo\n", "grab");
  equal([allowed(specific, "/foo/bar"), allowed(specific, "/foo/baz")], [true, false]);
});

Deno.test("specific agent, wildcard pattern, anchored pattern and sitemap collection", () => {
  const data = "User-agent: google\nDisallow: /\nUser-agent: *\nAllow: /\n";
  equal(allowed(parse(data, "grab"), "/anything"), true);
  equal(allowed(parse(data, "google"), "/anything"), false);
  const wildcard = parse("User-agent: *\nDisallow: /*/private\n", "grab");
  equal([allowed(wildcard, "/a/private"), allowed(wildcard, "/foo/private/bar"), allowed(wildcard, "/public")], [false, false, true]);
  const anchored = parse("User-agent: *\nDisallow: /tmp$\n", "grab");
  equal([allowed(anchored, "/tmp"), allowed(anchored, "/tmp/file")], [false, true]);
  equal(parse("Sitemap: https://example.com/sitemap.xml\nUser-agent: *\nDisallow:\n", "grab").sitemaps, ["https://example.com/sitemap.xml"]);
});

Deno.test("directives before a user-agent group have no rules", () => {
  const matcher = parse("Disallow: /\nAllow: /x\nSitemap: https://example.com/s.xml\n", "grab");
  equal(matcher.rules, []);
  equal(allowed(matcher, "/anything"), true);
  equal(matcher.sitemaps, ["https://example.com/s.xml"]);
});

Deno.test("consecutive user-agent lines share a group", () => {
  const data = "User-agent: a\nUser-agent: b\nDisallow: /x\n";
  for (const agent of ["a", "b", "abc"]) equal(allowed(parse(data, agent), "/x"), false);
});

Deno.test("a user-agent line after rules starts a new group", () => {
  const matcher = parse("User-agent: a\nDisallow: /x\nUser-agent: b\nDisallow: /y\n", "a");
  equal(matcher.rules, [{ pattern: "/x", allow: false }]);
  equal(parse("User-agent: a\nDisallow: /x\nUser-agent: b\nDisallow: /y\n", "b").rules, [{ pattern: "/y", allow: false }]);
});

Deno.test("crawl-delay starts a new user-agent group", () => {
  const data = "User-agent: a\nCrawl-delay: 5\nUser-agent: b\nDisallow: /x\n";
  equal(parse(data, "a").rules, []);
  equal(parse(data, "a").crawlDelay, 5);
  equal(parse(data, "b").rules, [{ pattern: "/x", allow: false }]);
});

Deno.test("empty disallow allows all and does not erase a prior rule", () => {
  const allowAllMatcher = parse("User-agent: *\nDisallow:\n", "grab");
  equal([allowed(allowAllMatcher, "/"), allowed(allowAllMatcher, "/anything")], [true, true]);
  const matcher = parse("User-agent: *\nDisallow: /private\nDisallow:\n", "grab");
  equal([allowed(matcher, "/private"), allowed(matcher, "/public")], [false, true]);
});

Deno.test("an empty path is treated as root", () => {
  equal(allowed(parse("User-agent: *\nDisallow: /\n", "grab"), ""), false);
});

Deno.test("comments are stripped before parsing", () => {
  const matcher = parse("# header\nUser-agent: * # everything\nDisallow: /foo#bar\n", "grab");
  equal(matcher.rules, [{ pattern: "/foo", allow: false }]);
  equal([allowed(matcher, "/foo"), allowed(matcher, "/foobar")], [false, false]);
});

Deno.test("malformed lines are ignored", () => {
  equal(parse("User-agent: *\nDisallow\n\n: value\n   \nDisallow: /x\n", "grab").rules, [{ pattern: "/x", allow: false }]);
});

Deno.test("LF, CRLF and a final line without newline are accepted", () => {
  for (const data of ["User-agent: *\nDisallow: /x", "User-agent: *\r\nDisallow: /x\r\n", "User-agent: *\nDisallow: /x\n"]) {
    equal(allowed(parse(data, "grab"), "/x"), false);
  }
});

Deno.test("the first colon splits a directive field", () => {
  equal(parse("User-agent: *\nDisallow: /search:old\n", "grab").rules, [{ pattern: "/search:old", allow: false }]);
});

Deno.test("user-agent matching is case-insensitive and accepts substrings", () => {
  const data = "User-agent: GOOGLEBOT\nDisallow: /\n";
  equal([allowed(parse(data, "GoogleBot"), "/x"), allowed(parse(data, "googlebot"), "/x")], [false, false]);
  const substring = parse("User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n", "grab");
  equal([allowed(substring, "/x"), allowed(parse("User-agent: ra\nDisallow: /\nUser-agent: *\nAllow: /\n", "other"), "/x")], [false, true]);
});

Deno.test("longest user-agent token wins", () => {
  const data = "User-agent: grab\nAllow: /\nUser-agent: grabber\nDisallow: /\n";
  equal([allowed(parse(data, "grab"), "/x"), allowed(parse(data, "grabber"), "/x")], [true, false]);
});

Deno.test("the star group is the fallback and the last star group wins", () => {
  const fallback = parse("User-agent: google\nDisallow: /\nUser-agent: *\nDisallow: /only\n", "grab");
  equal([allowed(fallback, "/only"), allowed(fallback, "/other")], [false, true]);
  const last = parse("User-agent: *\nDisallow: /a\nUser-agent: *\nDisallow: /b\n", "grab");
  equal(last.rules, [{ pattern: "/b", allow: false }]);
  equal([allowed(last, "/a"), allowed(last, "/b")], [true, false]);
});

Deno.test("sitemaps are collected across groups and empty values are skipped", () => {
  const matcher = parse("Sitemap: https://example.com/a.xml\nUser-agent: a\nDisallow: /\nSitemap: https://example.com/b.xml\n", "a");
  equal(matcher.sitemaps, ["https://example.com/a.xml", "https://example.com/b.xml"]);
  equal(allowed(matcher, "/x"), false);
  equal(parse("Sitemap:\nSitemap: https://example.com/a.xml\n", "grab").sitemaps, ["https://example.com/a.xml"]);
});

Deno.test("match_pattern follows wildcard and end-anchor rules", () => {
  const cases: [string, string, boolean][] = [
    ["/private", "/private", true], ["/private", "/private/more", true], ["/private", "/pub", false],
    ["/*/private", "/a/private", true], ["/*/private", "/a/b/private", true], ["*/private", "/private", true],
    ["*", "/anything", true], ["*", "/", true], ["", "/anything", true], ["/tmp$", "/tmp", true],
    ["/tmp$", "/tmp/file", false], ["/foo*", "/foo", true], ["/foo*", "/foobar", true],
    ["/foo*$", "/foo", true], ["/foo*$", "/foobar", false], ["/foo*$", "/barfoo", false],
    ["/a*b*c$", "/axxbyyc", true], ["/a*b*c$", "/axxbyy", false], ["/private$", "/private/more", false],
    ["$", "", true], ["$", "/", false],
  ];
  for (const [pattern, path, expected] of cases) equal(matchPattern(pattern, path), expected);
});

Deno.test("allow wins a tie between matching rules", () => {
  for (const directives of ["Disallow: /same\nAllow: /same", "Allow: /same\nDisallow: /same"]) {
    equal(allowed(parse(`User-agent: *\n${directives}\n`, "grab"), "/same"), true);
  }
});

Deno.test("crawl-delay parses Python float spellings", () => {
  for (const value of ["1", "1.5", "0.25", " 2 ", "1e1", "0.1", "1_0"]) {
    equal(parse(`User-agent: *\nCrawl-delay: ${value}\n`, "grab").crawlDelay, Number(value.replaceAll("_", "")));
  }
});

Deno.test("invalid, non-positive and out-of-range crawl delays are ignored", () => {
  for (const value of ["0", "-1", "-0.5", "abc", "1s", "", "nan", "inf", "-inf", "1e20", "1e999", "0x10", "86400000000000"]) {
    equal(parse(`User-agent: *\nCrawl-delay: ${value}\n`, "grab").crawlDelay, 0);
  }
});

Deno.test("crawl-delay is selected per group", () => {
  const data = "User-agent: google\nCrawl-delay: 5\nUser-agent: *\nCrawl-delay: 1\n";
  equal([parse(data, "google").crawlDelay, parse(data, "grab").crawlDelay], [5, 1]);
});

Deno.test("robot directive trimming uses the Unicode White_Space property", () => {
  const whitespace = [0x09, 0x0b, 0x0c, 0x20, 0x85, 0xa0, 0x1680, ...Array.from({ length: 11 }, (_, i) => 0x2000 + i), 0x2028, 0x2029, 0x202f, 0x205f, 0x3000];
  for (const codepoint of whitespace) {
    const character = String.fromCodePoint(codepoint);
    equal(parse(`User-agent:${character}*\nDisallow:${character}/x${character}\n`, "grab").rules, [{ pattern: "/x", allow: false }]);
  }
  for (const codepoint of [0x1c, 0x1d, 0x1e, 0x1f, 0x200b, 0xfeff, 0x00]) {
    const character = String.fromCodePoint(codepoint);
    equal(parse(`User-agent:${character}*\nDisallow:${character}/x${character}\n`, "grab").rules, []);
  }
});

Deno.test("meta robots nofollow is reported independently from enforcement", () => {
  equal(metaRobotsNofollow("robots", "noindex, nofollow"), true);
  equal(metaRobotsNofollow("robots", "nofollow"), true);
  equal(shouldEnqueuePageLinks(false, true), true);
});

Deno.test("meta robots nofollow matches only a comma-separated robots token", () => {
  const cases: [string, string, boolean][] = [
    ["robots", "nofollow", true], ["ROBOTS", "NOFOLLOW", true], ["robots", "noindex, nofollow", true],
    ["robots", "noindex,  nofollow ", true], ["robots", " nofollow ", true], ["robots", "nofollow,nofollow", true],
    ["robots", "noindex", false], ["robots", "index, follow", false], ["robots", "nofollowx", false],
    ["robots", "", false], ["description", "nofollow", false], ["", "nofollow", false],
  ];
  for (const [name, content, expected] of cases) equal(metaRobotsNofollow(name, content), expected);
});

Deno.test("robots nofollow suppresses page links only when robots are respected", () => {
  equal([
    shouldEnqueuePageLinks(true, true), shouldEnqueuePageLinks(true, false),
    shouldEnqueuePageLinks(false, true), shouldEnqueuePageLinks(false, false),
  ], [false, true, true, true]);
});
