//! Command system: prompt kinds and state container.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Different kinds of commands the supports
pub enum CommandKind {
  Rename,
  SaveAs,
  GotoLine,
  Find,
  Replace,
  TabWidth,
  Encoding,
}

#[derive(Clone, Debug)]
// State of an active command prompt
pub struct CommandState {
  pub prompt: String,    // The prompt text to display
  pub input: String,     // Current user input
  pub kind: CommandKind, // Which command is active
}
