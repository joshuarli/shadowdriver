import * as fs from "node:fs/promises";
import type { DatabaseSync } from "node:sqlite";
import type { Tab } from "shadowdriver";
import { dirname, basename, join } from "node:path";
import { SegmentCapture } from "./segment_capture.ts";
import { ranked_video_urls, best_audio_url, strip_byte_range } from "./media_selection.ts";
import { resolve_hq_video_tracks } from "./hq_video.ts";
import { save_post, download_bytes, validate_downloaded_bytes } from "./save_post.ts";
import type { SaveOptions } from "./save_post.ts";
import { read_script } from "./browser.ts";
import { dest_path, profile_key, MEDIA_DIR } from "./media.ts";
import { check_abort, delay, InstagramHttpError, RateLimitError } from "./errors.ts";
import { run_command } from "./subprocess.ts";
import type { ScrapedPost } from "./types.ts";
import { reporter, strings } from "./types.ts";

export async function mux_av(video: Uint8Array, audio: Uint8Array, destination: string, signal?: AbortSignal, execute: typeof run_command = run_command): Promise<void> {
  check_abort(signal);
  await fs.mkdir(dirname(destination), { recursive: true });
  const temporary = await fs.mkdtemp(join(dirname(destination), `.${basename(destination)}.mux.`));
  try {
    const videoPath = join(temporary, "video.mp4");
    const audioPath = join(temporary, "audio.mp4");
    const outputPath = join(temporary, "output.mp4");
    await Promise.all([fs.writeFile(videoPath, video), fs.writeFile(audioPath, audio)]);
    await execute("ffmpeg", ["-y", "-loglevel", "error", "-i", videoPath, "-i", audioPath, "-c", "copy", outputPath], signal);
    validate_downloaded_bytes(await fs.readFile(outputPath), destination);
    check_abort(signal);
    await fs.rename(outputPath, destination);
  } finally { await fs.rm(temporary, { recursive: true }); }
}

export interface MuxDownloadOptions {
  readonly max_concurrent_tracks?: 1 | 2;
  readonly execute?: typeof run_command;
}

export async function download_and_mux_av(video_url: string, audio_url: string, destination: string, signal?: AbortSignal, on_rate_limit?: (error: InstagramHttpError) => void, options: MuxDownloadOptions = {}): Promise<void> {
  const urls = [video_url, audio_url] as const;
  const results: PromiseSettledResult<Uint8Array>[] = [];
  let next_track = 0;
  let rate_limited = false;
  const download_track = async () => {
    while (!rate_limited && next_track < urls.length) {
      const index = next_track++;
      try { results[index] = { status: "fulfilled", value: await download_bytes(urls[index]!, signal, on_rate_limit) }; }
      catch (reason) {
        results[index] = { status: "rejected", reason };
        if (reason instanceof InstagramHttpError && reason.status === 429) rate_limited = true;
      }
    }
  };
  const workers = Math.min(options.max_concurrent_tracks ?? 2, urls.length);
  await Promise.all(Array.from({ length: workers }, download_track));
  const limited = results.find((result) => result.status === "rejected" && result.reason instanceof InstagramHttpError && result.reason.status === 429);
  if (limited?.status === "rejected") {
    const error = limited.reason as InstagramHttpError;
    throw new RateLimitError("", error.retry_after, error.url);
  }
  const video = results[0]; const audio = results[1];
  if (!video || !audio) throw new Error("missing mux download result");
  if (video.status === "rejected") throw video.reason;
  if (audio.status === "rejected") throw audio.reason;
  await mux_av(video.value, audio.value, destination, signal, options.execute);
}

export async function resolve_audio_url(tab: Tab, capture: SegmentCapture, before: ReadonlySet<string>): Promise<string | null> {
  const urls = [
    ...strings(await tab.evaluate(read_script("script_video_urls"))), ...capture.audio_bases(before),
    ...strings(await tab.evaluate(read_script("performance_video_urls"))),
  ];
  return best_audio_url(urls);
}

export interface VideoSaveOptions extends SaveOptions {
  readonly capture?: SegmentCapture;
  readonly bases_before?: ReadonlySet<string>;
  readonly hq_video?: boolean;
  readonly resolve_captured_audio?: boolean;
  readonly mux_download?: MuxDownloadOptions;
}

export async function save_video_post_media(tab: Tab, db: DatabaseSync, original: ScrapedPost, options: VideoSaveOptions = {}): Promise<void> {
  if (original.post_type !== "video" || original.media_urls.length !== 1) throw new Error("video save requires exactly one selected URL");
  const output = options.reporter ?? reporter(original.shortid);
  const capture = options.capture ?? new SegmentCapture();
  const before = options.bases_before ?? new Set<string>();
  const selected = original.media_urls[0];
  if (!selected) throw new Error("video save requires a URL");
  const key = options.scope ? profile_key(options.scope.username, options.scope.saved) : original.username;
  const destination = dest_path(original.shortid, 0, 1, ".mp4", options.media_dir ?? MEDIA_DIR, key);
  const saved_mux = async (post: ScrapedPost) => await save_post(db, post, { ...options, fresh_files: new Set([destination]), skip_existing_files: true });
  const fallback = async () => {
    output.progress("CDN fallback save started");
    const { browser_fetch: _browser_fetch, ...cdnOptions } = options;
    await save_post(db, original, { ...cdnOptions, skip_existing_files: false });
  };
  const can_fallback = (error: unknown): void => {
    check_abort(options.signal);
    if (error instanceof InstagramHttpError && error.status === 429) { options.on_rate_limit?.(error); throw new RateLimitError(original.shortid, error.retry_after, error.url); }
  };

  if (options.hq_video ?? true) {
    output.progress("HQ metadata lookup started");
    let tracks = null;
    try { tracks = await resolve_hq_video_tracks(tab, original.shortid, options.signal); }
    catch (error) { can_fallback(error); output.warning(`HQ metadata unavailable: ${String(error)}`); }
    if (tracks) {
      output.progress(`HQ metadata lookup finished (${tracks.width}x${tracks.height})`);
      try {
        output.progress("HQ mux started");
        await download_and_mux_av(tracks.video_url, tracks.audio_url, destination, options.signal, options.on_rate_limit, options.mux_download);
        output.progress("HQ mux finished");
      } catch (error) { can_fallback(error); output.warning(`HQ mux failed: ${String(error)}`); await fallback(); return; }
      await saved_mux({ ...original, media_urls: [tracks.video_url] });
      return;
    }
  }

  const audio = (options.resolve_captured_audio ?? true) ? await resolve_audio_url(tab, capture, before) : null;
  const base = strip_byte_range(selected);
  let videoBase: string | undefined;
  let audioBase: string | undefined;
  const deadline = performance.now() + 15_000;
  do {
    check_abort(options.signal);
    await capture.drain();
    videoBase = capture.video_bases(before).find((url) => strip_byte_range(url) === base);
    audioBase = capture.audio_bases(before)[0];
    if (!videoBase || (capture.is_complete(videoBase) && (!audioBase || capture.is_complete(audioBase)))) break;
    await delay(300, options.signal);
  } while (performance.now() < deadline);
  if (videoBase && capture.is_complete(videoBase) && audioBase && capture.is_complete(audioBase)) {
    const videoBytes = capture.assemble(videoBase); const audioBytes = capture.assemble(audioBase);
    if (videoBytes && audioBytes) {
      try { output.progress("captured segment mux started"); await mux_av(videoBytes, audioBytes, destination, options.signal, options.mux_download?.execute); }
      catch (error) { can_fallback(error); output.warning(`captured mux failed: ${String(error)}`); await fallback(); return; }
      await saved_mux(original); return;
    }
  }
  if (videoBase && !audioBase && capture.is_complete(videoBase)) {
    const bytes = capture.assemble(videoBase);
    if (bytes) { await save_post(db, original, { ...options, captured_bodies: new Map([[selected, bytes]]), skip_existing_files: false }); return; }
  }
  if (audio) {
    const candidate = ranked_video_urls(capture.video_bases(before).filter((url) => capture.is_complete(url)))[0] ?? selected;
    try { output.progress("CDN mux started"); await download_and_mux_av(candidate, audio, destination, options.signal, options.on_rate_limit, options.mux_download); }
    catch (error) { can_fallback(error); output.warning(`CDN mux failed: ${String(error)}`); await fallback(); return; }
    await saved_mux(original); return;
  }
  await fallback();
}
