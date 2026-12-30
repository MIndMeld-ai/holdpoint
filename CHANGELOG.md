# Changelog

User-facing changes are recorded here. Version 0.1.0 is the planned initial preview; it has not been published yet.

## [Unreleased]

## [0.1.0] - Initial preview (pending release)

### Added

- Independent, interactive Claude Code and Codex terminals for each task.
- Isolated Git worktrees, with agent sessions preserved when switching tasks.
- Agent selection, installation and login checks, terminal resizing, and per-task Stop and Restart controls.
- Searchable repository selection with support for tasks spanning multiple repositories.
- A compact task header showing assigned repositories and agent controls.
- A read-only Diff viewer for staged, unstaged, and new files, with highlighted changes, repository selection, and refresh.
- Task and sprint management connected to the existing ticket providers.
- Installer build definitions for Intel Macs, Apple Silicon Macs, Windows x64, and Linux x64.
- Application icons and About metadata, including the current app version.

### Known limitations

- This is an early preview. Installers for each platform must pass their build and installation checks before publication.
- Mac builds are ad-hoc signed and not notarized; Windows installers are not Authenticode-signed.
- Installed builds currently require `HOLDPOINT_WORKSPACE` to identify the workspace. A first-run workspace picker is still pending.
- Git and an installed, authenticated Claude Code or Codex CLI are required. Windows agent discovery currently requires native `.exe` installations.
- Sessions survive task switching and frontend reloads. Closing or restarting HoldPoint ends its agents; worktrees and interrupted-session metadata are retained.
- The Diff viewer shows uncommitted changes. Binary files have no text preview, and large previews are limited.

[Unreleased]: https://github.com/MIndMeld-ai/holdpoint/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/MIndMeld-ai/holdpoint/releases/tag/v0.1.0
