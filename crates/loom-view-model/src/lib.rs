//! The client-side model of an agent's sessions, shared by the desktop and
//! mobile clients: a conversation built from session events, the files a
//! session changed, the rows of the codespace list with what their sessions
//! are doing, the labels for session settings, the colors that mark hosts,
//! and the forms in which to show tool calls. It knows nothing of any UI
//! toolkit; a client picks how it holds a conversation's images.

pub mod agent_settings;
pub mod changes;
pub mod codespace_list;
pub mod codespaces;
pub mod conversation;
pub mod host_colors;
pub mod jobs;
pub mod labels;
pub mod settings;
pub mod slash;
pub mod tool_details;
