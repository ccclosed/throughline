<h1 align="center">throughline</h1>

<p align="center">
  <b>A fast, native Agent Trace Viewer for AI coding-agent sessions.</b><br>
  Claude Code · OpenCode · Codex CLI
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img alt="Rust 2024" src="https://img.shields.io/badge/rust-2024-ed6b32?logo=rust&logoColor=white"></a>
  <a href="https://github.com/zed-industries/gpui"><img alt="GPUI" src="https://img.shields.io/badge/UI-GPUI-61afef"></a>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-98c379"></a>
  <img alt="Platform" src="https://img.shields.io/badge/platform-Linux%20%7C%20macOS%20%7C%20Windows-abb2bf">
</p>

---

**throughline** (noun): the central line of development that runs through a story.

Point it at a session log from Claude Code, OpenCode or Codex CLI and see the whole agent run
as an interactive tree: every prompt, thought, tool call, subagent and file diff, with token
and cost accounting per step. It is written in Rust on top of [GPUI](https://github.com/zed-industries/gpui),
the GPU-accelerated UI framework behind Zed - no Electron, no browser, no web runtime.

## Demo

![Throughline desktop workspace showing a trace and file diff](docs/workspace.png)

The desktop preview uses sample data and the GPUI test layout. Fonts and window
decorations vary by platform.

### Terminal demo

![throughline demo](docs/demo.gif)

▶ **[Full-quality MP4](docs/demo.mp4)** - a real run of the CLI against the bundled Claude Code
fixture, followed by the test suite. (The GPUI window itself needs a desktop display, so the
recording shows the headless output of the same binary.)

## Features

- **One model, three agents.** Claude Code JSONL, OpenCode SQLite/JSON stores and Codex CLI /
  generic OpenAI Responses JSONL all normalize into the same `Session` / `TraceEvent` tree.
- **Virtualized timeline.** Variable-height rows in a GPUI `list`, so sessions with 2000+ steps
  and 50 MB logs stay smooth. Parsing, diffing and disk I/O run off the UI thread.
- **Subagent hierarchy.** Tool results nest under their calls, sidechains nest under the task
  that spawned them, and OpenCode child sessions become subagent nodes.
- **Token & cost analytics.** Input/output/cache-read/cache-write tokens, cache hit rate,
  per-step token and latency bars, and an approximate USD cost from a pricing table.
- **File diffs.** Unified and side-by-side views with syntax highlighting, generated from
  edit/write/patch payloads (or an agent-provided patch).
- **Live follow.** `notify` watches the session file and streams updated snapshots into the UI.
- **Report export.** `--headless` prints a terminal summary, `--json` a machine-readable
  dump, and `--markdown` a self-contained report (summary table, timeline, tool usage and
  file diffs) ready to paste into an issue or PR.
- **MCP server.** Give an LLM read-only access to a selected trace over stdio with `--mcp`.
- **Keyboard-first.** Vim-style navigation, filters and inspector tabs, with full mouse support.

## Exploring a trace

The session sidebar breaks down token usage and links to prompts, subagents, file
changes and errors. Select a prompt to jump to that turn. Select a file to open its
diff, even when a single tool call changed several files.

Use **All tools** to filter the timeline by a tool recorded in this session. Counts
include both calls and their results. Combine a tool with search or **Errors** and
use **Clear filters** to return to the full trace.

On smaller screens the timeline takes priority. Use the two panel buttons at the
top right to switch views. Press `z` to give a long diff the full window. **Copy**
copies the complete contents of the current tab, including lines beyond the preview.

## Supported inputs

| Agent | Path / format | Notes |
| --- | --- | --- |
| Claude Code | `~/.claude/projects/**/*.jsonl` | `message`, `tool_use`, `tool_result`, `thinking`, usage, sidechains, `toolUseResult` patches |
| OpenCode | `~/.local/share/opencode/opencode.db` | `session_v2` / `session_message` / `session_part`, older `session`/`message`/`part`, JSON storage tree, JSON exports |
| Codex CLI | `~/.codex/sessions/**/*.jsonl` | `session_meta`, `turn_context`, `response_item`, `event_msg`, token counts, `apply_patch` |
| Generic | OpenAI Responses JSON / JSONL | response objects with `output` items and `usage` |

Use `--session <id-or-slug>` when a store contains multiple sessions. Formats are
auto-detected; no flag is needed to pick an agent.

## Install with curl

Prebuilt binaries for Linux, macOS and Windows are attached to
[the latest release](https://github.com/ccclosed/throughline/releases/latest) - no toolchain
needed.

```bash
# Linux x86_64
mkdir -p ~/.local/bin
curl -fsSL https://github.com/ccclosed/throughline/releases/latest/download/throughline-linux-x86_64.tar.gz \
  | tar -xzO ./throughline > ~/.local/bin/throughline
chmod +x ~/.local/bin/throughline

# macOS (Apple Silicon)
mkdir -p ~/.local/bin
curl -fsSL https://github.com/ccclosed/throughline/releases/latest/download/throughline-macos-arm64.tar.gz \
  | tar -xzO ./throughline > ~/.local/bin/throughline
chmod +x ~/.local/bin/throughline
```

Windows (PowerShell):

```powershell
Invoke-WebRequest https://github.com/ccclosed/throughline/releases/latest/download/throughline-windows-x86_64.zip -OutFile throughline.zip
Expand-Archive throughline.zip -DestinationPath .
```

Make sure `~/.local/bin` is on your `PATH`.

## Build

Requires a recent stable Rust toolchain (edition 2024) and, on Linux, the GPUI desktop
dependencies: Wayland/X11 headers, Vulkan (or GLES), xkbcommon, fontconfig and freetype,
plus a C compiler for the bundled SQLite.

```bash
# Ubuntu/Debian - names vary by distro
sudo apt install build-essential pkg-config clang libssl-dev \
  libwayland-dev libxkbcommon-dev libx11-xcb-dev libxcb1-dev \
  libvulkan-dev libfontconfig1-dev libfreetype6-dev

cargo build --release
./target/release/throughline --help
```

GPUI targets Linux, macOS and Windows. The core (model, parsers, watcher, CLI) is portable
and builds anywhere Rust does - including headless machines and Termux. When no GPUI
backend is available, `throughline` automatically falls back to headless output.

## Usage

```bash
# Open the GUI on a Claude Code session
throughline ~/.claude/projects/my-project/0f3a….jsonl

# OpenCode database - newest session, or a specific one
throughline ~/.local/share/opencode/opencode.db
throughline ~/.local/share/opencode/opencode.db --session ses_da8bd2bc2ffe…

# Codex CLI session
throughline ~/.codex/sessions/2026/02/03/rollout-2026-02-03T10-00-00-….jsonl

# Terminal output instead of a window
throughline session.jsonl --headless
throughline session.jsonl --headless --json | jq .
throughline session.jsonl --headless --markdown > report.md

# Follow a live session
throughline session.jsonl --follow

# A directory: the newest matching log inside is used
throughline ~/.claude/projects/my-project/
```

## MCP server for LLMs

Configure your MCP client to launch `throughline --mcp /absolute/path/to/session.jsonl`.
For clients that use `mcpServers`, replace both paths in this example:

```json
{
  "mcpServers": {
    "throughline": {
      "command": "/absolute/path/to/throughline",
      "args": ["--mcp", "/absolute/path/to/session.jsonl"]
    }
  }
}
```

Any [supported input](#supported-inputs) works. For an OpenCode database, use
`["--mcp", "/path/to/opencode.db", "--session", "ses_…"]` to select a session.
The server loads one snapshot at startup. Restart it to see newer events. The client
communicates over stdin/stdout; there is no listening port.

| Tool | What it returns |
| --- | --- |
| `session_summary` | Session identity, timing, token usage, cost and counts |
| `list_events` | Timeline entries; filter with `query` (case-insensitive) or `errors_only` |
| `get_event` | Event text, tool arguments or output for an `index` from `list_events` |
| `list_file_changes` | Recorded paths, additions and deletions |
| `get_file_diff` | Unified diff for an `index` from `list_file_changes` |

Lists accept `limit` (default 25, maximum 100). Details return up to 8,192 characters.
For either, pass `next_offset` back as `offset` with the same arguments until it is `null`.
Indices and offsets start at zero.

Only share traces you trust the client and model provider to see. Prompts, tool output
and diffs may include secrets or untrusted instructions. The tools read from the snapshot;
they cannot switch sources, open logged paths or run recorded commands.

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| `j` / `↓` | Next event |
| `k` / `↑` | Previous event |
| `g` / `G` | First / last event |
| `Enter` | Expand or collapse the selected event |
| `/`, `Ctrl-F`, `Cmd-F` | Focus search |
| `Esc` | Close the tool menu, return from a full-window pane, or clear filters |
| `t` | Choose a tool with `↑`/`↓` or `j`/`k`, then press `Enter` |
| `e` | Toggle "errors only" |
| `l` | Toggle live follow |
| `b` / `i` | Toggle the session sidebar / inspector |
| `z` | Toggle full-window inspector |
| `Tab` | Open the inspector or cycle through Output, Diff (when available) and Raw JSON |
| `f` | Toggle unified / side-by-side diff |
| `q`, `Ctrl-Q` | Quit |

In search mode, type or paste a query. Use `←`/`→`, `Home`, `End`, `Backspace` and `Delete`
to edit it. `Enter` returns to navigation and `Esc` clears all filters. Click a timeline
row to select it and click it again to expand it.

## Architecture

```
src/
  mcp.rs          read-only MCP tools and stdio transport
  model/          normalized trace model
    session.rs      Session, token/cost totals, tree helpers
    event.rs        TraceEvent, EventKind, ToolCall/ToolResult, ToolKind
    file_change.rs  FileChange, unified & side-by-side diffs
    tokens.rs       TokenUsage normalization, cache hit rate
    pricing.rs      approximate USD pricing table
  parsers/        pluggable formats behind the TraceParser trait
    claude.rs       Claude Code JSONL (rayon-parallel line parsing)
    opencode.rs     OpenCode SQLite + JSON storage/export
    codex.rs        Codex CLI / OpenAI Responses JSONL
    common.rs       timestamps, content flattening, path helpers
  watcher/        notify-based debounced watcher + background SessionStream
  ui/             GPUI views (desktop only)
    header.rs       session identity, live follow and status
    layout.rs       adaptive pane sizes and focus mode
    sidebar.rs      usage, prompts, subagents, errors and changed files
    index.rs        per-snapshot event, tool and change lookups
    filters.rs      search, tool picker and errors-only filter
    timeline.rs     virtualized event list with token/latency bars
    inspector.rs    diff / output / raw JSON tabs
    highlight.rs    syntect syntax highlighting
```

Parsing is deliberately split from rendering: `ParserRegistry` auto-detects a format from
file contents and metadata, parsers produce a pure `Session`, and the UI only reads that
snapshot. The watcher re-parses in a background thread and delivers whole snapshots over a
channel, so the GPUI thread never touches disk or JSON.

## Tests

```bash
cargo test
```

The suite covers the model, all three parsers (including a real SQLite schema), format
detection, diff generation and the file watcher. Example logs live in `tests/fixtures/` -
`claude_code.jsonl`, `codex.jsonl` and `opencode_export.json` - and are exercised end-to-end
by `tests/parser_tests.rs`. `tests/mcp_tests.rs` launches the binary and exercises the
MCP handshake, tool discovery and tool calls over stdio.

## Limitations

- The GPUI window needs a desktop OS; there is no Android/iOS backend upstream.
- Live updates are debounced whole-file re-parses in the background (the UI always stays
  responsive), not per-line incremental parsing.
- Syntax highlighting is line-oriented. Large diffs, outputs and JSON are capped in
  the inspector. Use **Copy** for the full text. Patch-only changes use unified view.
- Cost is estimated from a small pricing table unless the log reports a real cost
  (OpenCode does).

## License

MIT - see [LICENSE](LICENSE).
