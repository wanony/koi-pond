# Shoal (Koi Pond)

A calm, GPU-accelerated, **cross-platform Rust + GPUI** multi-agent IDE cockpit built on top of **`herdr-core`**, fusing a 60fps volumetric **ASCII Koi Pond** with crisp 32-bit **pixel-art lily pads, blooming lotuses, evening rain with reactive ASCII ripples, and interactive *Journey to the West* (西游记) companions** over curated dark water sanctuary themes.

## Highlights

- **Backed by `herdr-core` (`hc connect`)**: Speaks `herdr-core`'s native framed JSON-RPC 2.0 + binary stream protocol (`DATA`, `CREDIT`, `RESIZE`, `FOCUS`, `AUTOMATIC_INPUT`, `CLOSE`), connecting to live coding agents across macOS, Windows, and Linux (Claude Code, Codex CLI, Gemini CLI, OpenCode, shells, remote SSH/WSL machines). Clicking any koi auto-focuses the attached code terminal so you can start typing immediately.
- **4 Dark Water Sanctuary Themes**: 1-click theme switcher in the header (`⌘K` or top-right seal pill) cycling **Moonlit Jade (`碧`)**, **Midnight Indigo (`夜`)**, **Bamboo Lagoon (`竹`)**, and **Inkstone (`墨`)**, with seamless 4-shore bathymetry depth gradients and serene negative-space water shimmer.
- **Hybrid Style B Koi Pond, Rain & Live Agent-Linked Flora/Cast (`crates/ascii-engine`)**:
  - 60fps volumetric SDF + directional contour-traced ASCII koi (`Kohaku`, `Yamabuki`, `Asagi`, and *Sumi* `Showa` mapped by agent runtime) swimming along smooth Feng Shui *Qu Shui* S-curves with whisper-soft wakes.
  - **Evening Rain & Reactive ASCII Ripples**: Slanted NE → SW raindrops splash on the pond and expand into concentric ASCII ripples (with double-rings on heavier drops and lily pad bounces). Cycle **`雨 Drizzle`**, **`霖 Rain`**, and **`月 Clear`** from the header or `⌘K`.
  - **Agent-Linked Lily Pads**: NW pads bloom into lotuses when agents are actively working (click to focus working koi); SE pads bloom with golden dew and drifting petals when turns are ready/completed (click to focus ready koi); resting/idle koi shelter near perimeter pads.
  - **Interactive *Journey to the West* Cast** (~59 KB embedded 32-bit sprites via `include_bytes!`):
    - **Sun Wukong** flies over to orbit blocked/needs-you koi (click to jump to next needing-you or active koi).
    - **Floating Zhu Bajie** naps when serene and bobs awake with `✦ N ready` when turns await review (click to jump to next ready koi).
    - **Tang Sanzang & Mossy Stone Lantern** reflect `herdr-core` connection and courtyard health (click for a whole-pond briefing).
    - **Sha Wujing** mirrors live git dirty files & diff churn (click to open **Changes / Diff**).
    - **White Dragon Horse** mirrors active branches & worktrees (click to open **Worktrees** / **Pull Requests**).
- **Portrait Hanging Scroll & Landscape Layouts**:
  - Automatically detects display & viewport aspect ratio (uncapped up to 320×260 grid cells for 4K portrait monitors).
  - **Landscape**: Collapsible left sidebar + 540px right slide-over Agent Inspector Sheet.
  - **Portrait**: Slim **36px Horizontal Agent Ribbon** (or compact **Top Drop-Down Tray**) and a **~30% Bottom Peek Drawer** (or **Floating Water Card** / **Top 30% Sheet**), leaving ~70% of the pond visible. Expand any inspector to Full Focus (`⤢`) and dismiss with `Esc`.
- **Lacquered Inkstone Colophon Dock & Rolling Summarizer**:
  - Floating bottom scroll card with horizontally fading Wu Xing top accent hairline, vermilion red seal stamp (`警`/`成`/`行`/`静`), wrapped multi-line rolling summary, git branch & `+add/-del` counters, turn number, `‹ 1/N ›` agent stepper, multi-action approval buttons, and direct `🔊` speech playback.
  - **Zero-Local-Model Summarization Cascade**: Instant `<1ms` Tier-0 structured turn parser works offline out of the box, optionally upgraded asynchronously (~150–250ms) by fast cloud or local OpenAI-compatible micro-APIs (`GROQ_API_KEY`, `GEMINI_API_KEY`, `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, or `SHOAL_SUMMARY_URL`).
- **Cross-Platform Voice Input (STT), Configurable Voice Personas & Xiyouji Cast Mode (`crates/voice`)**:
  - Pure-Rust `cpal` audio I/O (CoreAudio / WASAPI / ALSA) drives live concentric celadon voice ripples across the pond while speaking, plus a spoken command router (`"approve"`, `"deny"`, `"next koi"`, `"open changes"`, `"read summary"`, `"mute"`).
  - **Configurable Voice Personas** (`~/.config/shoal/voices.json` + 1-click composer bar switcher & `⌘K` picker): **Sanctuary**, **Sun Wukong**, **Tang Sanzang**, **Zhu Bajie**, **British Studio**, **Velvet Dusk**, custom user personas, and **Xiyouji Cast Mode** (Wukong speaks blockers, Bajie announces ready turns, Sanzang briefs the pond).
  - **Multi-Provider Neural TTS + Zero-Shot Voice Cloning**:
    - Auto-discovers local OpenAI-compatible servers (`mlx-audio` on `:8000` with Kokoro-82M / Qwen3-TTS, or `kokoro-fastapi` / `fastkokoro` / `Chatterbox-TTS-Server` on `:8880`) and supports dropping 5–15s `.wav` reference clips into `~/.config/shoal/voices/` for custom character voice cloning (`ref_audio`).
    - Supports **OpenAI `gpt-4o-mini-tts`** (with persona `instructions`), **Gemini 2.5 Flash TTS**, **ElevenLabs Flash v2.5**, **Cartesia Sonic-3**, and smart OS speech fallback (auto-selecting macOS Premium/Enhanced voices when installed).

## Workspace Layout

- `crates/herdr-client` — Framed `herdr-core` RPC client, live event store, Tier-0/Tier-1 rolling summarizer, and cross-platform Git/PR/Worktree helpers.
- `crates/ascii-engine` — Pre-allocated z-buffered `AsciiGrid`, embedded Style B `SpriteAtlas`, 60fps GPUI canvas renderer, rain & ripple physics, and switchable scenes (`KoiScene`, `ReefScene`, `DeckScene`).
- `crates/term-view` — Embedded GPUI VT100 terminal using `alacritty_terminal` + `terminal.attach` with 4 dark water palettes.
- `crates/voice` — Cross-platform `cpal` mic recorder + WAV/PCM playback, STT transcription + intent router, configurable `VoicePersona` / Cast Mode store, and multi-provider calm TTS speaker queue.
- `crates/app` — Main `shoal` desktop GPUI application.

## Running

```bash
# Debug build
cargo run -p shoal

# Optimized release build
cargo run --release -p shoal

# Run all workspace tests
cargo test --workspace
```

### Optional Environment Variables

| Variable | Purpose |
| :--- | :--- |
| `SHOAL_HC_BIN` | Explicit path to `hc` binary if not in standard PATH / `~/.local/bin` / `/opt/homebrew/bin` |
| `OPENAI_API_KEY` | Enables `gpt-4o-mini-tts` with persona `instructions`, Whisper STT, and Tier-1 summaries |
| `GEMINI_API_KEY` | Enables Gemini 2.5 Flash TTS (`Aoede`/`Fenrir`/`Puck`/etc.) and Tier-1 summaries |
| `ELEVENLABS_API_KEY` | Enables ElevenLabs Flash v2.5 (`pcm_24000`) with per-persona Voice Library IDs |
| `CARTESIA_API_KEY` | Enables Cartesia Sonic-3 native WAV TTS with instant cloned voices |
| `GROQ_API_KEY` | Enables ultra-fast Tier-1 summaries (`llama-3.1-8b-instant`) & Whisper STT (`whisper-large-v3-turbo`) |
| `ANTHROPIC_API_KEY` | Auto-enables Tier-1 summaries (`claude-haiku-4-5`) |
| `SHOAL_SUMMARY_URL` / `SHOAL_SUMMARY_MODEL` | Custom OpenAI-compatible summary endpoint (e.g. local Ollama `http://localhost:11434/v1/chat/completions`) |
| `SHOAL_STT_URL` / `SHOAL_STT_MODEL` | Custom OpenAI-compatible Whisper transcription endpoint |
| `SHOAL_TTS_URL` / `SHOAL_TTS_MODEL` / `SHOAL_TTS_VOICE` | Explicit local/custom OpenAI-compatible WAV TTS endpoint (auto-probes `127.0.0.1:8000` & `8880` when unset) |
| `SHOAL_CONFIG_DIR` | Override config directory (defaults to `~/.config/shoal` on macOS/Linux, `%APPDATA%\shoal` on Windows) |

## Shortcuts

- `Tab` / `Shift+Tab` — Cycle next / previous chat on the Pond view & composer (bare `Tab` / `Shift+Tab` stays reserved for PTY apps when the Terminal Inspector is open)
- `Ctrl+Tab` / `Ctrl+Shift+Tab` — Swap next / previous chat globally (even inside the open Inspector)
- `Alt+1` / `Alt+2` / `Alt+3` — Jump directly to visible Pavilion Queue Floor #1, #2, or #3
- `Ctrl+Enter` / `Alt+Enter` — Run the front floor's primary action (`Approve` / `Mark Seen`) and advance the queue
- `Alt+S` — Skip / defer the front floor to the back of the queue
- `Cmd+O` / `Ctrl+O` — Toggle the Agent Inspector Sheet for the active chat
- `Cmd+K` / `Ctrl+K` — Command Palette (jump to agents, pick/reload voice personas, toggle Xiyouji Cast Mode, cycle water themes/rain/cast, switch Portrait layouts, spawn agents)
- `Cmd+B` / `Ctrl+B` — Toggle Sidebar (landscape) or Slim Ribbon / Top Tray (portrait)
- `Cmd+M` / `Ctrl+M` — Toggle Voice Input microphone
- `Esc` — Close menus → roll up Inspector Sheet → fold/unfold Pavilion Queue floors
- `Enter` (in Composer) — Send prompt and toss a Somersault Cloud pellet into the pond
- `Cmd+V` / `Ctrl+Shift+V` (in Terminal) — Bracketed paste from clipboard
