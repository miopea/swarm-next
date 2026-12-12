//! What the worker engine and the app both use (ADR 0277).
//!
//! The engine's build id covers this crate, so a change here is offered to the
//! operator as a worker engine update, which stops every worker once. Only what
//! the engine's own crates use belongs here. A rule about the board, a card or a
//! setting goes in `swarm-domain`, which passes everything here on.

mod claude_transcripts;
mod conversation_recovery;
mod conversation_selection;
mod native_interviews;
mod prompt_passes;
mod provider_kind;
mod terminal_control;
mod unanswered_prompts;

pub use claude_transcripts::{
    claude_conversations_newest_first, claude_project_directory, claude_project_slugs,
};
pub use conversation_recovery::*;
pub use conversation_selection::*;
pub use native_interviews::*;
pub use prompt_passes::*;
pub use provider_kind::*;
pub use terminal_control::*;
pub use unanswered_prompts::*;

/// An id of its own type, made in time order. The crate that uses this needs
/// `serde` and `uuid`.
#[macro_export]
macro_rules! domain_id {
    ($name:ident) => {
        #[derive(
            Clone, Copy, Debug, Eq, Hash, PartialEq, ::serde::Serialize, ::serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(::uuid::Uuid);

        impl $name {
            #[must_use]
            pub fn new() -> Self {
                Self(::uuid::Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                self.0.fmt(formatter)
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = ::uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                ::uuid::Uuid::parse_str(value).map(Self)
            }
        }
    };
}

domain_id!(PromptAnswerId);
domain_id!(OperatorSubmissionId);
domain_id!(FederationStewardTakeoverLeaseId);
domain_id!(ProviderConversationId);
domain_id!(ConversationRecoveryId);
domain_id!(PresenceDeviceId);
domain_id!(TerminalViewId);
domain_id!(WorkerSessionId);
