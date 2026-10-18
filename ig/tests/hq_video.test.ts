import { parse_hq_video_tracks, shortcode_to_media_id } from "../src/hq_video.ts";
import { HqVideoFetchError } from "../src/errors.ts";

function assert(value: unknown, message = "assertion failed"): asserts value {
  if (!value) throw new Error(message);
}

Deno.test("DASH parser selects the highest resolution video and highest bitrate audio", () => {
  const manifest = `<MPD><Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <Representation width="640" height="360" bandwidth="400000"><BaseURL>https://cdn/video-low.mp4</BaseURL></Representation>
      <Representation width="1920" height="1080" bandwidth="1500000"><BaseURL>https://cdn/video-high.mp4</BaseURL></Representation>
    </AdaptationSet>
    <AdaptationSet contentType="audio" mimeType="audio/mp4">
      <Representation bandwidth="64000"><BaseURL>https://cdn/audio-low.mp4</BaseURL></Representation>
      <Representation bandwidth="128000"><BaseURL>https://cdn/audio-high.mp4</BaseURL></Representation>
    </AdaptationSet>
  </Period></MPD>`;
  const tracks = parse_hq_video_tracks(manifest);
  assert(tracks?.video_url === "https://cdn/video-high.mp4" && tracks.width === 1920 && tracks.height === 1080);
  assert(tracks.audio_url === "https://cdn/audio-high.mp4" && tracks.audio_bitrate === 128000);
  assert(parse_hq_video_tracks(manifest.replace("<MPD>", "<!DOCTYPE MPD [<!ENTITY x SYSTEM 'file:///etc/passwd'>]><MPD>")) === null);
});

Deno.test("shortcode media ID decoding rejects values outside the URL-safe alphabet", () => {
  assert(shortcode_to_media_id("POST1") === "255403253");
  let rejected = false;
  try { shortcode_to_media_id("bad!"); }
  catch (error) { rejected = error instanceof HqVideoFetchError; }
  assert(rejected);
});
