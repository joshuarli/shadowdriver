import { join } from "node:path";
import { assert } from "./support.ts";

for (const target of ["clean", "clean-browser"] as const) {
  Deno.test(`make ${target} removes only Grab's managed browser profile`, async () => {
    const root = await Deno.makeTempDir({ prefix: `grab-clean-${target}-`, dir: decodeURIComponent(new URL("../../.work/tmp/", import.meta.url).pathname) });
    const home = `${root}/home`;
    const grabProfile = `${home}/.cache/grab/profile-chromium`;
    const sharedProfile = `${home}/.cache/shadowdriver/chromium-profile`;
    const sharedExtensions = `${home}/.cache/shadowdriver/extensions`;
    try {
      await Deno.mkdir(grabProfile, { recursive: true });
      await Deno.mkdir(sharedProfile, { recursive: true });
      await Deno.mkdir(sharedExtensions, { recursive: true });
      await Deno.writeTextFile(`${grabProfile}/owned`, "grab");
      await Deno.writeTextFile(`${sharedProfile}/authenticated`, "keep");
      await Deno.writeTextFile(`${sharedExtensions}/extension.crx`, "keep");
      const result = await new Deno.Command("make", {
        cwd: root,
        args: ["-f", new URL("../Makefile", import.meta.url).pathname, target],
        env: { HOME: home },
        stdout: "piped",
        stderr: "piped",
      }).output();
      const stderr = new TextDecoder().decode(result.stderr);
      assert(result.code === 0, `make ${target} failed: ${stderr}`);
      assert(!(await Deno.stat(grabProfile).then(() => true).catch(() => false)));
      assert(await Deno.readTextFile(join(sharedProfile, "authenticated")) === "keep");
      assert(await Deno.readTextFile(join(sharedExtensions, "extension.crx")) === "keep");
    } finally { await Deno.remove(root, { recursive: true }); }
  });
}
