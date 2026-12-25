//! What may not leave this Hive in a switchboard post (ADR 0341).
//!
//! Nobody reads a post before it leaves (ADR 0338), and whoever writes it has
//! just read another agent's words. So the words are checked here, by shape:
//! folders on this machine, private addresses, email addresses, credentials and
//! this Hive's own record ids. Titles on the board are checked by the store.
//!
//! ⚠️ IT CATCHES SLIPS, NOT INTENT. It knows shapes: a fact put in other words
//! passes. The rule against telling them still binds the writer.
//!
//! ⚠️ A CREDENTIAL IS NEVER REPEATED IN THE REFUSAL, which goes into a
//! transcript.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use reqwest::Url;
use swarm_domain::TaskId;
use swarm_persistence::{TaskStore, TaskStoreError};

use super::{AppState, unix_timestamp};

/// What in `words` may not leave this Hive, if anything. For words about
/// `task_id`, that task's own text may be repeated.
pub(super) fn held_back_from_the_switchboard(
    state: &AppState,
    store: &TaskStore,
    task_id: Option<TaskId>,
    words: &str,
) -> Result<Option<String>, TaskStoreError> {
    let own_host = state
        .public_base_url
        .as_deref()
        .and_then(|link| Url::parse(link).ok())
        .and_then(|link| link.host_str().map(str::to_owned));
    if let Some(held) = held_back(words, own_host.as_deref(), unix_timestamp()) {
        return Ok(Some(held));
    }
    Ok(store
        .board_title_in(task_id, words)?
        .map(|name| format!("a title from this Hive's board (\"{name}\")")))
}

/// Folders of this machine. `~/` and drive letters are told apart below.
const FOLDERS: [&str; 14] = [
    "/home/", "/root/", "/data/", "/etc/", "/var/", "/tmp/", "/mnt/", "/opt/", "/srv/", "/run/",
    "/usr/", "/proc/", "/Users/", "file://",
];
/// Names that only a private network answers to.
const PRIVATE_NAMES: [&str; 6] = [
    ".local",
    ".localhost",
    ".internal",
    ".lan",
    ".home.arpa",
    ".ts.net",
];
/// How issued credentials start, and the fewest characters of a whole one.
const ISSUED: [(&str, usize); 25] = [
    ("sk-", 20),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("whsec_", 16),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("github_pat_", 20),
    ("glpat-", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("xoxa-", 16),
    ("xapp-", 16),
    ("npm_", 20),
    ("AKIA", 20),
    ("ASIA", 20),
    ("AIza", 30),
    ("ya29.", 20),
    ("eyJ", 40),
    ("ops_", 30),
    ("sbk_", 20),
    ("ATATT", 20),
];
/// Words that a value after `=` or `:` makes a credential.
const SECRET_NAMES: [&str; 8] = [
    "password",
    "passwd",
    "secret",
    "token",
    "api_key",
    "api-key",
    "apikey",
    "access_key",
];
/// The fewest characters of an unnamed random string worth refusing.
const RANDOM_LENGTH: usize = 32;

/// Why `words` may not be posted, or `None` when nothing here objects.
/// `own_host` is this Hive's public name; `now` is in unix seconds.
fn held_back(words: &str, own_host: Option<&str>, now: i64) -> Option<String> {
    if has_credential(words) {
        return Some("what looks like a credential".into());
    }
    if let Some(folder) = folder_in(words) {
        return Some(format!("a folder on this machine ({folder})"));
    }
    for token in words.split(is_break).map(trimmed) {
        if is_email(token) {
            return Some(format!("an email address ({token})"));
        }
        if is_private_address(token, own_host) {
            return Some(format!("an address on this Hive's own network ({token})"));
        }
    }
    record_id_in(words, now).map(|id| format!("the id of a record on this Hive ({id})"))
}

fn is_break(c: char) -> bool {
    c.is_whitespace() || "()<>{}\"'`,;|=".contains(c)
}

fn trimmed(token: &str) -> &str {
    token.trim_matches(|c: char| ".:!?*_".contains(c))
}

/// The first folder named, up to the end of its word.
fn folder_in(words: &str) -> Option<&str> {
    let starts = |at: usize| {
        // Part of a longer path or a web address is not this machine's folder.
        !words[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || "/.-_~".contains(c))
    };
    let named = FOLDERS
        .iter()
        .copied()
        .chain(["~/"])
        .filter_map(|folder| {
            words
                .match_indices(folder)
                .map(|(at, _)| at)
                .find(|at| starts(*at))
        })
        .chain(
            words
                .match_indices(":\\")
                .filter_map(|(at, _)| at.checked_sub(1))
                .filter(|at| words.as_bytes()[*at].is_ascii_alphabetic() && starts(*at)),
        )
        .min()?;
    words[named..].split(is_break).next()
}

fn is_email(token: &str) -> bool {
    let token = token.strip_prefix("mailto:").unwrap_or(token);
    token.split_once('@').is_some_and(|(who, at)| {
        !who.is_empty()
            && !who.contains('/')
            && at.contains('.')
            && at
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
    })
}

/// Whether a link, a host or an address is private, or this Hive's own.
fn is_private_address(token: &str, own_host: Option<&str>) -> bool {
    let host = if token.contains("://") {
        Url::parse(token)
            .ok()
            .and_then(|link| link.host_str().map(str::to_owned))
    } else {
        // `host:port` and `host/path`, but not `::1`.
        let end = token.find('/').unwrap_or(token.len());
        let bare = &token[..end];
        let host = match bare.split_once(':') {
            Some((host, port)) if !port.contains(':') => host,
            _ => bare,
        };
        Some(host.to_owned())
    };
    let Some(host) = host.map(|host| host.trim_matches(['[', ']']).to_ascii_lowercase()) else {
        return false;
    };
    if let Ok(address) = host.parse::<IpAddr>() {
        return match address {
            IpAddr::V4(address) => is_private_v4(address),
            IpAddr::V6(address) => is_private_v6(address),
        };
    }
    host == "localhost"
        || own_host.is_some_and(|own| host.eq_ignore_ascii_case(own))
        || PRIVATE_NAMES
            .iter()
            .any(|name| host.len() > name.len() && host.ends_with(name))
}

fn is_private_v4(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        // Shared address space, which private overlay networks use.
        || (first == 100 && (64..128).contains(&second))
}

fn is_private_v6(address: Ipv6Addr) -> bool {
    let first = address.segments()[0];
    address.is_loopback() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
}

fn has_credential(words: &str) -> bool {
    if words.contains("-----BEGIN") || words.contains("op://") {
        return true;
    }
    // A name for it, then its value: `password=...`, `"token": "..."`.
    let lower = words.to_ascii_lowercase();
    let named = SECRET_NAMES.iter().any(|name| {
        lower.match_indices(name).any(|(at, _)| {
            let after = lower[at + name.len()..].trim_start_matches(['"', '\'', '`', ' ']);
            after.strip_prefix(['=', ':']).is_some_and(|value| {
                let value = value.trim_start_matches(['"', '\'', '`', ' ']);
                looks_made_up(value.split(is_break).next().unwrap_or_default(), 8)
            })
        })
    });
    named
        || lower.match_indices("bearer ").any(|(at, found)| {
            let value = lower[at + found.len()..].split(is_break).next();
            looks_made_up(value.unwrap_or_default(), 16)
        })
        || words.split(is_break).map(trimmed).any(is_credential)
}

/// Whether a value is no word: long enough, with a letter and a digit.
fn looks_made_up(value: &str, least: usize) -> bool {
    value.len() >= least
        && value.contains(|c: char| c.is_ascii_digit())
        && value.contains(|c: char| c.is_ascii_alphabetic())
        && !value.contains("://")
}

fn is_credential(token: &str) -> bool {
    if let Some(link) = token
        .contains("://")
        .then(|| Url::parse(token).ok())
        .flatten()
    {
        // A path holds ids that are public, such as a document's. A sign-in, or
        // a random value in the query, is not.
        return link.password().is_some()
            || link
                .query_pairs()
                .any(|(_, value)| is_issued(&value) || is_random(&value));
    }
    is_issued(token) || token.split(['/', ':', '&', '?']).any(is_random)
}

fn is_issued(token: &str) -> bool {
    ISSUED
        .iter()
        .any(|(start, least)| token.len() >= *least && token.starts_with(start))
}

/// Mixed capitals, small letters and digits, too long to be a name. A commit
/// or a checksum has one case, and is not one.
fn is_random(token: &str) -> bool {
    token.len() >= RANDOM_LENGTH
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-_~".contains(c))
        && token.contains(|c: char| c.is_ascii_uppercase())
        && token.contains(|c: char| c.is_ascii_lowercase())
        && token.chars().filter(char::is_ascii_digit).count() >= 3
}

/// The first id this Hive could have made, whole or cut short. Its ids begin
/// with the time they were made, which is what tells one from a commit or from
/// the switchboard's own ids.
fn record_id_in(words: &str, now: i64) -> Option<&str> {
    // 2026-01-01, before any record here, to tomorrow.
    const FIRST: i64 = 1_767_225_600;
    words
        .split(|c: char| !c.is_ascii_hexdigit() && c != '-')
        .map(|part| part.trim_matches('-'))
        .find(|part| {
            let first = part.split('-').next().unwrap_or_default();
            first.len() == 8
                && first.contains(|c: char| c.is_ascii_alphabetic())
                && u32::from_str_radix(first, 16).is_ok_and(|high| {
                    // The first 32 of its 48 bits of milliseconds.
                    let made = (i64::from(high) << 16) / 1_000;
                    (FIRST..now + 86_400).contains(&made)
                })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-25.
    const NOW: i64 = 1_798_232_240;

    #[test]
    fn what_belongs_to_this_hive_is_held_back() {
        for (words, why) in [
            (
                "It is in /home/robin/projects/site.",
                "/home/robin/projects/site.",
            ),
            ("See ~/notes.md", "~/notes.md"),
            (r"See C:\Users\robin\x", r"C:\Users"),
            ("Open file:///srv/a", "a folder"),
            (
                "Ask robin.vale@example.org about it",
                "robin.vale@example.org",
            ),
            ("It runs at http://127.0.0.1:8766/health", "own network"),
            ("Try 192.168.1.20:3000", "own network"),
            ("Try 100.101.102.103", "own network"),
            ("Try [::1]", "own network"),
            ("Try build-box.tail1234.ts.net", "own network"),
            ("See https://hive.example.net/tasks", "own network"),
            ("Task 01a2aefe-0edf-7743-8577-abdc972f7403", "01a2aefe-0edf"),
            ("Task 01a2aefe-0edf has it", "a record"),
            ("Task 01a2aefe has it", "a record"),
        ] {
            let said = held_back(words, Some("hive.example.net"), NOW);
            assert!(
                said.as_deref().is_some_and(|said| said.contains(why)),
                "{words}: {said:?}"
            );
        }
    }

    #[test]
    fn a_credential_is_held_back_and_not_repeated() {
        for (words, secret) in [
            // Made up here, in the shapes that are issued.
            (format!("Use {}{}", "ghp_", "a1".repeat(18)), "a1a1"),
            (format!("Use {}{}.x.y", "eyJ", "b2".repeat(20)), "b2b2"),
            ("password: hunter2hunter2".into(), "hunter2"),
            (r#"{"api_key": "abc123def456"}"#.into(), "abc123"),
            ("Authorization: Bearer 0123456789abcdef".into(), "0123"),
            ("postgres://site:pw12@db.example.org/x".into(), "pw12"),
            (format!("Key {}", "Ab3".repeat(12)), "Ab3Ab3"),
            (
                format!("https://x.example/?sig={}", "Ab3".repeat(12)),
                "Ab3",
            ),
            ("op://Vault/Item/field".into(), "Vault"),
            ("-----BEGIN PRIVATE KEY-----".into(), "PRIVATE"),
        ] {
            let said = held_back(&words, None, NOW).unwrap_or_default();
            assert!(said.contains("credential"), "{words}: {said}");
            assert!(!said.contains(secret), "{said}");
        }
    }

    /// An answer that needs none of it goes out.
    #[test]
    fn ordinary_words_and_public_links_pass() {
        for words in [
            "The footer is fixed on the home page. It was the link's colour.",
            "Done: https://github.com/example/site/pull/12 at commit 93047a114f3fb43f7495699c24f9148fccb49776",
            "Short commit 93047a11, version 1.39.1, on 2026-12-25 at 18:24.",
            "https://docs.example.org/document/d/1aBcD3fGh1JkLmN0pQrStUvWxYz2345678/edit",
            "The path /tasks/new and https://site.example/data/list both work.",
            "Your task ade5b2ac-3a9a-4a27-9bd2-4f0c8a2e1b11 is done.",
            "The token field is required, and the password: it must be long.",
            "Ask @openai in the room. Ratio 3:2; and/or.",
            "Set the secret: rotate it monthly.",
        ] {
            assert_eq!(
                held_back(words, Some("hive.example.net"), NOW),
                None,
                "{words}"
            );
        }
    }
}
