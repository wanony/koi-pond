# Shoal (Koi Pond)

A calm, GPU-accelerated **Rust + GPUI** multi-agent IDE cockpit built on top of **`herdr-core`**, pairing a high-density volumetric **ASCII Koi Pond** with clean **ChatGPT Desktop**-inspired UI chrome and live **Gruvbox Soft Dark & Light** themes.

## Highlights

- **Backed by `herdr-core` (`hc connect`)**: Speaks `herdr-core`'s native framed JSON-RPC 2.0 + binary stream protocol (`DATA`, `CREDIT`, `RESIZE`, `FOCUS`, `AUTOMATIC_INPUT`, `CLOSE`)—connecting directly to your live coding agent sessions (Claude Code, Codex CLI, Gemini CLI, OpenCode, PowerShell, remote SSH/WSL machines).
- **Pond-First Sanctuary**: Launches directly into a full-bleed **60fps volumetric ASCII Koi Pond** rendered in a dedicated GPUI canvas (distance-field shading + Devault-style directional contour tracing `/ \ | -`, sculpted lily pads, water ripples, and frosted floating status pills for active/needing-you koi).
- **Live Gruvbox Soft Dark & Light Themes**: One-click `☀ / ☾` toggle switches the entire app—chrome, Koi Pond, floating pills, diff viewer, and embedded terminal—between **Soft Dark (Inkstone)** and **Soft Light (Warm Paper)** with Wu Xing natural pigments.
- **Clean, Uncluttered Triage**:
  - Collapsible left sidebar (hidden by default; `☰` or `Ctrl+B`) with project filtering and agent roster.
  - Floating bottom-center composer pill (`↑` to send & toss a food pellet into the pond) with a single calm attention card directly above it only when an agent needs approval or has unread finished turns (`turn > herdr.seen`).
  - Clicking any swimming koi glides open the unified **Agent Inspector Sheet** (`Terminal` · `Changes` · `PRs` · `Worktrees` + reply pill), expandable to Full Focus (`⤢`) and dismissible with `Esc`.
- **Embedded Native Terminal (`crates/term-view`)**: Interactive VT100 terminal powered by `alacritty_terminal` over `terminal.attach` with Gruvbox Soft Light & Dark palettes, wheel scrollback, and `Ctrl+Shift+V` bracketed paste.

## Workspace Layout

- `crates/herdr-client` — Async framed `herdr-core` RPC client, `events.subscribe` live store, agent-agnostic screen context extractor, and cross-platform Git/PR/Worktree helpers.
- `crates/ascii-engine` — Pre-allocated z-buffered `AsciiGrid`, custom 60fps GPUI canvas renderer, and switchable scenes (`KoiScene`, `ReefScene`, `DeckScene`).
- `crates/term-view` — Embedded GPUI terminal view using `alacritty_terminal` + `terminal.attach`.
- `crates/app` — Main `shoal` desktop GPUI application.

## Running

```powershell
# Debug build
cargo run -p shoal

# Optimized release build (no console window on Windows)
cargo run --release -p shoal

# Run all workspace tests
cargo test --workspace

# Live herdr-core protocol smoke test
cargo run -p herdr-client --example smoke
```

## Shortcuts

- `Ctrl+B` — Toggle collapsible sidebar
- `Ctrl+K` — Open fuzzy Command Palette (jump to any agent/project, switch Soft Dark/Light theme, switch pond scene, spawn new agents)
- `Esc` — Roll up the Agent Inspector Sheet back to the Koi Pond
- `Enter` (in Composer) — Send prompt and toss a food pellet into the pond
- `Ctrl+Shift+V` (in Live Terminal) — Bracketed paste from clipboard
