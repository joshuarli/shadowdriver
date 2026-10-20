import { kill } from "shadowdriver";
import type { DatabaseSync } from "node:sqlite";
import { HELP, parse_args } from "./cli.ts";
import type { CliOptions } from "./cli.ts";
import { profile_dir, with_browser } from "./browser.ts";
import { collection_scopes, init_db } from "./db.ts";
import { info, remove_profile } from "./database_commands.ts";
import { doctor, fingerprint, login } from "./diagnostics.ts";
import { check_abort, delay, InstagramHttpError, RateLimitError } from "./errors.ts";
import { fetch_following, save_following, stored_following_usernames } from "./following.ts";
import { import_db } from "./import_db.ts";
import { scrape_post_in_tab } from "./post.ts";
import { DEFAULT_SAVED_PROFILE, download_scanned_profiles, incomplete_scopes, scan_profiles } from "./profile_scan.ts";
import { build } from "./site_builder.ts";
import { preflight_binaries } from "./preflight.ts";
import { extract_shortid, profile_arg } from "./types.ts";
import type { ProfileScope } from "./types.ts";
import { instagram_cookie_values } from "./web_api.ts";
import { update_profiles_and_download } from "./update.ts";

function target_scopes(config: Pick<CliOptions, "saved" | "targets">): ProfileScope[] {
  return config.targets.map((target) => ({ username: profile_arg(target), saved: config.saved ? "saved" : "profile" }));
}

export function scan_scopes(db: DatabaseSync, config: Pick<CliOptions, "saved" | "targets">, rescan = false): ProfileScope[] {
  let scopes = target_scopes(config);
  if (scopes.length === 0) {
    scopes = config.saved && !rescan ? [{ username: DEFAULT_SAVED_PROFILE, saved: "saved" }]
      : collection_scopes(db).filter((scope) => scope.saved === (config.saved ? "saved" : "profile"));
  }
  return scopes;
}

async function scan_command(db: DatabaseSync, config: CliOptions, signal: AbortSignal, rescan = false): Promise<void> {
  const scopes = scan_scopes(db, config, rescan);
  if (scopes.length === 0) { console.log("no profiles scanned yet — nothing to rescan"); return; }
  await scan_profiles(db, scopes, config, { full: config.full, signal });
}

async function get_command(db: DatabaseSync, config: CliOptions, signal: AbortSignal): Promise<void> {
  const scopes = config.targets.length > 0 ? target_scopes(config) : incomplete_scopes(db, config.media_dir, config.saved);
  if (scopes.length === 0) { console.log("all posts are complete — nothing to download"); return; }
  await download_scanned_profiles(db, scopes, config, { jobs: config.jobs, media_dir: config.media_dir, signal });
}

async function following_command(db: DatabaseSync, config: CliOptions, signal: AbortSignal): Promise<void> {
  let usernames = config.targets.map(profile_arg);
  if (usernames.length === 0 && config.refresh) usernames = collection_scopes(db).filter((scope) => scope.saved === "profile").map((scope) => scope.username);
  const pending: string[] = [];
  for (const username of usernames) {
    const stored = stored_following_usernames(db, username);
    if (config.dump || (!config.refresh && stored.length > 0)) stored.forEach((name) => console.log(name));
    else pending.push(username);
  }
  if (pending.length === 0) return;
  await with_browser(config, async (_browser, tab) => {
    const cookies = await instagram_cookie_values(tab);
    for (const username of pending) {
      check_abort(signal);
      let followees;
      try { followees = await fetch_following(username, cookies, signal); }
      catch (error) {
        if (!(error instanceof InstagramHttpError) || error.status !== 429) throw error;
        const seconds = error.backoff_seconds();
        console.error(`HTTP 429 for @${username}; backing off for ${(seconds / 60).toFixed(1)} minutes`);
        await delay(seconds * 1000, signal);
        followees = await fetch_following(username, cookies, signal);
      }
      const result = save_following(db, username, followees);
      console.error(`@${username}: saved ${result.saved} following (${result.new} new, ${result.stale} stale)`);
    }
  }, signal);
}

async function follow_command(config: CliOptions, signal: AbortSignal): Promise<void> {
  await with_browser(config, async (_browser, tab) => {
    for (const username of config.targets.map(profile_arg)) {
      check_abort(signal);
      console.log(`follow: @${username}`);
      await tab.activate();
      await tab.navigate(`https://www.instagram.com/${username}/`);
      await tab.ready(20);
      await delay(2000, signal);
      const result = await tab.evaluate(`(() => {
        for (const element of document.querySelectorAll('button,div[role="button"],a[role="button"]')) {
          const text=(element.textContent || '').trim();
          if (text === 'Follow' || text === 'Follow back') { element.click(); return 'followed'; }
          if (text === 'Following' || text === 'Requested') return 'already_following';
        }
        return 'not_found';
      })()`);
      console.log(`  -> ${result === "followed" ? "now following" : result === "already_following" ? "already following" : "follow button not found for"} @${username}`);
    }
  }, signal);
}

export interface CommandEffects {
  readonly scan: typeof scan_command;
  readonly get: typeof get_command;
  readonly get_post: (db: DatabaseSync, config: CliOptions, signal: AbortSignal) => Promise<void>;
  readonly build: (db: DatabaseSync, config: CliOptions, signal: AbortSignal) => Promise<void>;
}

export async function dispatch_follow_command(config: CliOptions, signal: AbortSignal, execute: typeof follow_command = follow_command): Promise<void> {
  await execute(config, signal);
}

export async function dispatch_database_command(db: DatabaseSync, config: CliOptions, signal: AbortSignal, effects?: CommandEffects): Promise<void> {
  const commands: CommandEffects = effects ?? {
    scan: scan_command,
    get: get_command,
    get_post: async (database, options, abort) => await with_browser(options, async (_browser, tab) => {
      await scrape_post_in_tab(tab, database, extract_shortid(options.targets[0] ?? ""), { media_dir: options.media_dir, signal: abort });
    }, abort),
    build: async (database, options, abort) => await build(database, { media_dir: options.media_dir, signal: abort }),
  };
  if (config.command === "build") await commands.build(db, config, signal);
  else if (config.command === "scan") await commands.scan(db, config, signal);
  else if (config.command === "get") await commands.get(db, config, signal);
  else if (config.command === "get-post") await commands.get_post(db, config, signal);
}

export async function main(args: readonly string[] = Deno.args, signal = new AbortController().signal): Promise<void> {
  const config = parse_args(args);
  if (config === null) { console.log(HELP); return; }
  check_abort(signal);
  const browser_commands = ["login", "fingerprint", "scan", "get", "get-post", "get-following", "follow", "update"];
  const video_commands = ["get", "get-post", "update"];
  if (browser_commands.includes(config.command) || video_commands.includes(config.command) || config.command === "build") {
    await preflight_binaries({
      browser: browser_commands.includes(config.command),
      video: video_commands.includes(config.command),
      thumbnails: config.command === "build",
    });
  }
  if (config.command === "login") { await login(config, signal); return; }
  if (config.command === "kill") { await kill(profile_dir()); console.log(`browser stopped (${profile_dir()})`); return; }
  if (config.command === "doctor") { await doctor(); return; }
  if (config.command === "preflight") {
    const checked = await preflight_binaries({ browser: true, video: true, thumbnails: true });
    checked.forEach((binary) => console.log(binary));
    return;
  }
  if (config.command === "fingerprint") { await fingerprint(config, signal); return; }
  if (config.command === "follow") { await dispatch_follow_command(config, signal); return; }
  if (config.command === "import-db") { console.log(JSON.stringify(import_db(config.targets[0] ?? ""), null, 2)); return; }
  const db = init_db();
  try {
    if (config.command === "info") info(db, config.media_dir, config.images, config.usernames);
    else if (config.command === "remove") await remove_profile(db, { username: (config.targets[0] ?? "").replace(/^@/, ""), saved: config.saved ? "saved" : "profile" }, config.media_dir, config.dry_run);
    else if (["build", "scan", "get", "get-post", "follow"].includes(config.command)) await dispatch_database_command(db, config, signal);
    else if (config.command === "get-following") await following_command(db, config, signal);
    else if (config.command === "update") {
      await update_profiles_and_download(
        (saved) => scan_command(db, { ...config, saved }, signal, true),
        () => get_command(db, { ...config, saved: false }, signal),
        signal,
      );
    }
  } finally { db.close(); }
}

export function cli_error_message(error: unknown): string {
  if (error instanceof RateLimitError) {
    const target = error.shortid ? `fetching ${error.shortid}` : "by Instagram";
    return `rate-limited ${target} (retry after ${(error.backoff_seconds() / 60).toFixed(1)} minutes)`;
  }
  return error instanceof Error ? error.message : String(error);
}

export async function run_cli(operation: () => Promise<void>, signal: AbortSignal, report: (message: string) => void = console.error): Promise<number> {
  try { await operation(); return 0; }
  catch (error) {
    if (!signal.aborted) report(cli_error_message(error));
    return signal.aborted ? 130 : 1;
  }
}

if (import.meta.main) {
  const controller = new AbortController();
  const interrupt = () => controller.abort(new Error("interrupted"));
  Deno.addSignalListener("SIGINT", interrupt);
  Deno.addSignalListener("SIGTERM", interrupt);
  try { Deno.exitCode = await run_cli(() => main(Deno.args, controller.signal), controller.signal); }
  finally { Deno.removeSignalListener("SIGINT", interrupt); Deno.removeSignalListener("SIGTERM", interrupt); }
}
