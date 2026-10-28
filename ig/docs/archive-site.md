# Static archive site

`uv run ig build` reads the database and inferred media files and writes the static archive under `site/`. Use `--media-dir DIR` when the downloaded media is stored elsewhere.

Build rejects malformed database identifiers before creating output. Media and generated-page paths must remain under their selected roots; escaping symlink targets are rejected.

The output includes `index.html`, one archive page per normal or saved collection, per-post pages under `p/`, profile JSON under `data/`, copied media under `images/`, thumbnails, and the assets from `web/assets/`. Saved collections use archive keys such as `alice-saved`.

`make site` builds the archive, compiles the vendored darkhttpd server if needed, and serves `site/` on `127.0.0.1:8080`. Set `PORT` to change the port. The server disables directory listings.
