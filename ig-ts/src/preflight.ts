import { is_system_error } from "./system_error.ts";
import { default_chromium_binary } from "shadowdriver";
import { command_output as run_output } from "./subprocess.ts";

export interface PreflightOptions {
  readonly browser?: boolean;
  readonly video?: boolean;
  readonly thumbnails?: boolean;
}

async function command_output(binary: string, args: readonly string[]): Promise<string> {
  let result: Awaited<ReturnType<typeof run_output>>;
  try { result = await run_output(binary, args); }
  catch (error) {
    if (is_system_error(error, "ENOENT")) throw new Error(`${binary} is required but was not found`);
    throw error;
  }
  const output = new TextDecoder().decode(result.stdout).trim();
  if (!result.success) {
    const error = new TextDecoder().decode(result.stderr).trim();
    throw new Error(`${binary} exited ${result.code}${error ? `: ${error}` : ""}`);
  }
  return output;
}

async function check_chromium(): Promise<string> {
  const binary = await default_chromium_binary();
  const version = await command_output(binary, ["--version"]);
  return `Chromium: ${binary} (${version})`;
}

async function check_ffmpeg(thumbnails: boolean): Promise<string[]> {
  const version_output = await command_output("ffmpeg", ["-version"]);
  const version_match = /\bffmpeg version (\d+)(?:\.|\b)/i.exec(version_output);
  const major = Number(version_match?.[1]);
  if (!Number.isInteger(major)) throw new Error("ffmpeg version could not be determined; version 9 or newer is required");
  if (major < 9) throw new Error(`ffmpeg ${major} found; version 9 or newer is required`);
  const checked = [`ffmpeg: ${version_match?.[0]}`];
  if (!thumbnails) return checked;

  const encoders = await command_output("ffmpeg", ["-hide_banner", "-encoders"]);
  if (/\blibwebp\b/.test(encoders)) return checked;
  if (!/\bmjpeg\b/.test(encoders)) throw new Error("ffmpeg has neither libwebp nor mjpeg encoders; thumbnails cannot be generated");
  if (process.platform === "darwin") {
    try {
      const formats = await command_output("sips", ["--formats"]);
      if (formats.split("\n").some((line) => /webp/i.test(line) && line.includes("Writable"))) {
        checked.push("thumbnail WebP conversion: sips");
        return checked;
      }
    } catch (error) {
      if (!(is_system_error(error, "ENOENT"))) throw error;
    }
  }
  await command_output("cwebp", ["-version"]);
  checked.push("thumbnail WebP conversion: cwebp");
  return checked;
}

export async function preflight_binaries(options: PreflightOptions = {}): Promise<string[]> {
  const checks: Promise<string[]>[] = [];
  if (options.browser) checks.push(check_chromium().then((value) => [value]));
  if (options.video || options.thumbnails) checks.push(check_ffmpeg(options.thumbnails ?? false));
  const results = await Promise.allSettled(checks);
  const failures = results.filter((result): result is PromiseRejectedResult => result.status === "rejected");
  if (failures.length > 0) throw new Error(`preflight failed:\n  ${failures.map(({ reason }) => reason instanceof Error ? reason.message : String(reason)).join("\n  ")}`);
  return results.flatMap((result) => result.status === "fulfilled" ? result.value : []);
}
