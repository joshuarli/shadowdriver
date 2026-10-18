import type { DatabaseSync } from "node:sqlite";
import { now, object, array, text } from "./types.ts";
import { transaction } from "./db.ts";
import { profile_id, request_json } from "./web_api.ts";
import type { Cookies } from "./web_api.ts";
import { WebApiError } from "./errors.ts";

export interface Followee {
  readonly username: string;
  readonly user_id: string;
  readonly full_name: string;
  readonly is_private: boolean;
  readonly profile_pic_url: string;
}

export interface FollowingSyncResult {
  readonly username: string;
  readonly saved: number;
  readonly new: number;
  readonly stale: number;
}

export function stored_following_usernames(db: DatabaseSync, username: string): string[] {
  return db.prepare("SELECT followee_username FROM profile_following WHERE username=? AND current=1 ORDER BY seq,followee_username").all(username).map((row) => String(row.followee_username));
}

export async function fetch_following(username: string, cookies: Cookies, signal?: AbortSignal): Promise<Followee[]> {
  const id = await profile_id(username, cookies, signal);
  if (!/^\d+$/.test(id)) throw new WebApiError("profile ID is not numeric");
  const followees = new Map<string, Followee>();
  const cursors = new Set<string>();
  let cursor: string | null = null;
  while (true) {
    const query = new URLSearchParams({ count: "200" });
    if (cursor) query.set("max_id", cursor);
    const url = `https://www.instagram.com/api/v1/friendships/${id}/following/?${query}`;
    const data = await request_json(url, cookies, `https://www.instagram.com/${username}/`, "following list", signal);
    if (!Array.isArray(data.users)) throw new WebApiError("following response did not include users");
    for (const raw of array(data.users)) {
      const user = object(raw);
      const name = text(user.username);
      if (!name || followees.has(name)) continue;
      followees.set(name, {
        username: name, user_id: String(user.pk ?? user.id ?? ""), full_name: text(user.full_name) ?? "",
        is_private: Boolean(user.is_private), profile_pic_url: text(user.profile_pic_url) ?? "",
      });
    }
    if (!data.has_more) return [...followees.values()];
    const next = data.next_max_id ? String(data.next_max_id) : null;
    if (!next) throw new WebApiError("following response had has_more without next_max_id", 0, null, url);
    if (cursors.has(next)) throw new WebApiError("following response repeated its pagination cursor", 0, null, url);
    cursors.add(next);
    cursor = next;
  }
}

/** A complete fetch replaces current membership in one transaction; a partial API failure cannot stale the saved list. */
export function save_following(db: DatabaseSync, username: string, followees: readonly Followee[]): FollowingSyncResult {
  return transaction(db, () => {
    const existing = new Set(db.prepare("SELECT followee_username FROM profile_following WHERE username=?").all(username).map((row) => String(row.followee_username)));
    db.prepare("UPDATE profile_following SET current=0 WHERE username=?").run(username);
    const insert = db.prepare(`INSERT INTO profile_following(username,followee_username,followee_id,full_name,is_private,profile_pic_url,first_seen_at,last_seen_at,seq,current) VALUES (?,?,?,?,?,?,?,?,?,1)
      ON CONFLICT(username,followee_username) DO UPDATE SET followee_id=excluded.followee_id,
      full_name=excluded.full_name,is_private=excluded.is_private,profile_pic_url=excluded.profile_pic_url,
      last_seen_at=excluded.last_seen_at,seq=excluded.seq,current=1`);
    const timestamp = now();
    followees.forEach((user, seq) => insert.run(username, user.username, user.user_id, user.full_name, Number(user.is_private), user.profile_pic_url, timestamp, timestamp, seq));
    const stale = Number(db.prepare("SELECT COUNT(*) AS count FROM profile_following WHERE username=? AND current=0").get(username)?.count ?? 0);
    return { username, saved: followees.length, new: followees.filter((user) => !existing.has(user.username)).length, stale };
  });
}
