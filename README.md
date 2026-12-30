# HoldPoint

A Rust/Tauri workspace connecting issue trackers and local tasks to isolated Git worktrees and embedded interactive CLI terminals.

Each task runs its own Claude Code or Codex process in a real `portable-pty` session. Locally bundled xterm.js renders its terminal inside HoldPoint. Task switching keeps each process and terminal alive; Stop and Restart control the selected task explicitly.

## Run

1. Install Rust, Tauri's platform prerequisites, and the Tauri 2 CLI (`cargo install tauri-cli --version '^2'`).
2. Install and authenticate your agents with `claude auth login` and/or `codex login`.
3. Configure `.holdpoint.toml` for your repositories, base branch, and worktree location.
4. From this workspace, run `cargo tauri dev`.
5. Create a task and select its CLI agent. Type and answer approvals directly in its terminal.

Set `HOLDPOINT_WORKSPACE` to use a different workspace root. Opening `ui/index.html` in a browser provides a UI preview; interactive sessions require the desktop backend.

Click **Diff** on a task to review its uncommitted worktree changes. The read-only viewer separates staged, unstaged, and new files, supports multiple repositories, and leaves the agent running. Use **Refresh** to load recent edits. Binary files and oversized previews show an explicit notice.

Terminal assets are checked in for offline use. To refresh them from the pinned packages, run `npm ci --ignore-scripts` followed by `npm run vendor`.

## Desktop installers

The installer workflow targets Intel Macs, Apple Silicon Macs, Windows x64, and Linux x64. Manual GitHub Actions runs generate downloadable development installers; version tags generate draft prereleases. See [desktop builds](docs/desktop-builds.md) for downloads, local packaging, and current signing and workspace setup requirements.

See the [changelog](CHANGELOG.md) for the planned initial **v0.1.0 preview** and its current limitations. A push to `main` runs CI; manual installer builds and version-tagged draft releases are separate steps.

## Architecture and verification

See [terminal sessions](docs/terminal-sessions.md) for process ownership, IPC, reconnection, recovery limits, and desktop acceptance checks.

```sh
cargo test --workspace --offline
npm test
```

## Screenshot

![Screenshot](holdpoint_screenshot.png)
