import { parse_args } from "../src/cli.ts";
import { best_audio_url, downloadable_video_urls, image_quality_score, is_ig_image_url, ranked_video_urls, strip_byte_range, validate_media_urls, video_quality_hint } from "../src/media_selection.ts";
import { extract_shortid, FAST, profile_arg } from "../src/types.ts";
import { SegmentCapture } from "../src/segment_capture.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

function video_url(tag: string, bitrate = 1000): string {
  const metadata = btoa(JSON.stringify({ vencode_tag: tag, duration_s: 30, bitrate }));
  return `https://cdninstagram.com/video.mp4?efg=${metadata.replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}`;
}

Deno.test("CLI parser accepts every command and rejects invalid flags, jobs, targets, and scope arguments", () => {
  const commands = ["login", "kill", "doctor", "fingerprint", "scan", "get", "get-post", "get-following", "follow", "update", "info", "import-db", "remove", "build"];
  for (const command of commands) {
    const args = command === "get-post" ? [command, "POST1"]
      : command === "import-db" ? [command, "input.db"]
      : command === "remove" ? [command, "alice"]
      : command === "follow" ? [command, "@alice"]
      : [command];
    assert(parse_args(args)?.command === command);
  }
  assert(parse_args([]) === null && parse_args(["--help"]) === null);
  assert(parse_args(["--extension", "a", "--extension=b", "-v", "get", "-j", "2", "--saved", "@alice"])?.jobs === 2);
  let invalid_profile = false;
  try { profile_arg("../alice"); } catch { invalid_profile = true; }
  assert(invalid_profile);
  let long_profile = false;
  try { profile_arg(`@${"a".repeat(31)}`); } catch { long_profile = true; }
  assert(long_profile, "accepted username beyond Instagram's 30 character limit");
  for (const args of [["unknown"], ["get", "--bogus"], ["get", "-j", "0"], ["get", "--pace", "slow"], ["follow"], ["get-following", "--dump", "--refresh"], ["get", "@.."], ["get", "alice"]]) {
    let rejected = false;
    try { parse_args(args); } catch { rejected = true; }
    assert(rejected, `accepted invalid arguments: ${args.join(" ")}`);
  }
  for (const target of ["@alice", "https://www.instagram.com/alice/"]) {
    let rejected = false;
    try { parse_args(["get-post", target]); } catch { rejected = true; }
    assert(rejected, `accepted a profile as a post target: ${target}`);
  }
  for (const target of ["alice", "https://www.instagram.com/alice/", "https://www.instagram.com/p/POST1/"]) {
    let rejected = false;
    try { parse_args(["get-following", target]); } catch { rejected = true; }
    assert(rejected, `accepted an invalid get-following target: ${target}`);
  }
});

Deno.test("shortcode parsing extracts post and reel paths from any host and rejects profile paths", () => {
  assert(extract_shortid("POST1") === "POST1");
  assert(extract_shortid("https://www.instagram.com/p/POST1/?x=1") === "POST1");
  assert(extract_shortid("https://instagram.com/reel/POST1/") === "POST1");
  assert(extract_shortid("https://example.com/p/POST1/") === "POST1");
  for (const value of ["bad!", "@alice", "https://www.instagram.com/alice/"]) {
    let rejected = false;
    try { extract_shortid(value); } catch { rejected = true; }
    assert(rejected);
  }
});

Deno.test("fast pace keeps every active delay valid", () => {
  assert(FAST.inter_post[0] <= FAST.inter_post[1]);
  assert(FAST.modal_think[0] <= FAST.modal_think[1]);
  assert(FAST.slide_render >= 0);
});

Deno.test("media selection prefers high quality image and video candidates and rejects weak URLs", () => {
  assert(strip_byte_range("https://cdn/video.mp4?bytestart=0&byteend=5&x=y").includes("x=y"));
  assert(!strip_byte_range("https://cdn/video.mp4?bytestart=0&byteend=5").includes("bytestart"));
  const low = "https://scontent.cdninstagram.com/t51.2885-15/low.jpg?stp= p320x320".replace(" ", "");
  const high = "https://scontent.cdninstagram.com/t51.2885-15/high.jpg?stp= p1080x1080".replace(" ", "");
  assert(image_quality_score(high) > image_quality_score(low));
  const low_video = video_url("clips.720p", 1000);
  const high_video = video_url("clips.1080p", 900);
  assert(video_quality_hint(high_video) > video_quality_hint(low_video));
  assert(ranked_video_urls([low_video, high_video])[0] === high_video);
  let low_quality_rejected = false;
  try { validate_media_urls({ shortid: "POST1", username: null, caption: null, post_type: "image", media_urls: [low] }); }
  catch { low_quality_rejected = true; }
  assert(low_quality_rejected);
  let multiple_video_rejected = false;
  try { validate_media_urls({ shortid: "POST1", username: null, caption: null, post_type: "video", media_urls: [low_video, high_video] }); }
  catch { multiple_video_rejected = true; }
  assert(multiple_video_rejected);
});

Deno.test("media ranking keeps image quality, codec, duration, and audio bitrate rules", () => {
  const vp9 = video_url("clips.vp9.720p", 800);
  const h264 = video_url("clips.h264.720p", 1500);
  const higher_resolution = video_url("clips.vp9.1080p", 900);
  const audio_url = (duration_s: number, bitrate: number) => `https://cdninstagram.com/audio.mp4?efg=${btoa(JSON.stringify({ vencode_tag: "audio", duration_s, bitrate })).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "")}`;
  const audio_short = audio_url(10, 256000);
  const audio_high_bitrate = audio_url(30, 128000);
  const audio_high_duration = audio_url(60, 128000);
  assert(downloadable_video_urls([`${vp9}&bytestart=0&byteend=10`, vp9, "http://cdn/video.mp4", "https://cdn/video.jpg"]).length === 2);
  assert(ranked_video_urls([h264, vp9])[0] === vp9, "codec ranking lost to higher H.264 bitrate");
  assert(ranked_video_urls([h264, higher_resolution])[0] === higher_resolution, "resolution ranking lost to bitrate or codec");
  assert(ranked_video_urls([video_url("audio.720p"), vp9])[0] === vp9, "audio track ranked as video");
  assert(best_audio_url([audio_short, audio_high_bitrate, audio_high_duration]) === audio_high_duration);

  const constrained = "https://scontent.cdninstagram.com/t51.2885-15/abc.jpg?stp=dst-jpg_e35_s320x320";
  const unconstrained = "https://scontent.cdninstagram.com/t51.2885-15/abc.jpg?stp=dst-jpg";
  const jpegr = "https://scontent.cdninstagram.com/t51.2885-15/abc.jpg?stp=dst-jpegr";
  const cp_prefixed = "https://scontent.cdninstagram.com/t51.2885-15/abc.jpg?stp=cp0_dst-jpg";
  assert(is_ig_image_url(constrained) && image_quality_score(constrained) > 0);
  for (const value of [unconstrained, jpegr, cp_prefixed]) {
    assert(is_ig_image_url(value));
    validate_media_urls({ shortid: "POST1", username: null, caption: null, post_type: "image", media_urls: [value] });
  }
  for (const value of [
    "https://scontent.cdninstagram.com/avatar.jpg",
    "https://example.com/t51.2885-15/abc.jpg?stp=dst-jpg",
  ]) assert(!is_ig_image_url(value));
  const high = "https://scontent.cdninstagram.com/t51.2885-15/abc.jpg?stp=dst-jpg_e35_s1080x1080";
  assert(image_quality_score(high) > image_quality_score(constrained));
});

Deno.test("captured media ranges assemble only complete, consistent tracks", () => {
  const url = video_url("clips.c2-C3.dash_baseline_720p");
  const capture = new SegmentCapture();
  capture.add(url, 3, new TextEncoder().encode("def"), 6);
  capture.add(url, 0, new TextEncoder().encode("abc"), 6);
  assert(capture.is_complete(url));
  assert(new TextDecoder().decode(capture.assemble(url) ?? new Uint8Array()) === "abcdef");

  const overlap = new SegmentCapture();
  overlap.add(url, 0, new TextEncoder().encode("abcd"), 6);
  overlap.add(url, 2, new TextEncoder().encode("cdef"), 6);
  assert(overlap.is_complete(url));
  assert(new TextDecoder().decode(overlap.assemble(url) ?? new Uint8Array()) === "abcdef");

  const conflict = new SegmentCapture();
  conflict.add(url, 0, new TextEncoder().encode("abcd"), 6);
  conflict.add(url, 2, new TextEncoder().encode("XXef"), 6);
  assert(!conflict.is_complete(url) && conflict.assemble(url) === null);

  const gap = new SegmentCapture();
  gap.add(url, 0, new TextEncoder().encode("abc"), 7);
  gap.add(url, 4, new TextEncoder().encode("efg"), 7);
  assert(!gap.is_complete(url) && gap.assemble(url) === null);
  gap.add(url, 3, new TextEncoder().encode("d"), 8);
  assert(gap.assemble(url) === null);
});

Deno.test("captured tracks that exceed the memory limit remain ineligible", () => {
  const url = video_url("clips.c2-C3.dash_baseline_720p");
  const capture = new SegmentCapture();
  const body = new Uint8Array(1024 * 1024);
  for (let index = 0; index < 257; index++) capture.add(url, index * body.length, body, 257 * body.length);
  assert(!capture.is_complete(url) && capture.assemble(url) === null);
});
