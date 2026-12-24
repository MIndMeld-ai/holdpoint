# HoldPoint

Open-source, Linux-first developer workspace written in **Rust** that connects real issue trackers (Jira, GitHub Issues, Linear, Local Markdown) with isolated CLI coding agents via pseudo-terminal (PTY) sessions.

## Architecture

| Layer | Stack | Responsibility |
|---|---|---|
| Frontend UI | Existing HTML/JS (Tauri WebView) + xterm.js | Split-pane ticket queue, attention badges, agent selector, terminal view |
| IPC Bridge | Tauri Commands & Event Streams | Low-latency PTY byte streaming and state change events |
| PTY & Process Engine | tokio + portable-pty | Async process spawning, resize handling, prompt/idle state machine |
| Workspace Manager | git2 (or structured git CLI wrapper) | Worktree creation, `.holdpoint.toml` bootstrap execution, diff summary, cleanup |
| State & Config | rusqlite (or sqlx) + serde / toml | Session persistence, crash recovery, user/repo TOML configuration |

## Screenshot
![Screenshot](holdpoint_screenshot.png)

## Roadmap

See [PROJECT_PLAN.md](PROJECT_PLAN.md) for phases.

## Quickstart

1. Place a `.holdpoint.toml` at the repository root (see below).
2. Run `cargo run --workspace` to launch the Tauri desktop app.
3. Open the existing `ui/` page in your browser.

## .holdpoint.toml

```toml
[workspace]

[workspace.package]
members = ["core", "pty-manager", "worktree", "providers", "storage", "src-tauri"]
```
