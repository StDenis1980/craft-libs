//! Proposals: the assistant edits a copy of the document, the person sees the difference, and
//! accepting applies it as one undo step.
//!
//! An app adapter implements [`Workspace`] for its open document. [`Workspace::draft`] makes the
//! copy, whose tool table (an ordinary [`Tools`], usually the same one the app's MCP server uses)
//! the agent loop drives. When the run ends, [`Workspace::changes`] describes the difference for
//! the proposal bar, and [`Proposal::accept`] or [`Proposal::reject`] finishes it. Working on a
//! copy means no command has to learn a "proposal mode": rejecting just drops the copy.

use craft_mcp_server::Tools;

use crate::error::{AssistError, ErrorKind};

/// One change in a proposal, for the proposal bar and the screen reader.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// What changed, in the app's words ("Paragraph 3 rewritten", "B2:B40 formula").
    pub summary: String,
    /// Where, for the "next change" key: an app-defined locator such as `p:3` or `Sheet1!B2`.
    pub location: Option<String>,
}

/// The app's open document, as the assistant works on it.
pub trait Workspace {
    /// The copy the assistant edits, with the app's tool table over it.
    type Draft: Tools;

    /// Makes a copy of the open document with its current selection.
    fn draft(&mut self) -> Result<Self::Draft, String>;

    /// The difference between `draft` and the open document.
    fn changes(&mut self, draft: &mut Self::Draft) -> Vec<Change>;

    /// Applies `draft` to the open document as one undo step named `label` ("Assistant: …").
    /// Fails, changing nothing, when the document changed since the copy in a way the app cannot
    /// merge; the proposal bar then says so.
    fn accept(&mut self, draft: Self::Draft, label: &str) -> Result<(), String>;
}

/// A finished run's edits, waiting for the person.
pub struct Proposal<D> {
    /// The edited copy.
    pub draft: D,
    /// What changed.
    pub changes: Vec<Change>,
    /// The model's closing words.
    pub reply: String,
    /// The undo step's name.
    pub label: String,
}

impl<D> Proposal<D> {
    /// Applies the proposal to the document as one undo step.
    pub fn accept<W: Workspace<Draft = D>>(self, workspace: &mut W) -> Result<(), AssistError> {
        workspace.accept(self.draft, &self.label).map_err(|e| AssistError::new(ErrorKind::Workspace, e))
    }

    /// Drops the proposal; the document is unchanged.
    pub fn reject(self) {}
}

/// The undo step's name for a request: `prefix` (the app's translation of "Assistant"), a colon
/// and the first words of the prompt.
pub fn undo_label(prefix: &str, prompt: &str) -> String {
    const MAX_CHARS: usize = 40;
    let line = prompt.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let mut short: String = line.chars().take(MAX_CHARS).collect();
    if line.chars().count() > MAX_CHARS {
        short.push('…');
    }
    if short.is_empty() { prefix.to_string() } else { format!("{prefix}: {short}") }
}
