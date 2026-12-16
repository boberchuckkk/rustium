//! On-disk browser profile (ADR-0058, P7-5).
//!
//! The profile directory holds two plain-text documents written by
//! the embedding application:
//!
//! - `cookies.txt` — one `Set-Cookie` line per *persistent* cookie
//!   (session cookies are dropped, matching browser restart
//!   semantics). Loading replays each line through
//!   `CookieJar::store_response` with a synthesized response, so
//!   parse and privacy rules are identical to live traffic.
//! - `history.txt` — first line is the history cursor index
//!   (`-1` for none), then one URL per line in visit order.
//!
//! `rustium-storage` itself stays disk-free; all file I/O lives
//! here (ADR-0058). Missing or corrupt files degrade to empty
//! state instead of failing startup.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use rustium_storage::CookieJar;

use crate::history::NavigationHistory;

/// A browser profile directory (cookies + history).
#[derive(Debug, Clone)]
pub struct Profile {
    dir: PathBuf,
}

impl Profile {
    /// Profile at an explicit directory (tests, custom embeddings).
    #[must_use]
    pub fn with_dir(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Discovers the platform profile directory:
    /// `$RUSTIUM_PROFILE_DIR` if set, else
    /// `%LOCALAPPDATA%\Rustium` on Windows, else `./rustium-profile`.
    #[must_use]
    pub fn discover() -> Self {
        if let Ok(dir) = std::env::var("RUSTIUM_PROFILE_DIR")
            && !dir.is_empty()
        {
            return Self::with_dir(dir);
        }
        match std::env::var_os("LOCALAPPDATA") {
            Some(base) => Self::with_dir(PathBuf::from(base).join("Rustium")),
            None => Self::with_dir("rustium-profile"),
        }
    }

    /// The profile directory path.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn cookies_path(&self) -> PathBuf {
        self.dir.join("cookies.txt")
    }

    fn history_path(&self) -> PathBuf {
        self.dir.join("history.txt")
    }

    /// Web Storage file (ADR-0065): one line per origin/storage pair
    /// holding percent-encoded `key=value` entries.
    fn storage_path(&self) -> PathBuf {
        self.dir.join("storage.txt")
    }

    /// Loads the persisted cookie jar (empty when absent/corrupt).
    #[must_use]
    pub fn load_cookie_jar(&self) -> Arc<CookieJar> {
        let jar = Arc::new(CookieJar::new(None));
        let Ok(text) = std::fs::read_to_string(self.cookies_path()) else {
            return jar;
        };
        let now = SystemTime::now();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let Some(domain) = cookie_domain(line) else {
                continue;
            };
            let response = rustium_network::Response {
                url: format!("https://{domain}/"),
                status: 200,
                headers: vec![("set-cookie".to_owned(), line.to_owned())],
                body: Vec::new(),
                from_cache: false,
            };
            let _ = jar.store_response(&response, now);
        }
        jar
    }

    /// Persists the jar's persistent (expiring) cookies.
    ///
    /// # Errors
    /// Human-readable reason on snapshot or I/O failure.
    pub fn save_cookie_jar(&self, jar: &CookieJar) -> Result<(), String> {
        let now = SystemTime::now();
        let snapshot = jar.snapshot().map_err(|error| error.to_string())?;
        let mut lines = Vec::new();
        for cookie in &snapshot {
            let Some(expires) = cookie.expires else {
                continue; // session cookie: not persisted
            };
            let Ok(remaining) = expires.duration_since(now) else {
                continue; // already expired
            };
            let mut line = format!(
                "{}={}; Domain={}; Path={}; Max-Age={}",
                cookie.name,
                cookie.value,
                cookie.domain,
                cookie.path,
                remaining.as_secs()
            );
            if cookie.secure {
                line.push_str("; Secure");
            }
            if cookie.http_only {
                line.push_str("; HttpOnly");
            }
            lines.push(line);
        }
        self.write_file(&self.cookies_path(), &lines.join("\n"))
    }

    /// Loads persisted navigation history (empty when absent).
    #[must_use]
    pub fn load_history(&self) -> NavigationHistory {
        let Ok(text) = std::fs::read_to_string(self.history_path()) else {
            return NavigationHistory::new();
        };
        let mut lines = text.lines();
        let index = lines.next().and_then(|first| {
            first
                .trim()
                .parse::<i64>()
                .ok()
                .and_then(|value| usize::try_from(value).ok().filter(|_| value >= 0))
        });
        let entries: Vec<String> = lines
            .filter(|line| !line.trim().is_empty())
            .map(str::to_owned)
            .collect();
        NavigationHistory::restore(entries, index)
    }

    /// Persists history entries + cursor.
    ///
    /// # Errors
    /// Human-readable reason on I/O failure.
    pub fn save_history(&self, history: &NavigationHistory) -> Result<(), String> {
        let mut lines: Vec<String> = vec![
            history
                .index()
                .map_or_else(|| "-1".to_owned(), |index| index.to_string()),
        ];
        lines.extend(history.entries().iter().cloned());
        self.write_file(&self.history_path(), &lines.join("\n"))
    }

    fn write_file(&self, path: &Path, content: &str) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|error| format!("creating profile dir {}: {error}", self.dir.display()))?;
        let body = if content.is_empty() {
            String::new()
        } else {
            format!("{content}\n")
        };
        std::fs::write(path, body).map_err(|error| format!("writing {}: {error}", path.display()))
    }

    /// Loads persisted `localStorage` entries for the given origin
    /// (ADR-0065). Absent or corrupt storage yields an empty list.
    #[must_use]
    pub fn load_storage(&self, origin: &str) -> Vec<(String, String)> {
        let Ok(text) = std::fs::read_to_string(self.storage_path()) else {
            return Vec::new();
        };
        let wanted = percent_encode(origin);
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let Some((stored_origin, payload)) = line.split_once(' ') else {
                continue;
            };
            if stored_origin != wanted {
                continue;
            }
            return payload
                .split(';')
                .filter_map(|pair| {
                    let (key, value) = pair.split_once('=')?;
                    Some((percent_decode(key), percent_decode(value)))
                })
                .collect();
        }
        Vec::new()
    }

    /// Replaces the persisted `localStorage` entries for `origin`
    /// (ADR-0065), keeping other origins' lines intact. An empty
    /// `entries` list removes the origin's line.
    ///
    /// # Errors
    /// Human-readable reason on I/O failure.
    pub fn save_storage(&self, origin: &str, entries: &[(String, String)]) -> Result<(), String> {
        let path = self.storage_path();
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        let wanted = percent_encode(origin);
        let mut lines: Vec<String> = existing
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter(|line| {
                line.split_once(' ')
                    .is_none_or(|(stored, _)| stored != wanted)
            })
            .map(str::to_owned)
            .collect();
        if !entries.is_empty() {
            let payload = entries
                .iter()
                .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
                .collect::<Vec<_>>()
                .join(";");
            lines.push(format!("{wanted} {payload}"));
        }
        self.write_file(&path, &lines.join("\n"))
    }
}

/// Percent-encodes every byte outside the unreserved ASCII set, so a
/// line-based storage file cannot be corrupted by separators or
/// newlines in site-controlled keys/values.
fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        let plain =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if plain {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// Reverses [`percent_encode`]; invalid sequences are kept verbatim.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&text[index + 1..index + 3], 16)
        {
            decoded.push(byte);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn cookie_domain(line: &str) -> Option<String> {
    line.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("domain")
            .then(|| value.trim().trim_start_matches('.').to_ascii_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustium_security::Origin;

    fn temp_profile(name: &str) -> (Profile, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "rustium-profile-test-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        (Profile::with_dir(dir.clone()), dir)
    }

    fn response_with_cookies(cookies: &[&str]) -> rustium_network::Response {
        rustium_network::Response {
            url: "https://example.com/".to_owned(),
            status: 200,
            headers: cookies
                .iter()
                .map(|value| ("set-cookie".to_owned(), (*value).to_owned()))
                .collect(),
            body: Vec::new(),
            from_cache: false,
        }
    }

    #[test]
    fn storage_persists_per_origin_without_crossing() {
        let (profile, dir) = temp_profile("storage");
        let entries = vec![
            ("theme".to_owned(), "dark".to_owned()),
            ("a=b;c".to_owned(), "line\nbreak & %".to_owned()),
        ];
        profile
            .save_storage("https://one.example", &entries)
            .expect("save one");
        profile
            .save_storage("https://two.example", &[("k".to_owned(), "v".to_owned())])
            .expect("save two");

        assert_eq!(profile.load_storage("https://one.example"), entries);
        assert_eq!(
            profile.load_storage("https://two.example"),
            vec![("k".to_owned(), "v".to_owned())]
        );
        assert_eq!(
            profile.load_storage("https://three.example"),
            Vec::<(String, String)>::new()
        );

        // Clearing one origin keeps the other.
        profile
            .save_storage("https://one.example", &[])
            .expect("clear one");
        assert_eq!(
            profile.load_storage("https://one.example"),
            Vec::<(String, String)>::new()
        );
        assert_eq!(
            profile.load_storage("https://two.example"),
            vec![("k".to_owned(), "v".to_owned())]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persistent_cookies_survive_save_load_session_ones_do_not() {
        let (profile, dir) = temp_profile("cookies");
        let jar = CookieJar::new(None);
        let response = response_with_cookies(&[
            "sid=abc; Domain=example.com; Path=/; Max-Age=3600",
            "temp=1",
            "gone=x; Domain=example.com; Path=/; Max-Age=0",
        ]);
        jar.store_response(&response, SystemTime::now())
            .expect("store");
        profile.save_cookie_jar(&jar).expect("save");

        let loaded = profile.load_cookie_jar();
        let origin = Origin::parse("https://example.com").expect("origin");
        let sent = loaded.cookies_for(&origin, false).expect("cookies");
        assert_eq!(sent, vec![("sid".to_owned(), "abc".to_owned())]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn history_round_trips_with_cursor() {
        let (profile, dir) = temp_profile("history");
        let mut history = NavigationHistory::new();
        history.push("https://a.example/");
        history.push("https://b.example/");
        assert_eq!(history.back(), Some("https://a.example/"));
        profile.save_history(&history).expect("save");

        let loaded = profile.load_history();
        assert_eq!(
            loaded.entries(),
            ["https://a.example/", "https://b.example/"]
        );
        assert_eq!(loaded.current(), Some("https://a.example/"));
        assert!(loaded.can_forward());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_profile_files_are_empty_state() {
        let (profile, dir) = temp_profile("missing");
        assert!(profile.load_cookie_jar().is_empty().expect("jar"));
        assert!(profile.load_history().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
