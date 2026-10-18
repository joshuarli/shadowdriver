import { SHADOWDRIVER_VERSION } from "./src/version.ts";

export * from "./src/types.ts";
export {
  Browser,
  BrowserSessionContext,
  DEFAULT_USER_AGENT,
  Tab,
  browser_log_tail,
  browser_session,
  chromium_startup_environment,
  default_chromium_binary,
  default_profile_dir,
  ensure_browser,
  ensure_ublock_origin,
  fetch_bytes,
  human_click,
  human_scroll,
  kill,
  launch_browser_window,
  navigate,
  profile_process_commands,
  sleep,
  think,
  wait_browser_window_exit,
} from "./src/browser.ts";
export type { BrowserConnectOptions } from "./src/browser.ts";
export { Pool } from "./src/pool.ts";
export { sha256Hex, sha256HexSync } from "./src/hash.ts";

export const __version__ = SHADOWDRIVER_VERSION;
