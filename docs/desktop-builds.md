# Desktop installers

HoldPoint is packaged by Tauri. Installed applications contain the Rust backend and local terminal UI; end users do not need Rust, Cargo, Node.js, or a development server. Git and the selected coding-agent CLI must be installed and authenticated separately.

## Download targets

| Computer | Rust target | Installer |
| --- | --- | --- |
| Intel Mac | `x86_64-apple-darwin` | x64 `.dmg` |
| Apple Silicon Mac (M-series) | `aarch64-apple-darwin` | aarch64 `.dmg` |
| Windows x64 | `x86_64-pc-windows-msvc` | NSIS setup `.exe`, `.msi` |
| Linux x64 | `x86_64-unknown-linux-gnu` | AppImage, `.deb`, `.rpm` |

The two Mac downloads are native builds. Choose the aarch64 DMG for an Apple Silicon work Mac, regardless of which computer is used for development. Windows ARM64 and Linux ARM64 are not part of this initial build matrix.

## Build from GitHub

The existing [installer workflow](../.github/workflows/release.yml) supports two entry points:

1. **Manual development build:** open GitHub Actions → **Desktop installers** → **Run workflow**. When all four matrix jobs finish, download the matching `HoldPoint-…` artifact from the workflow run and unzip it to access the installer. Artifacts are retained for 14 days. A manual run does not create a GitHub Release.
2. **Draft release:** update the app version in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, update the Cargo lockfile, then push the matching `v<version>` tag. The workflow checks matching app and Cargo versions, requires a changelog entry for that version, and attaches the installers to a draft prerelease. Its release body comes from that changelog entry. Publishing that draft is a separate action.

Both macOS targets build on a supported macOS runner using explicit Rust targets, following Tauri's cross-architecture build setup. Windows and Linux packages build on their own OS runners. The workflow verifies bundled terminal assets and runs frontend and Rust tests before packaging. Rust tests run for the runner's native architecture; the Mac Intel package can be cross-compiled on an Apple Silicon runner, so installing and testing each resulting package remains necessary.

The workflow uses the pinned npm Tauri CLI and lockfiles. It does not depend on a developer's globally installed Cargo Tauri CLI.

## Local packaging

After installing Tauri's platform prerequisites:

```sh
npm ci --ignore-scripts
npm run tauri -- build
```

Installers appear under `target/release/bundle`. For a build with an explicit target, they appear under `target/<target>/release/bundle`.

On macOS, Xcode's command-line tools and the appropriate Rust target allow building either Mac architecture:

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
npm run tauri -- build --target aarch64-apple-darwin --bundles app,dmg
npm run tauri -- build --target x86_64-apple-darwin --bundles app,dmg
```

## Current distribution limits

The workflow produces development installers. Mac builds use ad-hoc signing, not an Apple Developer ID certificate, and are not notarized. Windows installers are not Authenticode-signed. Public distribution still needs the appropriate signing credentials and configuration; installer generation alone does not establish that downloaded packages will pass OS trust checks.

A first-run workspace picker has not been implemented yet. Until that is added, installed builds need `HOLDPOINT_WORKSPACE` set to the absolute workspace directory. For example, after installing on macOS:

```sh
HOLDPOINT_WORKSPACE=/absolute/path/to/workspace /Applications/HoldPoint.app/Contents/MacOS/holdpoint
```

Windows CLI discovery currently expects native `.exe` installations of Claude Code or Codex. npm-only `.cmd` launchers are not supported by the existing resolver. Optional bootstrap commands use `sh`; Windows configurations using those hooks need a compatible shell on PATH. Configured directory symlinks also require Windows symlink permissions.

These build definitions must complete successfully on GitHub before Windows, Linux, or Apple Silicon artifacts can be described as verified. A local Intel Mac build validates only the local packaging path.
