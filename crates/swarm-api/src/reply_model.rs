//! The model a running Claude worker's latest reply came from (ADR 0334).
//!
//! Swarm's worker model (ADR 0116) is the model a worker STARTS with, and the
//! launch record keeps it. A worker the operator moves with `/model` inside its
//! session runs on the new model and neither knows it. Its own transcript
//! does: every assistant line names the model that wrote it.
//!
//! The roster is read on every control-room poll, so each worker's transcript
//! is read once from near its end and after that only the bytes added since,
//! with the cursor kept here in memory. A restart of the API reads the tails
//! again, which is cheap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::Deserialize;
use swarm_domain::{ProviderKind, WorkerId, WorkerProfile};

/// How far back from its end a transcript is read the first time, and after a
/// jump larger than this. A worker replies far more often than this many bytes
/// pass, even with large tool output between replies.
const TAIL: u64 = 512 * 1024;

/// Each worker's transcript, how far it has been read, and the model its
/// latest reply named.
#[derive(Default)]
pub(crate) struct ReplyModels {
    seen: Mutex<HashMap<WorkerId, Cursor>>,
}

struct Cursor {
    path: PathBuf,
    read_to: u64,
    model: Option<String>,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(rename = "isSidechain")]
    sidechain: Option<bool>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    model: Option<String>,
}

impl ReplyModels {
    /// The model id of this worker's latest reply, such as `claude-fable-5-2`,
    /// or `None` when it is not a Claude worker, has no conversation, or no
    /// reply could be read.
    pub(crate) fn latest(
        &self,
        profile: &WorkerProfile,
        projects_root: &Path,
        home: &Path,
    ) -> Option<String> {
        if profile.provider != ProviderKind::ClaudeCode {
            return None;
        }
        let conversation = profile.provider_conversation_id?;
        let workspace = crate::worker_runtime::expand_home_against(&profile.workspace, home);
        let path = swarm_domain::claude_project_directory(projects_root, &workspace)?
            .join(format!("{conversation}.jsonl"));
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let cursor = seen.entry(profile.id).or_insert_with(|| Cursor {
            path: path.clone(),
            read_to: 0,
            model: None,
        });
        // A new conversation is a new file; what the old one said is not this
        // one's model.
        if cursor.path != path {
            *cursor = Cursor {
                path,
                read_to: 0,
                model: None,
            };
        }
        cursor.advance();
        cursor.model.clone()
    }
}

impl Cursor {
    fn advance(&mut self) {
        use std::io::{Read as _, Seek as _, SeekFrom};
        use std::os::unix::fs::OpenOptionsExt as _;
        // A transcript is a regular file: never follow a link or open a pipe.
        let Ok(mut file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(&self.path)
        else {
            self.read_to = 0;
            self.model = None;
            return;
        };
        let Ok(metadata) = file.metadata() else {
            return;
        };
        if !metadata.is_file() {
            self.read_to = 0;
            self.model = None;
            return;
        }
        let length = metadata.len();
        if length < self.read_to {
            // Rewritten from the start: read it as new.
            self.read_to = 0;
            self.model = None;
        }
        // The first read, or one after a jump past the tail, starts mid-file,
        // and its first line is cut. Otherwise the cursor sits on a line start.
        let tail = self.read_to == 0 || length - self.read_to > TAIL;
        let start = if tail {
            length.saturating_sub(TAIL)
        } else {
            self.read_to
        };
        if start >= length || file.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut bytes = Vec::new();
        if file.take(length - start).read_to_end(&mut bytes).is_err() {
            return;
        }
        let Some(last_newline) = bytes.iter().rposition(|&byte| byte == b'\n') else {
            // Not one whole line yet: read it again once it ends.
            if tail {
                self.read_to = start;
            }
            return;
        };
        let complete = &bytes[..=last_newline];
        let skip = if tail && start > 0 {
            complete
                .iter()
                .position(|&byte| byte == b'\n')
                .map_or(complete.len(), |first| first + 1)
        } else {
            0
        };
        if let Some(model) = complete[skip..]
            .split(|&byte| byte == b'\n')
            .rev()
            .find_map(reply_model)
        {
            self.model = Some(model);
        }
        self.read_to = start + last_newline as u64 + 1;
    }
}

/// The model one transcript line's reply came from. Lines Claude makes up
/// itself carry `<synthetic>`, and a subagent's reply is not the worker's.
fn reply_model(line: &[u8]) -> Option<String> {
    // Most lines are tool output, often large: skip what cannot be a reply
    // before parsing it.
    if !contains(line, b"\"assistant\"") || !contains(line, b"\"model\"") {
        return None;
    }
    let line: Line = serde_json::from_slice(line).ok()?;
    if line.kind.as_deref() != Some("assistant") || line.sidechain == Some(true) {
        return None;
    }
    line.message?
        .model
        .filter(|model| !model.is_empty() && !model.starts_with('<'))
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn reply(model: &str) -> String {
        format!(
            r#"{{"type":"assistant","isSidechain":false,"message":{{"id":"m","model":"{model}","usage":{{"output_tokens":1}}}}}}"#
        )
    }

    const CONVERSATION: &str = "11111111-1111-4111-8111-111111111111";

    fn worker(workspace: &Path) -> WorkerProfile {
        WorkerProfile {
            id: swarm_domain::WorkerId::new(),
            hive_id: swarm_domain::HiveId::new(),
            name: "Petal".into(),
            description: String::new(),
            role: swarm_domain::WorkerRole::Worker,
            provider: ProviderKind::ClaudeCode,
            workspace: workspace.to_string_lossy().into_owned(),
            autostart: false,
            position: 0,
            active_session_id: None,
            provider_conversation_id: Some(CONVERSATION.parse().unwrap()),
            has_session_history: true,
            engagement_expires_at: None,
            created_at: 1,
            updated_at: 1,
            ephemeral: false,
            mark: None,
            board_read: false,
            operator_word: false,
            no_shared_work: false,
            other_mcp: false,
            system_access: swarm_domain::SystemAccess::None,
        }
    }

    struct Hive {
        home: tempfile::TempDir,
        worker: WorkerProfile,
    }

    impl Hive {
        fn new() -> Self {
            let home = tempfile::tempdir().unwrap();
            let workspace = home.path().join("orchard");
            std::fs::create_dir_all(&workspace).unwrap();
            let worker = worker(&workspace);
            Self { home, worker }
        }

        fn projects(&self) -> PathBuf {
            self.home.path().join(".claude/projects")
        }

        fn transcript(&self) -> PathBuf {
            let directory = self
                .projects()
                .join(swarm_domain::claude_project_slugs(&self.worker.workspace)[0].clone());
            std::fs::create_dir_all(&directory).unwrap();
            directory.join(format!("{CONVERSATION}.jsonl"))
        }

        fn append(&self, lines: &[String]) {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.transcript())
                .unwrap();
            for line in lines {
                writeln!(file, "{line}").unwrap();
            }
        }

        fn read(&self, models: &ReplyModels) -> Option<String> {
            models.latest(&self.worker, &self.projects(), self.home.path())
        }
    }

    #[test]
    fn the_latest_reply_names_the_model_and_a_switch_shows_at_the_next_reply() {
        let hive = Hive::new();
        let models = ReplyModels::default();
        assert_eq!(hive.read(&models), None, "no transcript yet");

        hive.append(&[
            r#"{"type":"user","message":{"role":"user","content":"hello"}}"#.to_owned(),
            reply("claude-opus-5-5"),
        ]);
        assert_eq!(hive.read(&models).as_deref(), Some("claude-opus-5-5"));

        // `/model` inside the session: nothing changes until the next reply.
        hive.append(&[
            r#"{"type":"user","message":{"role":"user","content":"/model fable"}}"#.to_owned(),
        ]);
        assert_eq!(hive.read(&models).as_deref(), Some("claude-opus-5-5"));
        hive.append(&[reply("claude-fable-5-2")]);
        assert_eq!(hive.read(&models).as_deref(), Some("claude-fable-5-2"));

        // Claude's own made-up lines and a subagent's replies are not the
        // worker's model.
        hive.append(&[
            reply("<synthetic>"),
            r#"{"type":"assistant","isSidechain":true,"message":{"model":"claude-haiku-5-5"}}"#
                .to_owned(),
        ]);
        assert_eq!(hive.read(&models).as_deref(), Some("claude-fable-5-2"));

        // A fresh reader starting from the tail finds the same answer.
        assert_eq!(
            hive.read(&ReplyModels::default()).as_deref(),
            Some("claude-fable-5-2")
        );
    }

    #[test]
    fn a_half_written_reply_is_read_once_it_ends_and_a_long_file_from_its_tail() {
        let hive = Hive::new();
        let models = ReplyModels::default();
        hive.append(&[reply("claude-opus-5-5")]);
        assert_eq!(hive.read(&models).as_deref(), Some("claude-opus-5-5"));

        // Claude writes a line in pieces; half of one is not read as anything.
        let whole = reply("claude-fable-5-2");
        let (first, second) = whole.split_at(whole.len() / 2);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(hive.transcript())
            .unwrap();
        write!(file, "{first}").unwrap();
        assert_eq!(hive.read(&models).as_deref(), Some("claude-opus-5-5"));
        writeln!(file, "{second}").unwrap();
        assert_eq!(hive.read(&models).as_deref(), Some("claude-fable-5-2"));

        // More than the tail of tool output after a reply, read fresh: the
        // reply before it is out of reach, and nothing is guessed.
        let filler = format!(
            r#"{{"type":"user","message":{{"content":"{}"}}}}"#,
            "x".repeat(usize::try_from(TAIL).unwrap())
        );
        hive.append(&[filler]);
        assert_eq!(hive.read(&ReplyModels::default()), None);
        // The reader that followed it keeps the reply it saw.
        assert_eq!(hive.read(&models).as_deref(), Some("claude-fable-5-2"));
        hive.append(&[reply("claude-fable-5-2")]);
        assert_eq!(
            hive.read(&ReplyModels::default()).as_deref(),
            Some("claude-fable-5-2")
        );
    }

    #[test]
    fn a_link_in_place_of_the_transcript_is_not_followed() {
        let hive = Hive::new();
        let elsewhere = hive.home.path().join("elsewhere.jsonl");
        std::fs::write(&elsewhere, format!("{}\n", reply("claude-fable-5-2"))).unwrap();
        std::os::unix::fs::symlink(&elsewhere, hive.transcript()).unwrap();
        assert_eq!(hive.read(&ReplyModels::default()), None);
    }
}
