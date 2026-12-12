//! The permission prompts the operator lets pass without asking them (ADR
//! 0276).
//!
//! Each kind is off until the operator turns it on with their own credential.
//! Every other prompt asks a person, and is answered no when nobody answers
//! (ADR 0275).

/// One kind of prompt the operator may let pass.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PromptPassKind {
    /// Reading or listing an artifact, whoever made it.
    ArtifactReads,
    /// A command Claude's own check holds to be read-only.
    ReadOnlyCommands,
}

impl PromptPassKind {
    pub const ALL: [Self; 2] = [Self::ArtifactReads, Self::ReadOnlyCommands];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ArtifactReads => "artifact_reads",
            Self::ReadOnlyCommands => "read_only_commands",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }

    /// The kind a prompt is, from the name Swarm shows for it. A command is one
    /// only by its tool here: that it only reads is Claude's to say, and the
    /// worker's mod asks for no other.
    #[must_use]
    pub fn of_prompt(tool: &str) -> Option<Self> {
        match tool {
            "Artifact (read)" | "Artifact (list)" => Some(Self::ArtifactReads),
            "Bash" => Some(Self::ReadOnlyCommands),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PromptPassKind;

    #[test]
    fn only_reading_and_listing_artifacts_and_commands_have_a_kind() {
        use PromptPassKind::{ArtifactReads, ReadOnlyCommands};
        for (tool, kind) in [
            ("Artifact (read)", Some(ArtifactReads)),
            ("Artifact (list)", Some(ArtifactReads)),
            ("Bash", Some(ReadOnlyCommands)),
            // Which artifact action it is has to be known.
            ("Artifact", None),
            ("Artifact (publish)", None),
            ("Artifact (delete)", None),
            ("ArtifactData (get)", None),
            ("Write", None),
            ("AskUserQuestion", None),
            ("", None),
        ] {
            assert_eq!(PromptPassKind::of_prompt(tool), kind, "{tool}");
        }
        for kind in PromptPassKind::ALL {
            assert_eq!(PromptPassKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(PromptPassKind::parse("everything"), None);
    }
}
