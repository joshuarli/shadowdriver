import { InstagramHttpError } from "../src/errors.ts";
import { update_profiles_and_download } from "../src/update.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

Deno.test("update scans normal and saved scopes before downloading", async () => {
  const calls: string[] = [];
  await update_profiles_and_download(
    async (saved) => { calls.push(saved ? "saved" : "profile"); },
    async () => { calls.push("download"); },
    new AbortController().signal,
  );
  assert(JSON.stringify(calls) === JSON.stringify(["profile", "saved", "download"]));
});

Deno.test("update continues to the saved scan and download after an ordinary profile failure", async () => {
  const calls: string[] = [];
  const errors: string[] = [];
  const original_error = console.error;
  console.error = (...values: unknown[]) => { errors.push(values.join(" ")); };
  try {
    await update_profiles_and_download(
      async (saved) => { calls.push(saved ? "saved" : "profile"); throw new Error(saved ? "saved grid failed" : "grid failed"); },
      async () => { calls.push("download"); },
      new AbortController().signal,
    );
  } finally { console.error = original_error; }
  assert(JSON.stringify(calls) === JSON.stringify(["profile", "saved", "download"]));
  assert(errors[0] === "update: profile scan phase failed; continuing to downloads (Error: grid failed)");
  assert(errors[1] === "update: saved-profile scan phase failed; continuing to downloads (Error: saved grid failed)");
});

Deno.test("update stops immediately on HTTP 429 and does not download", async () => {
  const calls: string[] = [];
  let received: unknown;
  try {
    await update_profiles_and_download(
      async (saved) => { calls.push(saved ? "saved" : "profile"); throw new InstagramHttpError("profile feed", 429, 120); },
      async () => { calls.push("download"); },
      new AbortController().signal,
    );
  } catch (error) { received = error; }
  assert(received instanceof InstagramHttpError && received.status === 429);
  assert(JSON.stringify(calls) === JSON.stringify(["profile"]));
});

Deno.test("update does not report cancellation as an ordinary scan failure", async () => {
  const controller = new AbortController();
  controller.abort(new Error("cancelled"));
  let reported = false;
  const original_error = console.error;
  console.error = () => { reported = true; };
  try {
    let rejected = false;
    try {
      await update_profiles_and_download(async () => { throw new Error("scan interrupted"); }, async () => undefined, controller.signal);
    } catch { rejected = true; }
    assert(rejected && !reported);
  } finally { console.error = original_error; }
});
