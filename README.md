# Hearthsound yt-dlp acquisition plugin

A [Hearthsound](https://github.com/hearthsound) acquisition plugin that
downloads tracks with [yt-dlp](https://github.com/yt-dlp/yt-dlp). The server
hands the plugin a wanted track, the plugin asks yt-dlp for search results,
offers one candidate per result with its best audio-only format, and downloads
the candidate the server picked. The imported file is reported under the
staging root, so the server handles it like the output of any other
downloading provider.

The plugin runs yt-dlp through the host's `host-process` import. It never sees
a path to the tool and requests no HTTP permission: all network access happens
inside yt-dlp, with the arguments the plugin builds.

The plugin provides only the `track` granularity. Album acquisition stays with
providers that can fetch a whole album from one source.

## Requirements

- Rust 1.99 or newer, with the `wasm32-wasip2` target. The included
  `rust-toolchain.toml` pins both; `rustup toolchain install` fetches them.
- yt-dlp installed on the machine that runs the server.

An administrator must set `tools.yt-dlp.path` to the absolute path of the
yt-dlp executable. The plugin's manifest declares `yt-dlp` as a process tool,
and the host starts only that name through the configured path; while the
setting is empty every spawn fails as `not-configured` and the acquisition log
names the setting. The container image's `runtime-ytdlp` variant installs
yt-dlp and Deno and points the setting at them, so the variant needs no extra
configuration.

yt-dlp needs a JavaScript runtime for YouTube. It looks for Deno on `PATH`;
the plugin passes `PATH` and `HOME` to the process, which is what yt-dlp needs
to find Deno and ffmpeg and to keep its cache. Every other server environment
variable is cleared.

## Build

```console
cargo build --release --locked --target wasm32-wasip2
```

The component lands at
`target/wasm32-wasip2/release/hearthsound_plugin_ytdlp.wasm`.

## Check and pack

Install the plugin CLI from the SDK repository:

```console
cargo install --locked --git https://github.com/hearthsound/plugin-sdk --tag v0.6.0 hearthsound-plugin-cli
```

Then validate the manifest and the component:

```console
hsplugin check
```

It prints `ok: app.hearthsound.ytdlp 0.4.1 (provides acquisition)` on success.

Finally, build the archive you install on a server:

```console
hsplugin pack --out-dir dist
```

`dist/app.hearthsound.ytdlp-0.4.1.hsplugin` contains the manifest and the
component.

## Tests

The argument vectors, the search output parsing, the candidate token, the
progress and path parsing and the exit handling run on the host target, so
their unit tests need no WebAssembly toolchain, no yt-dlp and no network:

```console
cargo test
```

## Configuration

| Instance setting | Default | Meaning |
|---|---|---|
| `searchCount` | `5` | How many search results one query asks yt-dlp for, 1 to 10. |
| `searchPrefix` | `ytsearch` | The yt-dlp search prefix: `ytsearch` for YouTube, `scsearch` for SoundCloud. |
| `downloadTimeoutSecs` | `900` | How long one download may run before the host kills yt-dlp, 60 to 3600. |
| `playerClients` | `ios_producer` | Comma-separated YouTube player clients yt-dlp asks first (`youtube:player_client=...`) for queries without preferred formats: fast-start and prewarm searches. Empty leaves the choice to yt-dlp. The default gets audio without waiting out pre-roll ads. |
| `qualityPlayerClients` | empty | Comma-separated YouTube player clients yt-dlp extracts with for quality (background) searches, which send preferred formats. Empty, the default, uses yt-dlp's own clients: they offer Opus audio that the server rates above the AAC `ios_producer` offers, so lossless-preferred and compact profiles can use YouTube copies. |

The instance requests no host-side rate limit: a search is one process and a
download is one process, and the server already bounds how many acquisitions
run at once.

## Notes

- A search runs
  `yt-dlp --ignore-config --no-warnings --no-playlist --skip-download --no-simulate --write-info-json -f bestaudio/best -S abr --extractor-args youtube:player_client=<clients> --print <template>`
  where `<clients>` is `playerClients` for a query with no preferred
  formats (fast starts and prewarms) and `qualityPlayerClients` for a query
  with preferred formats (quality searches); when the chosen list is empty
  the `--extractor-args` pair is left out and yt-dlp picks its own clients.
  With Hearthsound 0.3.1 every search sends preferred formats, so fast starts
  use `qualityPlayerClients` until the server is 0.3.2.
  with `<prefix><count>:<artist> <title>` as the search text, where `<artist>`
  is the track's primary artist. The template projects the fields a candidate
  needs into one compact JSON object per result: `id`, `title`,
  `webpage_url`, `extractor`, `channel`, `channel_id`, `uploader`,
  `uploader_id`, `duration`, and the selected format's `format_id`, `ext`,
  `vcodec`, `acodec`, `abr`, `asr`, `filesize` and `filesize_approx`. A result
  line is a few hundred bytes rather than a full metadata dump, so the plugin
  parses it as it arrives and never stores the raw output.
- yt-dlp selects the format: `-f bestaudio/best` asks for an audio-only
  format, `-S abr` sorts by average bitrate, and the fallback keeps a result
  usable when a site offers only muxed formats. The plugin skips a result
  whose selected format is not audio-only or that has no page URL.
- A candidate's file name is the video title plus the format's extension. When
  the title neither names the channel nor already reads `Artist - Title` (with a
  hyphen, en dash, em dash or vertical bar between spaces), the uploader is
  prefixed as `<uploader> - <title>`, and a YouTube `Artist - Topic` channel
  always contributes its artist, so the server derives an artist and a title
  from the name.
  The name has path separators and control characters replaced, whitespace
  collapsed and its stem capped at 120 characters. The candidate's `path` is
  empty, which is what makes the server read the name; the page URL and the
  video id travel only in the token. The download's output path is the file
  yt-dlp wrote, not this name.
- The file's `format` comes from the format's audio codec: `opus` stays
  `opus`, an `mp4a` codec becomes `aac`, and `vorbis` and `mp3` keep their
  names. A codec the server does not name leaves the field empty. The bitrate
  is yt-dlp's average in kbps, rounded; the sample rate is its audio sample
  rate; the size is the exact or estimated file size yt-dlp reports.
- A candidate's source key is `<extractor>:<channel id>`, falling back to the
  uploader id and then to the extractor alone, so every result from one
  channel shares a key.
- A candidate token is URL-safe base64 without padding over a small JSON
  object holding the page URL, the format id, the container extension, the
  video id and the player clients the search extracted with. The token carries
  everything a download needs, so a download extracts the page with the same
  clients as the search that chose its format, and it survives the server
  recycling a plugin instance; there is no server-side state a token points
  at. A token written by 0.4.0 without the clients decodes with `ios_producer`.
- The search writes each result's video details (its info JSON) into the
  staging directory, and the token names that file. A download loads it
  instead of extracting the page again, so it starts within about a second.
  When the info JSON is not available it extracts the page with the token's
  player clients. A first attempt that fails before writing anything restarts
  once from the page with yt-dlp's own player clients and
  `-f <format id>/bestaudio/best`.
- A download runs
  `yt-dlp --ignore-config --no-playlist --no-part -f <format id> -x --audio-format best --embed-metadata --newline --no-quiet --progress-template "download:download:%(progress.downloaded_bytes)s/%(progress.total_bytes)s" -o "<key>/%(id)s.%(ext)s" --print after_move:filepath <page URL>`.
  `--audio-format best` keeps the chosen audio codec, so the file is not
  re-encoded, and `--embed-metadata` writes the site's tags. The template
  repeats the `download:` prefix because yt-dlp consumes the first one as the
  progress type, and `--no-quiet` restores progress, which `--print` would
  otherwise suppress. `--no-part` writes the final extension from the start,
  so the running download reports `<key>/<id>.<ext>` as its progressive file
  once it exists; the server can begin playing it before the download
  finishes.
- Progress comes from the `download:<downloaded>/<total>` lines; a `NA` total
  leaves the total unknown. A read can split a line, so the download keeps the
  unfinished line's bytes between polls.
- A stored search holds the parsed candidates and the unfinished line, and a
  stored download holds its progress, the printed path and bounded output
  tails. Neither keeps raw process output: the host caps one stored value at
  256 KiB, and an unfinished line beyond 64 KiB is dropped instead of kept.
- When yt-dlp exits with status 0, the plugin takes the last path line it
  printed, keeps only its file name, and reports `<key>/<file name>` under the
  staging root after checking through `host-files` that the file is there. A
  non-zero exit reports the last standard error line, falling back to the last
  standard output line and then to the exit status.
- `cancel-search` and `cancel-download` kill the process and forget the
  token's record. A tool without a configured path is reported as a
  configuration error naming the setting; a spawn the host denies, a process
  the operating system refuses to start, and a handle whose process is gone
  are reported as unavailable with their detail. A search output line that is
  not a result object fails the search with that line's text, so the server
  log names what yt-dlp printed.
- `health` validates the configuration and answers that yt-dlp is checked
  when an acquisition runs. It starts no process: the host allows a tool only
  during an acquisition, where a staging directory exists, so a probe outside
  one would always be denied.

## Layout

| Path | Contents |
|---|---|
| `Cargo.toml` | Crate metadata and the SDK dependency. |
| `src/lib.rs` | The plugin: lifecycle, search and download state, and the acquisition interface. |
| `src/args.rs` | The yt-dlp argument vectors and the search text. |
| `src/config.rs` | The instance configuration and its schema-level checks. |
| `src/progress.rs` | Progress lines, printed paths and exit handling. |
| `src/search.rs` | Search result parsing: the selected format, codec names and source keys. |
| `src/token.rs` | The candidate token. |
| `manifest.json` | The plugin manifest the server reads. |
| `src/fixtures/search.json` | A captured search output the parsing tests run on. |
| `src/fixtures/download.txt` | A captured download report the progress tests run on. |

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your
option.
