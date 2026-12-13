# Agent Instructions

Canonical project rules are in [CLAUDE.md](CLAUDE.md). Apply them to every
agent working in this repository.

In short:

- macOS 13+, Rust/CPUI; keep the monitor low-overhead and event-driven.
- No shell polling, no root/daemon, no telemetry, no fake unavailable values.
- Keep OS acquisition in `lull-macos`; UI never calls Mach/IOKit.
- Process identity is PID + start time; process actions require confirmation,
  never PID 1 or Lull itself, and never elevation.
- Run `cargo fmt`, `cargo clippy -- -D warnings`, and `cargo test` before
  reporting completion.
- Do not push, publish, or change remote repository settings unless explicitly
  asked.
