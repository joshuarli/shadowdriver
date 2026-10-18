import { allowed, parse } from "../src/robots.ts";
import { equal } from "./support.ts";
import cases from "./fixtures/robots.json" with { type: "json" };

Deno.test("Robots agent selection, rule precedence and crawl delays match the Python oracle", () => {
  for (const row of cases) {
    const matcher = parse(row.text, row.agent);
    equal(matcher, { rules: row.rules, sitemaps: row.sitemaps, crawlDelay: row.crawlDelay });
    for (const entry of row.paths) equal(allowed(matcher, entry.path), entry.allowed);
  }
});
