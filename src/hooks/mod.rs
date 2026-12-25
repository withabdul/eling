pub mod adapter;
mod handlers;
mod hermes;
pub mod process;
mod receipts;
pub mod transcript;
mod types;

#[cfg(test)]
mod tests;

pub use adapter::{dispatch_hook, HookDispatch, HookEventKind, HookHarness};
pub(crate) use handlers::resolve_hook_context;
pub use handlers::{
    handle_post_tool_use, handle_pre_invocation, handle_pre_invocation_with_decision,
    handle_session_start, handle_stop, resolve_scope_from_common,
};
pub use process::{spawn_detached_sleep, system_pid_alive};
#[cfg(test)]
use receipts::format_tool_receipt;
pub(crate) use transcript::read_transcript_delta;
pub use transcript::{
    ingest_transcript_delta, ingest_transcript_delta_with_author, sanitize_transcript_content,
    TranscriptEntry,
};
pub use types::{
    CommonHookInput, HookContext, PostToolUseInput, PreInvocationInput, PreInvocationOutput,
    RemoteHookInput, StopHookInput, StopHookOutput, SystemMessageBody, SystemMessageStep,
    ToolCallPayload,
};
