import { default_chromium_binary } from "shadowdriver";
import { assert, equal, repository_work_dir, serve } from "../support.ts";

Deno.test({
  name: "shared browser admission preserves two active documents per site",
  timeout: 180_000,
  fn: async () => {
    let active = 0;
    let arrivals = 0;
    let releaseDocuments: (() => void) | undefined;
    let resolveArrivals: (() => void) | undefined;
    const documentGate = new Promise<void>((resolve) => releaseDocuments = resolve);
    const fourDocuments = new Promise<void>((resolve) => resolveArrivals = resolve);
    const activeByHost = new Map<string, number>();
    const peakByHost = new Map<string, number>();
    const arrivalLog: string[] = [];
    const server = serve(async (request) => {
      const url = new URL(request.url);
      const path = url.pathname;
      if (path === "/") {
        return new Response(`<html><body><a href="/child-one">one</a><a href="/child-two">two</a><main>${"multi-site capture fixture ".repeat(24)}</main></body></html>`, { headers: { "content-type": "text/html" } });
      }
      if (["/child-one", "/child-two"].includes(path)) {
        const host = request.headers.get("host") ?? "";
        arrivalLog.push(`${request.method} ${host} ${path} dest=${request.headers.get("sec-fetch-dest")} mode=${request.headers.get("sec-fetch-mode")} purpose=${request.headers.get("purpose")}`);
        if (request.method !== "GET") return new Response(null);
        const current = (activeByHost.get(host) ?? 0) + 1;
        activeByHost.set(host, current);
        peakByHost.set(host, Math.max(peakByHost.get(host) ?? 0, current));
        active += 1;
        arrivals += 1;
        if (arrivals === 4) resolveArrivals?.();
        await documentGate;
        active -= 1;
        const remaining = (activeByHost.get(host) ?? 1) - 1;
        if (remaining === 0) activeByHost.delete(host);
        else activeByHost.set(host, remaining);
        return new Response(`<html><body><main>${path.slice(1)} ${"concurrent capture page ".repeat(20)}</main></body></html>`, { headers: { "content-type": "text/html" } });
      }
      return new Response("missing", { status: 404 });
    });
    const root = await Deno.makeTempDir({ dir: repository_work_dir(), prefix: "grab-multisite-fairness-" });
    try {
      const port = new URL(server.origin).port;
      const seeds = [`http://a.localhost:${port}`, `http://b.localhost:${port}`];
      const binary = await default_chromium_binary();
      const crawl = new Deno.Command(Deno.execPath(), {
        cwd: new URL("../../", import.meta.url),
        args: [
          "run", "--allow-read", "--allow-write", "--allow-net", "--allow-env", "--allow-run", "--allow-sys",
          "src/main.ts", "--out", `${root}/mirrors`, "--profile-root", `${root}/browser`, "--binary", binary,
          "--http-only", "--no-sitemap", "-j2", ...seeds,
        ],
        stdout: "piped",
        stderr: "piped",
      }).output();
      const arrived = await Promise.race([
        fourDocuments.then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), 45_000)),
      ]);
      if (!arrived) {
        releaseDocuments?.();
        const output = await crawl;
        assert(false, `four child document navigations did not reach the rendezvous: ${JSON.stringify(arrivalLog)}\n${new TextDecoder().decode(output.stdout)}\n${new TextDecoder().decode(output.stderr)}`);
      }
      const activeAtRendezvous = active;
      const activeByHostAtRendezvous = Object.fromEntries(activeByHost);
      const peakByHostAtRendezvous = Object.fromEntries(peakByHost);
      const arrivalsAtRendezvous = [...arrivalLog];
      const expectedHosts = seeds.map((seed) => new URL(seed).host);
      releaseDocuments?.();
      const output = await crawl;
      const stdout = new TextDecoder().decode(output.stdout);
      const stderr = new TextDecoder().decode(output.stderr);
      assert(output.code === 0, `${stdout}\n${stderr}`);
      equal(activeAtRendezvous, 4);
      const evidence = `seeds=${JSON.stringify(seeds)} active=${JSON.stringify(activeByHostAtRendezvous)} peak=${JSON.stringify(peakByHostAtRendezvous)} arrivals=${JSON.stringify(arrivalsAtRendezvous)}\n${stderr}`;
      for (const host of expectedHosts) {
        assert(activeByHostAtRendezvous[host] === 2, `${host} did not have two active child documents: ${evidence}`);
        assert(peakByHostAtRendezvous[host] === 2, `${host} did not peak at two active child documents: ${evidence}`);
      }
      for (const seed of seeds) {
        const mirror = `${root}/mirrors/${new URL(seed).hostname}`;
        for (const page of ["child-one", "child-two"]) assert((await Deno.stat(`${mirror}/${page}/index.html`)).isFile);
      }
      const telemetryEvidence = await Promise.all(expectedHosts.map(async (host) => {
        const path = `${root}/mirrors/${new URL(`http://${host}`).hostname}/_grab/chromium.log`;
        return [host, await Deno.readTextFile(path)] as const;
      }));
      const sharedTargetsObserved = telemetryEvidence.every(([, contents]) => {
        const lines = contents.trim().split("\n");
        const header = lines[0]!.split("\t");
        const targetIndex = header.indexOf("targets");
        return targetIndex >= 0 && lines.slice(1).some((line) => {
          const fields = line.split("\t");
          return fields[1] === "snapshot" && Number(fields[targetIndex]) >= 4;
        });
      });
      assert(sharedTargetsObserved, `shared completion telemetry did not preserve four concurrent targets: ${JSON.stringify(telemetryEvidence)}\n${evidence}`);
    } finally {
      releaseDocuments?.();
      await server.close();
      await Deno.remove(root, { recursive: true });
    }
  },
});
