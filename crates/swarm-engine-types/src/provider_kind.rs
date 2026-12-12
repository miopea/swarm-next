use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    ClaudeCode,
    Codex,
    /// ALPHA. Its activity classifier is a literal glyph match against a TUI
    /// nobody here has watched redraw under load.
    ///
    /// The three below are grouped deliberately: what makes them alpha is not
    /// that the adapter is unfinished but that `provider_activity` cannot be
    /// trusted for them yet, and a wrong arm fails QUIETLY in both directions
    /// -- a worker busy forever, or resting mid-turn while delivery is deferred
    /// indefinitely. Neither is visible from the board.
    Gemini,
    /// ALPHA. See [`ProviderKind::Gemini`].
    Grok,
    /// ALPHA. See [`ProviderKind::Gemini`].
    OpenCode,
    /// A provider this build does not recognise, read back from storage.
    ///
    /// A provider is stored as a plain string with no CHECK constraint, so a
    /// Hive that rolls back to a release predating a provider will read a value
    /// it has never heard of. Without this the row fails to parse and, because
    /// the roster maps every profile through one query, ONE unreadable worker
    /// takes down the whole listing.
    ///
    /// Deliberately carries no payload. A `Box<str>` would preserve the unknown
    /// name for display, and would also cost `Copy` across every consumer and
    /// change the serialised shape. Losing the name is the cheaper loss.
    ///
    /// Only [`ProviderKind::from_stored`] produces this. `FromStr` stays strict
    /// so the API still refuses an unknown provider at worker creation, which is
    /// input validation and a different question from reading old data.
    Unsupported,
}

/// Executable discovery for the bounded set of bare interactive adapters.
/// Presence of this record is distinct from every executable being absent.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ExperimentalProviderAvailability {
    pub gemini: bool,
    pub grok: bool,
    pub opencode: bool,
}

impl ExperimentalProviderAvailability {
    #[must_use]
    pub const fn available(self, provider: ProviderKind) -> Option<bool> {
        match provider {
            ProviderKind::Gemini => Some(self.gemini),
            ProviderKind::Grok => Some(self.grok),
            ProviderKind::OpenCode => Some(self.opencode),
            _ => None,
        }
    }
}

impl ProviderKind {
    #[must_use]
    pub const fn is_experimental(self) -> bool {
        matches!(self, Self::Gemini | Self::Grok | Self::OpenCode)
    }

    /// Unrelated edits preserve an existing binding, even on an older engine.
    ///
    /// # Errors
    /// Rejects a new experimental binding without acknowledgement and positive
    /// executable evidence. This never grants unattended maturity.
    pub fn validate_experimental_binding(
        self,
        current: Option<Self>,
        acknowledged: bool,
        available: Option<bool>,
    ) -> Result<(), ExperimentalProviderAdmissionError> {
        if !self.is_experimental() || current == Some(self) {
            return Ok(());
        }
        if !acknowledged {
            return Err(ExperimentalProviderAdmissionError::AcknowledgementRequired);
        }
        match available {
            Some(true) => Ok(()),
            Some(false) => Err(ExperimentalProviderAdmissionError::Unavailable),
            None => Err(ExperimentalProviderAdmissionError::Unknown),
        }
    }

    /// Builder-owned Night Watch promotion list; availability is not approval.
    pub const NIGHT_WATCH_APPROVED: [Self; 2] = [Self::ClaudeCode, Self::Codex];

    #[must_use]
    pub fn night_watch_approved(self) -> bool {
        Self::NIGHT_WATCH_APPROVED.contains(&self)
    }

    /// Reads a stored provider, tolerating a value this build does not know.
    ///
    /// Use for anything coming OUT of the database. Use `from_str` for anything
    /// coming in from an operator or an API caller.
    #[must_use]
    pub fn from_stored(value: &str) -> Self {
        Self::from_str(value).unwrap_or(Self::Unsupported)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExperimentalProviderAdmissionError {
    AcknowledgementRequired,
    Unknown,
    Unavailable,
}

impl fmt::Display for ExperimentalProviderAdmissionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::AcknowledgementRequired => {
                "Explicitly acknowledge this experimental provider before selecting it"
            }
            Self::Unknown => {
                "The running worker engine could not confirm experimental provider availability"
            }
            Self::Unavailable => {
                "The experimental provider executable is unavailable to the running worker engine"
            }
        })
    }
}

impl std::error::Error for ExperimentalProviderAdmissionError {}

#[cfg(test)]
mod experimental_admission_tests {
    use super::*;

    #[test]
    fn experimental_binding_requires_both_acknowledgement_and_availability() {
        for provider in [
            ProviderKind::Gemini,
            ProviderKind::Grok,
            ProviderKind::OpenCode,
        ] {
            assert_eq!(
                provider.validate_experimental_binding(None, false, Some(true)),
                Err(ExperimentalProviderAdmissionError::AcknowledgementRequired)
            );
            assert_eq!(
                provider.validate_experimental_binding(None, true, None),
                Err(ExperimentalProviderAdmissionError::Unknown)
            );
            assert_eq!(
                provider.validate_experimental_binding(None, true, Some(false)),
                Err(ExperimentalProviderAdmissionError::Unavailable)
            );
            assert!(
                provider
                    .validate_experimental_binding(None, true, Some(true))
                    .is_ok()
            );
            assert!(!provider.night_watch_approved());
        }
    }

    #[test]
    fn unrelated_edits_preserve_binding_but_a_different_experimental_provider_requires_consent() {
        assert!(
            ProviderKind::Gemini
                .validate_experimental_binding(Some(ProviderKind::Gemini), false, None)
                .is_ok()
        );
        assert_eq!(
            ProviderKind::Grok.validate_experimental_binding(
                Some(ProviderKind::Gemini),
                false,
                Some(true)
            ),
            Err(ExperimentalProviderAdmissionError::AcknowledgementRequired)
        );
        for provider in [ProviderKind::ClaudeCode, ProviderKind::Codex] {
            assert!(
                provider
                    .validate_experimental_binding(None, false, None)
                    .is_ok()
            );
        }
    }
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ClaudeCode => "claude_code",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Grok => "grok",
            Self::OpenCode => "opencode",
            Self::Unsupported => "unsupported",
        })
    }
}

impl FromStr for ProviderKind {
    type Err = ParseProviderKindError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "claude_code" => Ok(Self::ClaudeCode),
            "codex" => Ok(Self::Codex),
            "gemini" => Ok(Self::Gemini),
            "grok" => Ok(Self::Grok),
            "opencode" => Ok(Self::OpenCode),
            _ => Err(ParseProviderKindError),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParseProviderKindError;

impl fmt::Display for ParseProviderKindError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("unknown provider kind")
    }
}

impl std::error::Error for ParseProviderKindError {}
