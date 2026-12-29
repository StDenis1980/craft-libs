# craft-assist

The assistant built into the Craft apps. The person asks inside the app ("make this paragraph
more formal", "a formula for March sales"); the model answers by calling the same tools the app's
MCP server already offers outside assistants, on a copy of the document; the person sees the
result as a proposal and accepts it as one undo step, or rejects it.

## Parts

| Part | What it does |
|---|---|
| `provider` | `ChatProvider` with tool calls and streaming: `OpenAiCompat` (OpenAI, Mistral, OpenRouter, Google's OpenAI-compatible endpoint, Ollama, LM Studio) and `Anthropic` (Messages API). Both are pure over a `Transport`; `UreqTransport` is the real one. `ScriptedProvider` plays prepared turns for tests. |
| `agent` | `Run`: a state machine the app polls each frame. Model turns run on a worker thread; tool calls run on the caller's thread against the draft. Limits on turns, tool calls and result size; cancellation; follow-ups ("Refine…") on the same draft. |
| `tools` | The app's MCP tool definitions read as `ToolInfo` with their `Effect`, and the `Policy`: reading runs at once, editing runs on the draft, replacing the document or touching files asks, hidden tools (send, delete, publish) are never offered. |
| `workspace` | `Workspace` (the app's adapter: make a draft, describe the changes, accept as one undo step) and `Proposal`. |
| `session` | `Session`: one request from start to proposal for a panel or a CLI: the run, its draft, the proposal; refine on the same draft; small edits applied at once when the person chose that. |
| `settings` | Connections, presets, consent per connection and address, the monthly token ledger and limit, the settings file shared by every app, and `KeyStore` (`OsKeyring` with the `keyring` feature, `MemoryKeys` for tests). |
| `assistant` | `Assistant`: every check a request passes before anything is sent (on, connection chosen, consent, limit, key), the connection check and the tool-use probe (`Checker`, which runs off the UI thread and picks the first listed model when none is chosen). |

## Rules it keeps

- Nothing leaves the machine until the person has chosen a connection, and for a remote one
  agreed to send text to that address. A new address asks again.
- Only the context chips and what the offered tools return are sent. Without "whole document",
  only the reading tools the app marks as selection-only are offered.
- Text from the document and tool results is fenced and named as data in the system prompt.
- Keys are only in the key store, never in the settings file; error messages are scrubbed of them.
- No panics: a tool that panics becomes a failed call. No `unsafe`.

## Using it from an app

craft-assist and craft-assist-ui depend on no other craft-libs crate an app shares types with
(the tool table trait is declared here; craft-ai-core and craft-atomic stay internal), and
craft-assist-ui builds against the egui each app patches in. So an app takes them from one
revision of this repository whatever revision its other craft-libs crates pin:

```toml
craft-assist = { git = "https://github.com/StDenis1980/craft-libs", rev = "<rev>", features = ["keyring"] }
craft-assist-ui = { git = "https://github.com/StDenis1980/craft-libs", rev = "<rev>" }
```

1. Forward the draft's MCP table: `craft_assist::mcp_tools!(DraftTools, craft_mcp_server);`
   (the second argument is the path the app knows craft-mcp-server by). The check before each
   call is then the MCP server's own argument check.
2. Implement `Workspace` for the open document; its `Draft` is that table over a copy.
3. Build a `Policy` (hidden tools, selection-only reads).
4. `Session::start(&assistant, &mut workspace, app, policy, &ask, &tr("Assistant"))`, then
   `Session::poll` each frame; answer an approval with `Session::answer`.
5. On `Update::Proposal`, show the proposal bar; `Session::accept` applies it as one undo step,
   `reject` drops it, `refine` asks a follow-up on the same copy. Record usage with
   `Assistant::record_usage` and save the settings.

The panel, prompt bar, proposal bar and settings section are in `craft-assist-ui`.

## Platforms

Native targets. On `wasm32` it builds without HTTP, files or threads (runs are polled inline).
