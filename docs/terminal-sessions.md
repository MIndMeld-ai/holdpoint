# Embedded terminal sessions

HoldPoint uses an embedded xterm.js emulator connected to a real OS PTY. It does not open external terminal windows. The backend `PtyManager` owns processes; selecting, hiding, or recreating a terminal view never owns their lifetime.

## Identity and lifecycle

`Task ID → Agent Session UUID → PTY master/slave pair → CLI process ID`

Creating or first opening a task validates the selected CLI, prepares isolated Git worktrees with the existing `WorktreeManager`, and launches the interactive CLI in its primary worktree. Additional selected worktrees are passed using the agent's `--add-dir` option. Repeated open requests return the existing session. Only explicit Restart replaces it; Stop targets its process group on Unix and its child process on Windows. Exiting HoldPoint stops its agents.

The agent selector is locked while its process is running. To change agents, stop the current process, choose an agent, and click Restart. New tasks use their selected agent immediately. Repositories are chosen when creating a task. The header shows only its assigned repository, or an expandable count for multiple repositories. The searchable multi-select picker filters repository names and paths, retains selected repositories as removable chips, and defaults to the current workspace.

Each frontend session retains its own xterm instance, screen, scrollback, input queue, and backend byte offset. Switching tasks hides its terminal and shows the other task's terminal. No process is stopped. After a WebView reload, `restore_sessions` returns the existing backend sessions and the UI replays their output.

If HoldPoint itself exits or crashes, its OS PTYs cannot be reattached by a new application process. SQLite metadata is stored per workspace in Tauri's application data directory. Restored metadata is explicitly marked **interrupted**, with a Restart action that reuses the worktree. This does not claim to recover a live process or resume the CLI's conversation.

## IPC

| Command | Responsibility |
| --- | --- |
| `spawn_agent` | Validate agent/auth, prepare worktrees, create or return the task's PTY; optionally restart |
| `restore_sessions` | Return current backend sessions or interrupted persisted metadata |
| `read_pty_output` | Read raw bytes after a session-specific offset, plus lifecycle/exit status |
| `send_pty_input` | Forward raw keyboard/paste input to the specified PTY |
| `resize_pty` | Set the PTY's row and column count |
| `stop_agent` | Terminate the specified agent without affecting other tasks |

Output uses offset-based polling (40 ms for the visible terminal, 200 ms for hidden terminals), avoiding lost-event races during attachment. Bytes are passed directly to xterm's streaming UTF-8 decoder: ANSI escapes, alternate screens, cursor movement, menus, and terminal queries stay intact. Keyboard input and terminal-generated query responses return to the same session. Chat and approval responses are entered directly in the terminal. The CLI selector is in the task header.

The backend keeps a bounded 16 MiB raw output buffer per session and serves up to 256 KiB per read. Normal task switching preserves the emulator's complete current screen. Reattachment after a frontend reload replays available history; if history overflowed, a notice identifies the truncation. Replay after truncation or a sequence of historical resizes is best effort, not a serialized terminal screen snapshot.

## Agent adapters

| Selection | Interactive launch | Authentication probe | Login action |
| --- | --- | --- | --- |
| Claude Code | `claude <task prompt>` | `claude auth status` | `claude auth login` |
| Codex | `codex <task prompt>` | `codex login status` | `codex login` |

Commands use argument arrays, without a shell. Neither adapter uses print/exec modes or bypasses approvals. Installed CLI authentication commands validate their own credential sources, including OS keychains; HoldPoint does not read or expose credentials. Probes have a 10-second timeout. Failed checks report installation/login/update guidance rather than showing simulated output. Older CLI versions without these status commands need updating.

GUI PATH discovery includes inherited PATH plus common user-local, npm-global, Cargo, and Homebrew locations. Launch HoldPoint from the workspace directory or set `HOLDPOINT_WORKSPACE` to its absolute path. Existing `[workspace]` worktree settings and `[bootstrap]` hooks are used. Unsupported CLI platforms are not offered until their interactive launch and authentication adapter are implemented; the older runner definitions remain available for that work.

## Verification

Run `cargo test --workspace --offline` and `npm test`. Rust tests use actual PTYs and temporary Git repositories; frontend tests cover selection races, persistent view identity, raw output, input routing, and resize routing.

An opt-in check launches both installed interactive CLIs without a task prompt and stops them:

```sh
cargo test -p pty-manager installed_clis_open_independent_interactive_ptys -- --ignored
```

For full desktop acceptance, authenticate both CLIs, start HoldPoint, and create one task per agent. Verify both processes remain alive, alternate tasks and type into each terminal, answer a real CLI approval prompt, resize the window, reload the WebView, and stop one task while the other remains responsive. After restarting HoldPoint, verify interrupted-session guidance and worktree reuse. Automated transport tests alone do not establish successful authenticated agent conversations or approval behavior in the desktop WebView.
