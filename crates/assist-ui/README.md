# craft-assist-ui

The parts of the built-in assistant a person sees, on egui. The logic is
[`craft-assist`](../assist/README.md); this crate draws it and reports what the person did.

| Part | What it is |
|---|---|
| `PromptBar` | one line at the selection: chips of exactly what is sent (each removable), "Whole document", where the text goes ("Local: …" / "Cloud: …"), Enter to ask, Esc to close |
| `AssistPanel` | the side panel: the conversation, streamed text, which command is running, Stop (button or Esc), the approval card, the proposal bar, the prompt bar |
| `proposal_bar` | Accept all (Ctrl+Enter, one undo step) · Reject · Next change (Alt+N) · Refine… |
| `approval_card` | "Allow this step?" for a command that replaces the document or touches files |
| `consent_card` | the first request to a remote provider: what is sent, the address, the provider's terms; Allow, use a local model, or not now |
| `SettingsSection` | "Built-in assistant" in Settings › AI: on/off, connections from presets, key field (straight to the key store), model, Check connection (off the UI thread), tool support, permission withdrawal, small-edit mode, monthly limit and use |
| `ChipState` | the built-in assistant's part of the suite's "AI" status chip |

## How an app uses it

```rust
let look = Look { tr: &|s| i18n.tr(s), palette: theme.assist_palette() };

// Each frame, with a running `craft_assist::Session` (if any):
let view = PanelView { destination: &dest, status: session.as_ref().map(|s| s.status()), proposal };
match panel.show(ui, &look, &view) {
    Some(PanelAction::Submit(ask)) => session = Some(Session::start(&assistant, &mut ws, app, policy, &ask, &tr("Assistant"))?),
    Some(PanelAction::Proposal(ProposalAction::AcceptAll)) => session.accept(&mut ws)?,
    Some(PanelAction::Stop) => session.stop(),
    _ => {}
}
```

Two things the host must do:

- **A distinct id per drawing.** The parts take their ids from the `Ui` they are given. A panel
  host that runs a panel's body more than once in a pass (to measure, then to draw) must give
  each run its own id scope, such as `ui.push_id(("assist", run_index), |ui| panel.show(ui, &look, &view))`,
  or egui reports an id clash.
- **The palette from the theme's tokens.** `Palette::from_visuals` only fits an app whose theme
  writes egui's `Visuals`. An app that keeps colours in its own tokens fills `Palette`'s fields
  from them, so every theme (dark, high contrast) applies.

The Settings › AI page (its frame, the "Outside assistant" section and the "AI" chip) is drawn
by the page's own crate, which calls `SettingsSection::show` for this section and saves the
settings when it returns true.

## Rules

- Every string goes through the app's translator with English as the key.
- Colours come from the app's palette; local or cloud, warnings and errors are also said in words.
- News away from the focus (an answer, a proposal, a saved key) is read out through a polite live
  region.
- A typed key is handed to the key store and the field is emptied; it is never kept or shown.
- Nothing here changes the document: the app applies a proposal through its own commands.
