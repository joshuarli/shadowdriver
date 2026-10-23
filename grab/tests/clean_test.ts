import { NodeCommand, node_make_temp_dir, node_mkdir, node_read_file_info, node_read_text_file, node_remove, node_write_text_file } from "./support.ts";
import { join } from "node:path";
import { assert } from "./support.ts";

for (const target of ["clean", "clean-browser"] as const) {
  test(`make ${target} removes only Grab's managed browser profile`, async () => {
    const root = await node_make_temp_dir({ prefix: `grab-clean-${target}-`, dir: decodeURIComponent(new URL("../../.work/tmp/", import.meta.url).pathname) });
    const home = `${root}/home`;
    const grabProfile = `${home}/.cache/grab/profile-chromium`;
    const sharedProfile = `${home}/.cache/shadowdriver/chromium-profile`;
    const sharedExtensions = `${home}/.cache/shadowdriver/extensions`;
    try {
      await node_mkdir(grabProfile, { recursive: true });
      await node_mkdir(sharedProfile, { recursive: true });
      await node_mkdir(sharedExtensions, { recursive: true });
      await node_write_text_file(`${grabProfile}/owned`, "grab");
      await node_write_text_file(`${sharedProfile}/authenticated`, "keep");
      await node_write_text_file(`${sharedExtensions}/extension.crx`, "keep");
      const result = await new NodeCommand("make", {
        cwd: root,
        args: ["-f", new URL("../Makefile", import.meta.url).pathname, target],
        env: { HOME: home },
        stdout: "piped",
        stderr: "piped",
      }).output();
      const stderr = new TextDecoder().decode(result.stderr);
      assert(result.code === 0, `make ${target} failed: ${stderr}`);
      assert(!(await node_read_file_info(grabProfile).then(() => true).catch(() => false)));
      assert(await node_read_text_file(join(sharedProfile, "authenticated")) === "keep");
      assert(await node_read_text_file(join(sharedExtensions, "extension.crx")) === "keep");
    } finally { await node_remove(root, { recursive: true }); }
  });
}
