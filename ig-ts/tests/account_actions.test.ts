import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const source = join(import.meta.dirname, "..", "src");
const input = /\.click\(|dispatchMouseEvent|Input\.dispatch|new MouseEvent|\.submit\(\)/;
const allowed = [
  ["scraper.ts", `article button[aria-label="Next"]`],
  ["main.ts", "if (text === 'Follow' || text === 'Follow back') { element.click();"],
] as const;

function files(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? files(join(dir, entry.name)) : /\.(ts|js)$/.test(entry.name) ? [join(dir, entry.name)] : []);
}

test("archive code issues no synthetic input except carousel navigation and the follow command", () => {
  const found = new Set<string>();
  for (const path of files(source)) {
    const name = relative(source, path);
    for (const line of readFileSync(path, "utf8").split("\n")) {
      if (!input.test(line)) continue;
      const match = allowed.find(([file, needle]) => file === name && line.includes(needle));
      if (!match) throw new Error(`unreviewed synthetic input in ${name}: ${line.trim()}`);
      found.add(match.join("\0"));
    }
  }
  if (found.size !== allowed.length) throw new Error(`allowed input sites missing: ${allowed.filter((a) => !found.has(a.join("\0"))).map((a) => a[0]).join(", ")}`);
});
