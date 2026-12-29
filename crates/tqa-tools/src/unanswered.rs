//! A call that was sent and never answered: whoever did it may have done it all the same. The model is told so, and told
//! to look first where it can, so that it doesn't book, file or press a thing twice (CORE-U-115, RT-I-127, RT-I-128).

/// What the model reads after the reason, in each of these cases.
pub const LOOK_FIRST: &str =
    "It may have been done all the same: look first, then decide whether to do it again.";

/// The same of a message whose sender has no tool to see whether it arrived. Told to look, it could take a report for sent
/// that never was; said twice does no harm if it says so.
const SAY_SO: &str =
    "It may have been sent all the same. If you send it again, say that it may be the second time.";

/// What the model reads of an open call of `name` where the tool does something outside the workspace, which no file there
/// shows afterwards; `None` for any other. A connector's tools, a tool server's and `computer` do, and those of our own that
/// tell somebody something: the gateway takes a repeat of one CALL as that call, but a model that calls again makes a new
/// one, and a message, a post or a helper is there twice.
#[must_use]
pub fn in_doubt(name: &str) -> Option<&'static str> {
    match name {
        // `channel_read` shows a post, and the lead's own list a helper.
        "computer" | "channel_post" | "start_member" => Some(LOOK_FIRST),
        "send_to_task" | "send_to_lead" | "ask_person" | "assign" | "ask_all" | "decide" => {
            Some(SAY_SO)
        }
        _ => tqa_types::split_mcp_tool_name(name).map(|_| LOOK_FIRST),
    }
}
