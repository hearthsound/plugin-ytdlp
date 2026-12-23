//! The yt-dlp argument vectors.
//!
//! The host starts a tool with an argument vector and never a shell, so every
//! argument is built here as one list element. Keeping the vectors in one place
//! makes them testable on the host target: the unit tests assert the exact
//! arguments a search and a download pass.

use crate::config::{Config, SearchPrefix};
use crate::token::DownloadToken;

/// How long one search may run, in milliseconds.
///
/// A search only prints metadata for at most ten results, but the site lookup
/// can be slow, so the limit is generous.
pub const SEARCH_TIMEOUT_MS: u32 = 120_000;

/// The object yt-dlp prints for one search result.
///
/// The projection keeps the fields the plugin's candidate needs and nothing
/// else, so a result line is a few hundred bytes instead of the full metadata
/// dump. `j` encodes the object as JSON. The `before_dl:` stage prints a result
/// only after its info JSON is written: the default stage prints before it,
/// and the server cancels an interactive search at its first usable result,
/// which would kill yt-dlp before the file a download reuses exists.
const SEARCH_FIELDS: &str = "before_dl:%(.{id,title,webpage_url,extractor,channel,channel_id,uploader,uploader_id,duration,format_id,ext,vcodec,acodec,abr,asr,filesize,filesize_approx})j";

/// Builds the search text, prefix included.
///
/// # Parameters
///
/// - `config`: the instance configuration, for the result count and the search
///   site.
/// - `artist`: the primary artist of the wanted track, when the query has one.
/// - `title`: the title of the wanted track.
///
/// # Returns
///
/// `<prefix><count>:<artist> <title>`, with whitespace collapsed and empty
/// parts left out, for example `ytsearch5:Radiohead Creep`.
pub fn search_target(config: &Config, artist: Option<&str>, title: &str) -> String {
    let mut query = String::new();
    if let Some(artist) = artist.map(str::trim).filter(|artist| !artist.is_empty()) {
        query.push_str(artist);
    }
    let title = title.trim();
    if !title.is_empty() {
        if !query.is_empty() {
            query.push(' ');
        }
        query.push_str(title);
    }
    format!(
        "{}{}:{}",
        prefix(config.search_prefix),
        config.search_count,
        query
    )
}

/// Picks the YouTube player clients a search extracts with.
///
/// # Parameters
///
/// - `query_formats`: the search query's preferred formats; empty means any
///   playable copy will do (a fast-start or prewarm search), non-empty means a
///   quality search.
/// - `config`: the instance configuration.
///
/// # Returns
///
/// `config.player_clients` for a query without preferred formats, and
/// `config.quality_player_clients` otherwise. An empty string leaves the
/// choice of clients to yt-dlp.
pub fn player_clients_for<'a>(query_formats: &[String], config: &'a Config) -> &'a str {
    if query_formats.is_empty() {
        &config.player_clients
    } else {
        &config.quality_player_clients
    }
}

/// Returns the yt-dlp prefix for a configured search site.
fn prefix(search: SearchPrefix) -> &'static str {
    search.as_str()
}

/// Builds the arguments of a search.
///
/// # Parameters
///
/// - `target`: the search text from [`search_target`].
/// - `info_dir`: the staging-relative folder the search writes each result's
///   info JSON into.
/// - `player_clients`: the YouTube player clients to extract with,
///   comma-separated; empty leaves the choice to yt-dlp.
///
/// # Returns
///
/// The argument vector that prints one compact JSON object per result to
/// standard output without downloading anything. Format selection is left to
/// yt-dlp: it picks the audio-only format with the highest average bitrate,
/// falling back to a muxed format the parser then skips. Each result's full
/// extraction is kept as `<info_dir>/<id>.info.json` (`--no-simulate` lets
/// `--write-info-json` write while `--print` prints), so a download of that
/// result can start without extracting the page a second time.
pub fn search_arguments(target: &str, info_dir: &str, player_clients: &str) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "--ignore-config",
        "--no-warnings",
        "--no-playlist",
        "--skip-download",
        "--no-simulate",
        "--write-info-json",
        "--no-write-playlist-metafiles",
        "-o",
        &format!("{info_dir}/%(id)s.%(ext)s"),
        "-f",
        "bestaudio/best",
        "-S",
        "abr",
        "--print",
        SEARCH_FIELDS,
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    push_player_clients(&mut arguments, player_clients);
    arguments.push(target.to_string());
    arguments
}

/// Appends the extractor argument that picks the YouTube player clients.
///
/// Nothing is appended for an empty list, which leaves the choice to yt-dlp.
fn push_player_clients(arguments: &mut Vec<String>, player_clients: &str) {
    if !player_clients.is_empty() {
        arguments.push("--extractor-args".to_string());
        arguments.push(format!("youtube:player_client={player_clients}"));
    }
}

/// How a download extracts the video it downloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt<'a> {
    /// The first attempt: it loads the search's info JSON when `reuse_info` is
    /// set and the token carries one, and otherwise extracts the page with
    /// `player_clients` (comma-separated; empty leaves the choice to yt-dlp).
    First {
        /// Whether the search's info JSON is loaded.
        reuse_info: bool,
        /// The YouTube player clients the page is extracted with.
        player_clients: &'a str,
    },
    /// The one retry after a first attempt failed before its first byte: it
    /// extracts the page afresh with yt-dlp's default clients, which are
    /// slower to start but serve videos the configured clients are refused,
    /// and takes the best audio when the chosen format is not offered there.
    Fallback,
}

/// Builds the arguments of a download.
///
/// # Parameters
///
/// - `key`: the filesystem-safe key every output of this download lands under,
///   relative to the staging directory.
/// - `token`: the candidate the server asked to download.
/// - `attempt`: how the video is extracted, see [`Attempt`].
///
/// # Returns
///
/// The argument vector that downloads the chosen format, extracts its audio
/// without re-encoding, embeds metadata, reports progress and prints the final
/// file path. The template repeats the `download:` prefix because yt-dlp uses
/// the first one as the progress type, and `--no-quiet` restores progress,
/// which `--print` would otherwise suppress. The last arguments are
/// `--load-info-json <path>` when the search's extraction is reused, and the
/// page URL otherwise.
pub fn download_arguments(key: &str, token: &DownloadToken, attempt: Attempt<'_>) -> Vec<String> {
    let format = match attempt {
        Attempt::First { .. } => token.format_id.clone(),
        Attempt::Fallback => format!("{}/bestaudio/best", token.format_id),
    };
    let mut arguments: Vec<String> = [
        "--ignore-config",
        "--no-playlist",
        "--no-part",
        "-f",
        format.as_str(),
        "-x",
        "--audio-format",
        "best",
        "--embed-metadata",
        "--newline",
        "--no-quiet",
        "--progress-template",
        "download:download:%(progress.downloaded_bytes)s/%(progress.total_bytes)s",
        "-o",
        &format!("{key}/%(id)s.%(ext)s"),
        "--print",
        "after_move:filepath",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    match (attempt, token.info_json.as_ref()) {
        (
            Attempt::First {
                reuse_info: true, ..
            },
            Some(path),
        ) => {
            arguments.push("--load-info-json".to_string());
            arguments.push(path.clone());
        }
        (Attempt::First { player_clients, .. }, _) => {
            push_player_clients(&mut arguments, player_clients);
            arguments.push(token.url.clone());
        }
        (Attempt::Fallback, _) => arguments.push(token.url.clone()),
    }
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_youtube_search() {
        let config = Config::default();
        let target = search_target(&config, Some("Radiohead"), "Creep");
        assert_eq!(target, "ytsearch5:Radiohead Creep");
        assert_eq!(
            search_arguments(&target, "info-7", "ios_producer"),
            [
                "--ignore-config",
                "--no-warnings",
                "--no-playlist",
                "--skip-download",
                "--no-simulate",
                "--write-info-json",
                "--no-write-playlist-metafiles",
                "-o",
                "info-7/%(id)s.%(ext)s",
                "-f",
                "bestaudio/best",
                "-S",
                "abr",
                "--print",
                SEARCH_FIELDS,
                "--extractor-args",
                "youtube:player_client=ios_producer",
                "ytsearch5:Radiohead Creep",
            ]
        );
        let defaults = search_arguments(&target, "info-7", "");
        assert!(!defaults.contains(&"--extractor-args".to_string()));
        assert_eq!(
            defaults.last().map(String::as_str),
            Some("ytsearch5:Radiohead Creep")
        );
    }

    #[test]
    fn keeps_the_search_output_small() {
        let fields = SEARCH_FIELDS;
        assert!(fields.starts_with("before_dl:"));
        assert!(fields.contains("format_id"));
        assert!(fields.ends_with(")j"));
    }

    #[test]
    fn builds_a_soundcloud_search() {
        let config = Config {
            search_count: 10,
            search_prefix: SearchPrefix::ScSearch,
            ..Config::default()
        };
        assert_eq!(
            search_target(&config, Some(" Portishead "), " Glory Box "),
            "scsearch10:Portishead Glory Box"
        );
    }

    #[test]
    fn leaves_missing_parts_out() {
        let config = Config::default();
        assert_eq!(search_target(&config, None, "Creep"), "ytsearch5:Creep");
        assert_eq!(
            search_target(&config, Some("  "), "Creep"),
            "ytsearch5:Creep"
        );
    }

    #[test]
    fn picks_player_clients_by_search_kind() {
        let config = Config {
            player_clients: "ios_producer".to_string(),
            quality_player_clients: String::new(),
            ..Config::default()
        };
        assert_eq!(player_clients_for(&[], &config), "ios_producer");
        assert_eq!(player_clients_for(&["flac".to_string()], &config), "");
        let quality = Config {
            quality_player_clients: "default,web_safari".to_string(),
            ..Config::default()
        };
        assert_eq!(
            player_clients_for(&["flac".to_string()], &quality),
            "default,web_safari"
        );

        let fast = Config::default();
        let target = search_target(&fast, Some("Radiohead"), "Creep");
        let fast_args = search_arguments(&target, "info-7", player_clients_for(&[], &fast));
        assert!(fast_args.contains(&"youtube:player_client=ios_producer".to_string()));
        let quality_args = search_arguments(
            &target,
            "info-7",
            player_clients_for(&["flac".to_string()], &fast),
        );
        assert!(!quality_args.contains(&"--extractor-args".to_string()));
    }

    #[test]
    fn a_download_uses_the_clients_its_search_used() {
        let token = DownloadToken {
            url: "https://www.youtube.com/watch?v=abc123".to_string(),
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            id: "abc123".to_string(),
            info_json: None,
            player_clients: "default,web_safari".to_string(),
        };
        let arguments = download_arguments(
            "3f1c2a",
            &token,
            Attempt::First {
                reuse_info: false,
                player_clients: &token.player_clients,
            },
        );
        assert_eq!(
            &arguments[arguments.len() - 3..],
            [
                "--extractor-args",
                "youtube:player_client=default,web_safari",
                "https://www.youtube.com/watch?v=abc123",
            ]
        );
    }

    #[test]
    fn builds_a_download() {
        let token = DownloadToken {
            url: "https://www.youtube.com/watch?v=abc123".to_string(),
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            id: "abc123".to_string(),
            info_json: None,
            player_clients: "ios_producer".to_string(),
        };
        assert_eq!(
            download_arguments(
                "3f1c2a",
                &token,
                Attempt::First {
                    reuse_info: true,
                    player_clients: "ios_producer"
                }
            ),
            [
                "--ignore-config",
                "--no-playlist",
                "--no-part",
                "-f",
                "251",
                "-x",
                "--audio-format",
                "best",
                "--embed-metadata",
                "--newline",
                "--no-quiet",
                "--progress-template",
                "download:download:%(progress.downloaded_bytes)s/%(progress.total_bytes)s",
                "-o",
                "3f1c2a/%(id)s.%(ext)s",
                "--print",
                "after_move:filepath",
                "--extractor-args",
                "youtube:player_client=ios_producer",
                "https://www.youtube.com/watch?v=abc123",
            ]
        );
    }

    #[test]
    fn a_download_loads_the_search_info_when_asked() {
        let token = DownloadToken {
            url: "https://www.youtube.com/watch?v=abc123".to_string(),
            format_id: "251".to_string(),
            ext: "webm".to_string(),
            id: "abc123".to_string(),
            info_json: Some("info-7/abc123.info.json".to_string()),
            player_clients: "ios_producer".to_string(),
        };
        let reused = download_arguments(
            "3f1c2a",
            &token,
            Attempt::First {
                reuse_info: true,
                player_clients: "ios_producer",
            },
        );
        assert_eq!(
            &reused[reused.len() - 2..],
            ["--load-info-json", "info-7/abc123.info.json"]
        );
        assert!(!reused.contains(&token.url));

        let fresh = download_arguments(
            "3f1c2a",
            &token,
            Attempt::First {
                reuse_info: false,
                player_clients: "ios_producer",
            },
        );
        assert_eq!(fresh.last(), Some(&token.url));
        assert!(!fresh.contains(&"--load-info-json".to_string()));
    }

    #[test]
    fn the_fallback_extracts_afresh_with_the_default_clients() {
        let token = DownloadToken {
            url: "https://www.youtube.com/watch?v=abc123".to_string(),
            format_id: "140".to_string(),
            ext: "m4a".to_string(),
            id: "abc123".to_string(),
            info_json: Some("info-7/abc123.info.json".to_string()),
            player_clients: "ios_producer".to_string(),
        };
        let fallback = download_arguments("3f1c2a", &token, Attempt::Fallback);
        assert_eq!(fallback.last(), Some(&token.url));
        assert!(fallback.contains(&"140/bestaudio/best".to_string()));
        assert!(!fallback.contains(&"--extractor-args".to_string()));
        assert!(!fallback.contains(&"--load-info-json".to_string()));
    }
}
