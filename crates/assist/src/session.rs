//! One request from start to proposal: the run, the draft it edits and, when it is done, the
//! proposal waiting for the person. What a panel or a CLI keeps between frames.

use craft_mcp_server::Tools;

use crate::agent::{AppInfo, Ask, Outcome, Run, Status};
use crate::assistant::Assistant;
use crate::error::{AssistError, ErrorKind};
use crate::tools::Policy;
use crate::workspace::{Change, Proposal, Workspace, undo_label};

/// A request in progress, or finished with a proposal.
pub struct Session<D> {
    run: Run,
    draft: Option<D>,
    proposal: Option<Proposal<D>>,
    label: String,
    apply_small_edits: bool,
    status: Status,
}

/// What a poll found new.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    /// Still working, or nothing changed.
    Working,
    /// A tool call waits for [`Session::answer`].
    Approval,
    /// The run finished with edits: [`Session::proposal`] holds them.
    Proposal,
    /// The run finished with edits that were applied at once, as one undo step, because the
    /// person chose to apply small edits directly.
    Applied,
    /// The run finished with an answer and no edits.
    Answered,
    /// The run failed; any proposal from before is gone.
    Failed(AssistError),
    /// The person stopped it.
    Cancelled,
}

impl<D: Tools> Session<D> {
    /// Copies the open document and starts a request on it. `undo_prefix` is the app's
    /// translation of "Assistant", which names the undo step.
    pub fn start<W: Workspace<Draft = D>>(
        assistant: &Assistant,
        workspace: &mut W,
        app: AppInfo,
        policy: Policy,
        ask: &Ask,
        undo_prefix: &str,
    ) -> Result<Self, AssistError> {
        assistant.ready()?;
        let mut draft = workspace.draft().map_err(|e| AssistError::new(ErrorKind::Workspace, e))?;
        let run = assistant.start(app, policy, ask, &mut draft)?;
        Ok(Self::from_run(run, draft, undo_label(undo_prefix, &ask.prompt), assistant.settings.apply_small_edits))
    }

    /// A session over a run the caller built (tests, a CLI with its own limits).
    pub fn from_run(run: Run, draft: D, label: String, apply_small_edits: bool) -> Self {
        let status = Status::Working { text: String::new(), tool: None };
        Self { run, draft: Some(draft), proposal: None, label, apply_small_edits, status }
    }

    /// The run, for its provider label, tools and messages.
    pub fn run(&self) -> &Run {
        &self.run
    }

    /// The status of the last poll.
    pub fn status(&self) -> &Status {
        &self.status
    }

    /// True while the model works or a tool call waits for an answer.
    pub fn is_busy(&self) -> bool {
        matches!(self.status, Status::Working { .. } | Status::Approval(_))
    }

    /// The proposal waiting for the person.
    pub fn proposal(&self) -> Option<&Proposal<D>> {
        self.proposal.as_ref()
    }

    /// Advances the run. Call once a frame while [`Session::is_busy`]; `small` says whether the
    /// app counts `changes` as a small edit (spelling, formatting) that may skip the proposal bar.
    pub fn poll<W: Workspace<Draft = D>>(&mut self, workspace: &mut W, small: &dyn Fn(&[Change]) -> bool) -> Update {
        if !self.is_busy() {
            return Update::Working;
        }
        let Some(draft) = self.draft.as_mut() else {
            return Update::Working;
        };
        let status = self.run.poll(draft);
        self.status = status.clone();
        match status {
            Status::Working { .. } => Update::Working,
            Status::Approval(_) => Update::Approval,
            Status::Cancelled => Update::Cancelled,
            Status::Failed(e) => Update::Failed(e),
            Status::Done(outcome) => self.finish(workspace, &outcome, small),
        }
    }

    fn finish<W: Workspace<Draft = D>>(&mut self, workspace: &mut W, outcome: &Outcome, small: &dyn Fn(&[Change]) -> bool) -> Update {
        if !outcome.edited {
            return Update::Answered;
        }
        let Some(mut draft) = self.draft.take() else {
            return Update::Answered;
        };
        let changes = workspace.changes(&mut draft);
        if changes.is_empty() {
            self.draft = Some(draft);
            return Update::Answered;
        }
        if self.apply_small_edits && small(&changes) {
            return match workspace.accept(draft, &self.label) {
                Ok(()) => Update::Applied,
                Err(e) => Update::Failed(AssistError::new(ErrorKind::Workspace, e)),
            };
        }
        self.proposal = Some(Proposal { draft, changes, reply: outcome.reply.clone(), label: self.label.clone() });
        Update::Proposal
    }

    /// Answers the pending approval.
    pub fn answer(&mut self, allow: bool) {
        self.run.answer(allow);
    }

    /// Stops the run; the next poll reports [`Update::Cancelled`].
    pub fn stop(&mut self) {
        self.run.stop();
    }

    /// Applies the proposal as one undo step. Fails, changing nothing, when the app cannot merge it.
    pub fn accept<W: Workspace<Draft = D>>(&mut self, workspace: &mut W) -> Result<(), AssistError> {
        let proposal = self.proposal.take().ok_or_else(|| AssistError::new(ErrorKind::Workspace, "nothing to accept"))?;
        proposal.accept(workspace)
    }

    /// Drops the proposal; the document is unchanged.
    pub fn reject(&mut self) {
        self.proposal = None;
    }

    /// Asks a follow-up on the same draft ("make it shorter"), keeping the conversation. The
    /// proposal, if any, goes back to being the draft. Returns false while the run is busy.
    pub fn refine(&mut self, prompt: &str) -> bool {
        if self.is_busy() || !self.run.refine(prompt) {
            return false;
        }
        if let Some(p) = self.proposal.take() {
            self.draft = Some(p.draft);
        }
        if self.draft.is_none() {
            return false;
        }
        self.status = Status::Working { text: String::new(), tool: None };
        true
    }
}
