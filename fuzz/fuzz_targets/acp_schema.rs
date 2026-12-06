//! rs-rich-acp's typed messages, each read from arbitrary JSON, written
//! back, and shown (`Debug`, and a terminal request's command line).
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_acp::*;
use rich_fuzz::{MAX_PARSE_INPUT, text};
use serde_json::Value;

fn each<T: serde::de::DeserializeOwned + serde::Serialize + std::fmt::Debug>(
    value: &Value,
) -> Option<T> {
    let typed = T::deserialize(value).ok()?;
    serde_json::to_value(&typed).expect("a message read is written back");
    let _ = format!("{typed:?}");
    Some(typed)
}

fuzz_target!(|data: &[u8]| {
    let Ok(value) = serde_json::from_str::<Value>(&text(data, MAX_PARSE_INPUT)) else {
        return;
    };
    each::<InitializeResponse>(&value);
    each::<NewSessionResponse>(&value);
    each::<LoadSessionResponse>(&value);
    each::<PromptResponse>(&value);
    each::<AuthenticateResponse>(&value);
    each::<SessionNotification>(&value);
    each::<McpServer>(&value);
    each::<ContentBlock>(&value);
    each::<ToolCall>(&value);
    each::<ReadTextFileRequest>(&value);
    each::<WriteTextFileRequest>(&value);
    each::<TerminalRequest>(&value);
    each::<RpcError>(&value).map(|error| error.to_string());
    if let Some(update) = each::<ToolCallUpdate>(&value) {
        ToolCall::from_update(&update).apply(&update);
    }
    if let Some(request) = each::<RequestPermissionRequest>(&value) {
        let _ = request.option(&PermissionOptionKind::AllowOnce);
    }
    if let Some(request) = each::<CreateTerminalRequest>(&value) {
        let _ = request.command_line();
    }
});
