//! Swarm's own skills, handed to each Claude worker it starts (ADR 0191), and
//! its standing brief, handed again to a resumed conversation (ADR 0194).
//!
//! The text is compiled into the API, so editing a skill ships with the API
//! alone and never needs a worker engine update. Before each start the API
//! writes the skills a worker is offered and its brief into `<worker>.skills`,
//! beside its MCP config, as a plugin named `swarm`. The terminal host loads
//! that folder with `--plugin-dir` once it holds the plugin's manifest.
//!
//! Each skill keeps to 60 lines at 80-column wrap, and the detail it leaves
//! out is in a `README.md` beside it, which a session reads only when it opens
//! it (ADR 0199).

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    Json,
    extract::{Path as RoutePath, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use swarm_domain::WorkerRole;
use swarm_persistence::SkillsOffNow;

use super::{ApiError, AppState, authorize, task_store, task_store_error, unix_timestamp};

/// The placeholder a skill's text uses for the name its worker's MCP config
/// gives Swarm's server, so its `allowed-tools` name the tools that session
/// actually has.
const SERVER_PLACEHOLDER: &str = "{{SWARM_SERVER}}";

/// The placeholder `coordinate`'s README uses for Queen's procedures. They are
/// written from the same text each review's prompt carries, so the two cannot
/// drift (ADR 0192, ADR 0199).
const QUEEN_PROCEDURES_PLACEHOLDER: &str = "{{QUEEN_PROCEDURES}}";

/// The file beside each `SKILL.md` that holds what the skill leaves out
/// (ADR 0199).
const README_FILE: &str = "README.md";

/// One of Swarm's skills.
pub(crate) struct WorkerSkill {
    /// The skill's name, as its `SKILL.md` declares it and `/` invokes it.
    pub(crate) name: &'static str,
    /// What it is for, in the operator's words, for Settings.
    pub(crate) summary: &'static str,
    /// The roles it is offered to.
    pub(crate) roles: &'static [WorkerRole],
    text: &'static str,
    /// The detail and the cases behind the skill, written beside it as
    /// `README.md` (ADR 0199).
    readme: &'static str,
}

/// Every skill Swarm ships, in the order Settings lists them.
pub(crate) const WORKER_SKILLS: &[WorkerSkill] = &[
    WorkerSkill {
        name: "task",
        summary: "Files work raised in the middle of other work to the board as a draft, so the ask survives and the current work carries on.",
        roles: &[WorkerRole::Queen, WorkerRole::Worker],
        text: include_str!("../skills/task/SKILL.md"),
        readme: include_str!("../skills/task/README.md"),
    },
    // Queen does not commit work, so the checkpoint is not hers.
    WorkerSkill {
        name: "swarm-checkpoint",
        summary: "Runs the project's checks, then commits only what the worker changed, or commits nothing and says what failed.",
        roles: &[WorkerRole::Worker],
        text: include_str!("../skills/swarm-checkpoint/SKILL.md"),
        readme: include_str!("../skills/swarm-checkpoint/README.md"),
    },
    // Queen's procedures outside a review: her brief keeps only her rules.
    WorkerSkill {
        name: "coordinate",
        summary: "Queen's procedures for triaging, routing and recovering work when she is not in a review, the same ones each review's prompt carries.",
        roles: &[WorkerRole::Queen],
        text: include_str!("../skills/coordinate/SKILL.md"),
        readme: include_str!("../skills/coordinate/README.md"),
    },
    // Queen routes and reviews; checking a task before building it is a
    // worker's step.
    WorkerSkill {
        name: "verify-premise",
        summary: "Checks a task's claims against live state before building, so work already done or resting on something no longer true is found in minutes.",
        roles: &[WorkerRole::Worker],
        text: include_str!("../skills/verify-premise/SKILL.md"),
        readme: include_str!("../skills/verify-premise/README.md"),
    },
    WorkerSkill {
        name: "decisions",
        summary: "Writes decision requests whose every option can be defended, and cites a decision only for what the operator decided.",
        roles: &[WorkerRole::Queen, WorkerRole::Worker],
        text: include_str!("../skills/decisions/SKILL.md"),
        readme: include_str!("../skills/decisions/README.md"),
    },
    WorkerSkill {
        name: "report-a-finding",
        summary: "Makes a reported finding checkable by its reader, and rules out the ways a session's own view fakes an absence.",
        roles: &[WorkerRole::Queen, WorkerRole::Worker],
        text: include_str!("../skills/report-a-finding/SKILL.md"),
        readme: include_str!("../skills/report-a-finding/README.md"),
    },
];

fn find(name: &str) -> Option<&'static WorkerSkill> {
    WORKER_SKILLS.iter().find(|skill| skill.name == name)
}

/// The skills a role is offered while the named ones are off.
pub(crate) fn offered(role: WorkerRole, off: &BTreeSet<String>) -> Vec<&'static WorkerSkill> {
    WORKER_SKILLS
        .iter()
        .filter(|skill| skill.roles.contains(&role) && !off.contains(skill.name))
        .collect()
}

/// The skills a role serves that are off, sorted and joined by commas: what a
/// launch records and what the restart check compares (ADR 0132).
pub(crate) fn off_for(role: WorkerRole, off: &BTreeSet<String>) -> String {
    let mut names: Vec<&str> = WORKER_SKILLS
        .iter()
        .filter(|skill| skill.roles.contains(&role) && off.contains(skill.name))
        .map(|skill| skill.name)
        .collect();
    names.sort_unstable();
    names.join(",")
}

/// [`off_for`] for each role.
pub(crate) fn skills_off_now(off: &BTreeSet<String>) -> SkillsOffNow {
    SkillsOffNow {
        queen: off_for(WorkerRole::Queen, off),
        worker: off_for(WorkerRole::Worker, off),
    }
}

/// The file in the plugin that a resumed conversation is handed (ADR 0194).
const RESUME_BRIEF_FILE: &str = "brief.md";

/// Writes the `swarm` plugin at `folder` for one worker's start: the skills it
/// is offered, naming Swarm's tools under `server`, and `brief`, its role's
/// standing brief as it stands now, with the hook that hands it to a resumed
/// conversation (ADR 0194). A skill no longer offered is removed, so it never
/// outlives the choice that turned it off. The folder is written even when no
/// skill is offered, because the brief is not a skill the operator turns off.
///
/// Each file is replaced whole, and the manifest is written last, so a
/// folder seen without one is a first write still under way: the terminal
/// host loads only a folder that has it.
///
/// A rewrite that fails removes the folder. Left half rewritten, it could
/// still hold a skill the operator turned off, behind the manifest an earlier
/// start wrote, and the worker would start with it while its launch records
/// nothing about skills.
///
/// # Errors
/// Returns the first file that could not be written or removed.
pub(crate) fn write_swarm_plugin(
    folder: &Path,
    skills: &[&WorkerSkill],
    server: &str,
    brief: &str,
) -> std::io::Result<()> {
    write_plugin(folder, skills, server, brief).inspect_err(|_| {
        if let Err(error) = remove_folder(folder) {
            tracing::warn!(%error, "could not remove a plugin folder Swarm failed to rewrite");
        }
    })
}

fn remove_folder(folder: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(folder) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn write_plugin(
    folder: &Path,
    skills: &[&WorkerSkill],
    server: &str,
    brief: &str,
) -> std::io::Result<()> {
    let skills_root = folder.join("skills");
    private_directory(&skills_root)?;
    // Bounded by the skills Swarm ships: a folder holds no others.
    for entry in std::fs::read_dir(&skills_root)? {
        let entry = entry?;
        let kept = entry
            .file_name()
            .to_str()
            .is_some_and(|name| skills.iter().any(|skill| skill.name == name));
        if !kept {
            std::fs::remove_dir_all(entry.path())?;
        }
    }
    for skill in skills {
        let directory = skills_root.join(skill.name);
        private_directory(&directory)?;
        let text = skill_text(skill, server);
        crate::agent::write_private_atomic(&directory.join("SKILL.md"), text.as_bytes())?;
        let readme = readme_text(skill, server);
        crate::agent::write_private_atomic(&directory.join(README_FILE), readme.as_bytes())?;
    }
    crate::agent::write_private_atomic(
        &folder.join(RESUME_BRIEF_FILE),
        resume_brief(server, brief).as_bytes(),
    )?;
    let hooks_directory = folder.join("hooks");
    private_directory(&hooks_directory)?;
    crate::agent::write_private_atomic(
        &hooks_directory.join("hooks.json"),
        resume_hooks().as_bytes(),
    )?;
    let manifest = serde_json::json!({
        "name": "swarm",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Swarm's own skills for this session, and its brief for a resumed conversation.",
    })
    .to_string();
    let manifest_directory = folder.join(".claude-plugin");
    private_directory(&manifest_directory)?;
    crate::agent::write_private_atomic(&manifest_directory.join("plugin.json"), manifest.as_bytes())
}

/// What a resumed conversation is handed: the brief as it stands now, and
/// why it is handed again (ADR 0194). Claude Code keeps a server's
/// instructions per server name, so a conversation resumed after the brief
/// changed still holds the text it was first given until it is compacted.
fn resume_brief(server: &str, brief: &str) -> String {
    format!(
        "SWARM'S BRIEF AT THIS START. This conversation was resumed, and a resumed \
         conversation keeps the {server} server instructions it was first given until it \
         is next compacted. This is that brief as it stands now. Where it differs from \
         earlier {server} instructions in this conversation, this one holds.\n\n{brief}\n"
    )
}

/// The hook that prints [`RESUME_BRIEF_FILE`] when a conversation is resumed.
/// Claude Code starts `--resume` and `--continue` alike with source `resume`
/// and gives the model what the hook prints. A new conversation is not
/// matched: it receives the brief from the server when it connects.
fn resume_hooks() -> String {
    serde_json::json!({
        "hooks": {
            "SessionStart": [{
                "matcher": "resume",
                "hooks": [{
                    "type": "command",
                    "command": format!("cat \"${{CLAUDE_PLUGIN_ROOT}}/{RESUME_BRIEF_FILE}\""),
                }],
            }],
        },
    })
    .to_string()
}

/// A skill's text as its worker receives it: tools named under that worker's
/// server.
fn skill_text(skill: &WorkerSkill, server: &str) -> String {
    rendered(skill.text, server)
}

/// A skill's README as its worker receives it: tools named under that
/// worker's server, and Queen's procedures written in where `coordinate`'s
/// asks.
fn readme_text(skill: &WorkerSkill, server: &str) -> String {
    rendered(skill.readme, server)
}

fn rendered(text: &str, server: &str) -> String {
    text.replace(SERVER_PLACEHOLDER, server).replace(
        QUEEN_PROCEDURES_PLACEHOLDER,
        &crate::agent::QUEEN_PROCEDURES.join("\n\n"),
    )
}

/// Every Swarm tool a skill's text or its README names, as a session reads
/// it: bare, or under its server's `mcp__` prefix.
#[cfg(test)]
pub(crate) fn tools_named(skill: &WorkerSkill) -> BTreeSet<String> {
    [skill_text(skill, "swarm"), readme_text(skill, "swarm")]
        .join("\n")
        .split(|c: char| !(c.is_ascii_lowercase() || c == '_'))
        .filter_map(|word| word.rsplit("__").next())
        .filter(|word| word.starts_with("swarm_"))
        .map(str::to_owned)
        .collect()
}

fn private_directory(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
}

/// Where one worker's skills folder lives: `<worker>.skills` beside its MCP
/// config, the path the terminal host derives.
pub(crate) fn skills_folder(config: &Path) -> PathBuf {
    config.with_extension(swarm_terminal::SKILLS_PLUGIN_EXTENSION)
}

#[derive(Serialize)]
struct WorkerSkillView {
    name: &'static str,
    summary: &'static str,
    roles: Vec<&'static str>,
    enabled: bool,
}

#[derive(Serialize)]
struct WorkerSkillsView {
    skills: Vec<WorkerSkillView>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetWorkerSkillRequest {
    enabled: bool,
}

fn skills_view(off: &BTreeSet<String>) -> Response {
    let skills = WORKER_SKILLS
        .iter()
        .map(|skill| WorkerSkillView {
            name: skill.name,
            summary: skill.summary,
            roles: skill
                .roles
                .iter()
                .map(|role| match role {
                    WorkerRole::Queen => "queen",
                    WorkerRole::Worker => "worker",
                })
                .collect(),
            enabled: !off.contains(skill.name),
        })
        .collect();
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(WorkerSkillsView { skills }),
    )
        .into_response()
}

/// Swarm's skills, who each serves, and which the operator turned off.
pub(super) async fn worker_skills(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    authorize(&state, &headers)?;
    let off = task_store(&state)?
        .disabled_worker_skills()
        .map_err(|error| task_store_error(&error))?;
    Ok(skills_view(&off))
}

/// The operator turning one of Swarm's skills on or off for the whole Hive.
/// It needs the operator's own credential, like every other choice about what
/// a worker is given.
pub(super) async fn set_worker_skill(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    RoutePath(name): RoutePath<String>,
    Json(request): Json<SetWorkerSkillRequest>,
) -> Result<Response, ApiError> {
    crate::auth::authorize_operator_credential(&state, &headers)?;
    let Some(skill) = find(&name) else {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "unknown_skill",
            "Swarm has no skill by that name",
        ));
    };
    let store = task_store(&state)?;
    store
        .set_worker_skill_enabled(skill.name, request.enabled, unix_timestamp())
        .map_err(|error| task_store_error(&error))?;
    state.control_room_notify.notify_waiters();
    let off = store
        .disabled_worker_skills()
        .map_err(|error| task_store_error(&error))?;
    Ok(skills_view(&off))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(skills: &[&WorkerSkill]) -> Vec<&'static str> {
        skills.iter().map(|skill| skill.name).collect()
    }

    /// Every skill's text declares the name Swarm offers it under. Claude
    /// loads a skill by its folder and its frontmatter, so a mismatch would
    /// offer one skill under two names.
    #[test]
    fn each_skill_declares_the_name_it_is_offered_under() {
        for skill in WORKER_SKILLS {
            assert!(
                skill
                    .text
                    .starts_with(&format!("---\nname: {}\n", skill.name)),
                "{} must open with its own name",
                skill.name
            );
        }
    }

    #[test]
    fn queen_is_offered_only_the_skills_that_serve_her() {
        let none = BTreeSet::new();
        assert_eq!(
            names(&offered(WorkerRole::Queen, &none)),
            ["task", "coordinate", "decisions", "report-a-finding"]
        );
        assert_eq!(
            names(&offered(WorkerRole::Worker, &none)),
            [
                "task",
                "swarm-checkpoint",
                "verify-premise",
                "decisions",
                "report-a-finding"
            ]
        );
    }

    /// ADR 0192, ADR 0199: Queen's procedures left her brief for
    /// `coordinate`, whose README is written from the same text each review's
    /// prompt carries, whole. The skill itself indexes them, one line each.
    #[test]
    fn queens_coordinate_skill_holds_every_procedure_her_brief_left_out() {
        let directory = tempfile::tempdir().unwrap();
        let folder = skills_folder(&directory.path().join("queen.json"));
        write_swarm_plugin(
            &folder,
            &offered(WorkerRole::Queen, &BTreeSet::new()),
            "swarm",
            "A brief.",
        )
        .unwrap();

        let skill = std::fs::read_to_string(folder.join("skills/coordinate/SKILL.md")).unwrap();
        let readme = std::fs::read_to_string(folder.join("skills/coordinate/README.md")).unwrap();
        let index = skill.to_lowercase();
        for procedure in crate::agent::QUEEN_PROCEDURES {
            assert!(readme.contains(procedure), "missing: {procedure}");
            // The index names each procedure by its heading, so a procedure
            // added or renamed without its index line fails here.
            let heading = procedure
                .split_once(". ")
                .map_or(procedure, |(heading, _)| heading)
                .to_lowercase();
            assert!(
                index.contains(&format!("**{heading}:**")),
                "the index misses {heading}: {skill}"
            );
        }
        assert_eq!(
            skill.matches("\n- **").count(),
            crate::agent::QUEEN_PROCEDURES.len(),
            "{skill}"
        );
        for text in [&skill, &readme] {
            assert!(!text.contains(QUEEN_PROCEDURES_PLACEHOLDER), "{text}");
        }
        assert!(
            readme.contains("nothing below widens what you may do"),
            "{readme}"
        );
        assert!(
            skill.contains("nothing in them widens what you may do"),
            "{skill}"
        );
        assert!(!folder.join("skills/swarm-checkpoint").exists());
    }

    /// Lines as the operator's budget counts them: at 80-column wrap, so a
    /// 200-character line counts 3, and a blank line counts none.
    fn wrapped_lines(text: &str) -> usize {
        text.lines()
            .map(|line| line.chars().count().div_ceil(80))
            .sum()
    }

    /// ADR 0199: each skill, as Queen or a worker receives it, keeps to the
    /// 60 lines the operator set for every shared skill, and names the README
    /// that holds what it leaves out.
    #[test]
    fn each_skill_keeps_to_sixty_lines_and_names_its_readme() {
        const BUDGET: usize = 60;
        // The count measures: a long line counts by its wrap, a blank by
        // nothing, and coordinate with Queen's procedures written into it,
        // as it was before ADR 0199, is over.
        assert_eq!(wrapped_lines(&format!("{}\n\nx", "a".repeat(200))), 4);
        assert!(wrapped_lines(&crate::agent::QUEEN_PROCEDURES.join("\n\n")) > BUDGET);

        for skill in WORKER_SKILLS {
            let text = skill_text(skill, "swarm-next");
            let lines = wrapped_lines(&text);
            assert!(
                lines <= BUDGET,
                "{} is {lines} lines; what it leaves out belongs in its {README_FILE}",
                skill.name
            );
            assert!(
                text.contains(README_FILE),
                "{} must name its {README_FILE}",
                skill.name
            );
            let readme = readme_text(skill, "swarm-next");
            assert!(readme.starts_with("# "), "{}: {readme}", skill.name);
            for written in [&text, &readme] {
                assert!(!written.contains("{{"), "{}: {written}", skill.name);
            }
        }
    }

    /// ADR 0191: a skill the operator turned off is left out, and it is
    /// counted only against the roles it serves.
    #[test]
    fn a_skill_turned_off_is_left_out_and_counted_only_where_it_serves() {
        let off = BTreeSet::from(["swarm-checkpoint".to_owned()]);
        assert_eq!(
            names(&offered(WorkerRole::Worker, &off)),
            ["task", "verify-premise", "decisions", "report-a-finding"]
        );
        assert_eq!(
            skills_off_now(&off),
            SkillsOffNow {
                queen: String::new(),
                worker: "swarm-checkpoint".to_owned(),
            }
        );
        let both = BTreeSet::from(["task".to_owned(), "swarm-checkpoint".to_owned()]);
        assert_eq!(off_for(WorkerRole::Worker, &both), "swarm-checkpoint,task");
    }

    /// The folder Claude loads: a manifest, and each offered skill with
    /// Swarm's tools named under the server this worker's config uses.
    #[test]
    fn the_written_folder_is_a_plugin_holding_the_offered_skills() {
        let directory = tempfile::tempdir().unwrap();
        let folder = skills_folder(&directory.path().join("worker.json"));
        assert!(folder.ends_with("worker.skills"));

        write_swarm_plugin(
            &folder,
            &offered(WorkerRole::Worker, &BTreeSet::new()),
            "swarm",
            "A brief.",
        )
        .unwrap();

        let manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(folder.join(".claude-plugin/plugin.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["name"], "swarm");
        let task = std::fs::read_to_string(folder.join("skills/task/SKILL.md")).unwrap();
        assert!(
            task.contains("  - mcp__swarm__swarm_create_task\n"),
            "{task}"
        );
        assert!(!task.contains(SERVER_PLACEHOLDER), "{task}");
        assert!(folder.join("skills/swarm-checkpoint/SKILL.md").is_file());
        for skill in [
            "task",
            "swarm-checkpoint",
            "verify-premise",
            "decisions",
            "report-a-finding",
        ] {
            let readme =
                std::fs::read_to_string(folder.join(format!("skills/{skill}/{README_FILE}")))
                    .unwrap();
            assert!(readme.starts_with("# "), "{skill}: {readme}");
        }
    }

    /// A skill turned off since the last start leaves the folder. A worker
    /// offered none still has the plugin, holding no skill and its brief,
    /// because the brief is not the operator's to turn off (ADR 0194).
    #[test]
    fn a_rewrite_removes_what_is_no_longer_offered() {
        let directory = tempfile::tempdir().unwrap();
        let folder = skills_folder(&directory.path().join("worker.json"));
        write_swarm_plugin(
            &folder,
            &offered(WorkerRole::Worker, &BTreeSet::new()),
            "swarm",
            "A brief.",
        )
        .unwrap();

        let off = BTreeSet::from(["swarm-checkpoint".to_owned()]);
        write_swarm_plugin(
            &folder,
            &offered(WorkerRole::Worker, &off),
            "swarm-next",
            "A brief.",
        )
        .unwrap();
        assert!(!folder.join("skills/swarm-checkpoint").exists());
        let task = std::fs::read_to_string(folder.join("skills/task/SKILL.md")).unwrap();
        assert!(
            task.contains("  - mcp__swarm-next__swarm_create_task\n"),
            "{task}"
        );

        write_swarm_plugin(&folder, &[], "swarm", "A brief.").unwrap();
        assert!(folder.join(".claude-plugin/plugin.json").is_file());
        assert_eq!(std::fs::read_dir(folder.join("skills")).unwrap().count(), 0);
        assert!(folder.join(RESUME_BRIEF_FILE).is_file());
        assert!(folder.join("hooks/hooks.json").is_file());
    }

    /// ⚠️ ADR 0194. A conversation resumed after a reload keeps the brief it
    /// was first given until it is compacted, so the plugin's hook prints the
    /// brief as it stands at this start, and only for a resumed conversation.
    /// Run as Claude Code runs it: the hook's command, in a shell, with the
    /// plugin's folder as `CLAUDE_PLUGIN_ROOT`.
    #[test]
    fn a_resumed_conversation_is_handed_the_brief_as_it_stands_now() {
        let directory = tempfile::tempdir().unwrap();
        let folder = skills_folder(&directory.path().join("it's a worker.json"));
        let offer = offered(WorkerRole::Worker, &BTreeSet::new());
        write_swarm_plugin(&folder, &offer, "swarm", "The brief before the reload.").unwrap();
        write_swarm_plugin(&folder, &offer, "swarm-next", "The brief after it.").unwrap();

        let hooks: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(folder.join("hooks/hooks.json")).unwrap(),
        )
        .unwrap();
        let events = hooks["hooks"].as_object().unwrap();
        assert_eq!(events.keys().collect::<Vec<_>>(), ["SessionStart"]);
        let start = &hooks["hooks"]["SessionStart"];
        assert_eq!(start.as_array().unwrap().len(), 1);
        assert_eq!(start[0]["matcher"], "resume");
        let command = start[0]["hooks"][0]["command"].as_str().unwrap();

        let printed = std::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .env("CLAUDE_PLUGIN_ROOT", &folder)
            .output()
            .unwrap();
        assert!(printed.status.success(), "{printed:?}");
        let printed = String::from_utf8(printed.stdout).unwrap();
        assert_eq!(printed, resume_brief("swarm-next", "The brief after it."));
        assert!(printed.ends_with("\n\nThe brief after it.\n"), "{printed}");
        assert!(!printed.contains("before the reload"), "{printed}");
        assert!(
            printed.contains("Where it differs from earlier swarm-next instructions"),
            "{printed}"
        );
    }

    /// A rewrite that fails part way leaves no folder, so the skill the
    /// operator just turned off is not loaded behind the old manifest.
    #[test]
    fn a_rewrite_that_fails_leaves_no_folder_behind() {
        let directory = tempfile::tempdir().unwrap();
        let folder = skills_folder(&directory.path().join("worker.json"));
        write_swarm_plugin(
            &folder,
            &offered(WorkerRole::Worker, &BTreeSet::new()),
            "swarm",
            "A brief.",
        )
        .unwrap();
        // The task skill's folder is now a file, so it cannot be rewritten.
        std::fs::remove_dir_all(folder.join("skills/task")).unwrap();
        std::fs::write(folder.join("skills/task"), "").unwrap();

        let off = BTreeSet::from(["swarm-checkpoint".to_owned()]);
        assert!(
            write_swarm_plugin(
                &folder,
                &offered(WorkerRole::Worker, &off),
                "swarm",
                "A brief."
            )
            .is_err()
        );
        assert!(!folder.exists());
    }
}
