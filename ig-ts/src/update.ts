import { check_abort, InstagramHttpError } from "./errors.ts";

export async function update_profiles_and_download(
  scan: (saved: boolean) => Promise<void>,
  download: () => Promise<void>,
  signal: AbortSignal,
): Promise<void> {
  for (const saved of [false, true]) {
    try { await scan(saved); }
    catch (error) {
      check_abort(signal);
      if (error instanceof InstagramHttpError && error.status === 429) throw error;
      const label = saved ? "saved-profile" : "profile";
      console.error(`update: ${label} scan phase failed; continuing to downloads (${String(error)})`);
    }
  }
  await download();
}
