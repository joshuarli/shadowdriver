# Video downloads

`video_save.py` owns the persistence order for video posts. It first attempts authenticated high-quality DASH metadata from the web v1 media-info endpoint. If those tracks are unavailable for a non-rate-limit reason, it continues with the standard save path and logs a warning. An HTTP 429 remains a rate-limit error.

For standard saves, complete captured browser segments are preferred. Separate captured or CDN video and audio tracks are muxed with ffmpeg when both are available; a complete captured video track can be saved alone. If capture is incomplete and there is no audio track to mux, the downloader uses the selected full-file CDN MP4. It never saves a DASH byte-range segment as the final file.

The browser adapter reads completed response bodies through Shadowdriver and parses Content-Range into segment offsets and total size. It permits four concurrent body reads, at most 64 MiB per response, and 256 pending response records; each post retains at most 256 MiB of captured segment bytes. Saturated or unavailable capture falls back to track resolution or CDN download. Capture is complete only when ranges cover the entire track and overlapping bytes agree. Closing the tab cancels and joins its body-read tasks.

Keep the HQ, capture, mux, and CDN fallback ordering stable unless intentionally changing saved video behavior. The generated archive renders MP4 files with `<video>` elements; serving an MP4 through `<img>` produces a blank display.
