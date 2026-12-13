# Lull — Agent Guide

Lull is a macOS 13+ menu-bar system monitor written in Rust (Edition 2024).
Primary UI: CPUI 0.3 and cpui-desktop. AppKit is used only for the menu-bar
status item, popovers, and small bridges CPUI does not provide.

## Non-negotiable constraints

- The monitor must not become the load it measures: event-driven sampling,
  low wakeup frequency, no unnecessary rendering, no extra daemons.
- Do not poll system data through shell commands. Use Mach, libproc, sysctl,
  IOKit and the other SDK APIs already isolated in `lull-macos`.
- Basic functionality must not require root or a privileged helper.
- No telemetry, cloud service, account system, or upload of process names or
  system statistics.
- Keep layers separate: `lull-model` holds shared types, `lull-core` holds
  baselines/calculation/state, `lull-macos` owns OS acquisition, `lull-ui`
  renders and handles interaction. The UI must not call Mach/IOKit directly.
- `unsafe` belongs at the OS boundary with a `SAFETY` explanation. Keep
  private/experimental APIs isolated and degrade to an explicit unavailable
  state. Never report unavailable values as zero.
- Process identity is PID + start time (+ `start_unix_us`), never PID alone.
  PID reuse is expected.
- Do not collect process argv or environment by default. The executable path
  is read for icon lookup and the user-visible command field only.
- Sampling starts with a baseline. Handle sleep/wake, counter resets and
  unreadable processes without inventing values. Page changes must wake the
  sampler immediately instead of waiting for the next interval.
- Background threads never touch the UI; publish through the single-slot
  mailbox and waker. Do not introduce unbounded queues.
- Justify any new dependency. Do not add Electron, Tauri, WebView, GPUI,
  Tokio, an extra background daemon, or a third-party icon pack without a
  documented technical reason. Native `NSWorkspace` app icons plus CPUI
  `IconName` fallbacks cover the current needs.
- UI copy is production-facing: no internal API names, raw error enums, or
  baseline/differential jargon.

## Process actions

Quit and Force Quit are destructive actions and must remain explicit:

- require an inline confirmation before sending a signal;
- use `SIGTERM` for Quit and `SIGKILL` for Force Quit;
- never signal PID 1 or Lull's own PID;
- never elevate privileges; report successes and failures.
- A group view targets its members; selecting a composition row targets that
  process. Composition rows show PID/PPID and are single-click selectable.

## Validation

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace --release
LULL_VERSION=0.2.0-preview.1 LULL_CHANNEL=preview LULL_BUILD=2 sh scripts/bundle.sh
```

For a local preview:

```sh
sh scripts/bundle.sh
open target/Lull.app
```

Do not commit, push, publish a Release, or change remote repository settings
without an explicit user request. When a release is requested, use
`scripts/release.sh <version>`; it bumps the workspace version, tags, and lets
the GitHub Actions release workflow build and publish the universal app. Do not
upload release assets by hand.

## Known boundaries

- The compact menu bar keeps a low-frequency sampler alive even with no panel
  open; the segmented icon-only mode stops sampling when closed.
- Update checks are user-initiated. Stable builds use the `releases/latest`
  redirect, preview builds parse `releases.atom`, and development builds skip
  the check. Never use the GitHub REST API. Versions are semantic and carry an
  explicit dev/preview/stable channel. Settings may override the update
  channel at runtime. No Release has been published yet.
- Hardware readings are best-effort: no AppleSMC key is guaranteed across
  chips or macOS versions, ANE utilization is unsupported, and storage
  temperature is not collected.
- CPU P-core/E-core classification is not implemented; do not infer core type
  from logical index.
- No fan control, process priority changes, automatic cleanup, or system
  tuning.
- Release assets are ad hoc signed and not notarized; the release workflow
  builds arm64 + x86_64 and publishes `Lull-<version>.zip` with a checksum.

## Working style

Work in small, verifiable increments. Update README, ARCHITECTURE, SECURITY,
ROADMAP and the relevant performance notes when behavior changes. Temporary
snapshot tests used for visual work must be removed before finishing.
