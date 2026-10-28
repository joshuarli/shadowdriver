import { type NodeNetAddress, node_listen, node_make_temp_dir, node_symlink, node_write_file, node_write_text_file } from "./support.ts";
import { serve_archive } from "../src/serve.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

test("archive server streams requested video ranges and rejects missing paths", async () => {
  const root = await node_make_temp_dir();
  const outside = await node_make_temp_dir();
  await node_write_text_file(`${root}/index.html`, "archive");
  await node_write_file(`${root}/clip.mp4`, new TextEncoder().encode("0123456789"));
  await node_write_text_file(`${outside}/secret.txt`, "secret");
  await node_symlink(outside, `${root}/escape`);
  const reservation = await node_listen({ hostname: "127.0.0.1", port: 0 });
  const port = (reservation.addr as NodeNetAddress).port;
  reservation.close();
  const abort = new AbortController();
  const server = serve_archive(root, port, abort.signal);
  try {
    let response: Response | null = null;
    for (let attempt = 0; attempt < 20; attempt++) {
      try { response = await fetch(`http://127.0.0.1:${port}/clip.mp4`, { headers: { Range: "bytes=2-5" } }); break; }
      catch { await new Promise((resolve) => setTimeout(resolve, 10)); }
    }
    assert(response?.status === 206 && response.headers.get("Content-Range") === "bytes 2-5/10");
    assert(await response.text() === "2345");
    const missing = await fetch(`http://127.0.0.1:${port}/missing`);
    assert(missing.status === 404);
    const invalidRange = await fetch(`http://127.0.0.1:${port}/clip.mp4`, { headers: { Range: "bytes=20-30" } });
    assert(invalidRange.status === 416);
    const escaped = await fetch(`http://127.0.0.1:${port}/escape/secret.txt`);
    assert(escaped.status === 404);
    const malformed = await fetch(`http://127.0.0.1:${port}/%ZZ`);
    assert(malformed.status === 400);
  } finally {
    abort.abort();
    await server;
  }
});
