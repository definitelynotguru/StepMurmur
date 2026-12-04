# StepMurmur

System-wide voice dictation and speech-to-text for Linux Wayland, powered by StepFun AI and built in pure Rust with [Rune](https://github.com/anomalyco/rune).

Press a single key anywhere on your desktop, speak, and paste clean text straight into your active window or terminal.

## Capabilities

- **StepFun ASR engines.** Defaults to `StepAudio 2.5 ASR` (`POST /audio/asr/sse`, supported on both Step Plan and Pay-as-you-go API), with `StepAudio 3 ASR Max` (`POST /audio/asr/sse`) and `StepAudio 2.5 ASR Stream` (`WSS /realtime/asr/stream`, live partial captions with unstable trailing `stash` and optional second-pass rerun on commit) available on Pay-as-you-go API channels.
- **Step Plan and Pay-as-you-go channels.** Presets for Step Plan (`.ai` and `.com`), Pay-as-you-go API (`.ai` and `.com`), and custom endpoints.
- **Native Wayland floating pill.** Non-activating `wlr-layer-shell` Ink Black capsule with click-through margins, 60 Hz Signal Blue audio waveform bars via `Live<f32>`, live streaming captions, and a Voice Edit result card.
- **Voice Edit ("Hey Step").** Highlight text anywhere and hold the Voice Edit key (default `Right Ctrl`), or start normal dictation with `"Hey Step ..."`, to rewrite or generate text with `Step 3.5 Flash`, `Step 3.7 Flash`, or `Step 5`.
- **LLM formatting presets.** `Raw` default (zero extra latency) plus `Clean`, `Casual`, `Professional`, `Code`, and custom user prompts.
- **Dictionary and spoken shortcuts.** Up to 1,000 StepFun hotwords (first 30 injected in real time with zero added latency) plus local word-boundary shortcut expansion.
- **Local history and system tray.** SQLite history with search, raw vs formatted inspection, copy/re-paste, and a StatusNotifierItem tray icon.

## Requirements (Linux Wayland)

- Rust 1.99+ (edition 2024)
- Wayland client and xkbcommon libraries (`wayland`, `libxkbcommon`)
- `wl-clipboard` (`wl-copy`, `wl-paste`) for clipboard and primary-selection access
- `ydotool` (with `ydotoold` running) for pasting into the focused Wayland window
- PipeWire / PulseAudio (`libpulse.so.0` for native Rune microphone enumeration and capture, plus `pw-play` or `paplay` for acoustic earcons)
- Membership in the `input` group so `evdev` can observe physical keyboards for push-to-talk hotkeys
- Optional: `kdotool` on KDE Plasma Wayland for active window detection (distinguishing terminals for `Ctrl+Shift+V` vs `Ctrl+V`)

## Quick start

```bash
cargo build --release
./target/release/stepmurmur
```

Or run in the background (floating pill + system tray only):

```bash
./target/release/stepmurmur --background
```

Configure your StepFun API key in **Settings**, or export `STEPFUN_API_KEY` (or `STEP_API_KEY`) in your environment.

## Default hotkeys

| Action | Trigger |
|---|---|
| Push-to-talk dictation | Hold `Right Alt`, release to transcribe and paste |
| Hands-free dictation | Double-tap `Right Alt` to start, tap again to finish |
| Voice Edit ("Hey Step") | Hold `Right Ctrl` with text selected, or say `"Hey Step ..."` |
| Cancel active take | `Esc` |

## CLI commands

```text
stepmurmur                Open dashboard and floating pill (activates running instance)
stepmurmur --background   Start minimized to tray with floating pill
stepmurmur --toggle       Toggle dictation on the running instance
stepmurmur --voice-edit   Start a Voice Edit take on the running instance
stepmurmur --show-pill    Show the floating pill overlay
stepmurmur --hide-pill    Hide the floating pill overlay
```

## Workspace layout

```text
crates/
├── stepmurmur-core/   # Pure domain: DictationMachine, StepFun SSE/WS/Chat clients, config, presets, shortcuts, SQLite store
└── stepmurmur-app/    # Rune GPU UI (StepFun Rainbrand theme, floating pill, dashboard, tray) + Linux platform glue
assets/
├── brand/             # Official StepFun monochrome marks
└── sounds/            # Acoustic earcon WAVs
```

## Testing and headless visual verification

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# Render any UI scene headlessly via Rune
cargo run -p stepmurmur-app -- --list-scenes
cargo run -p stepmurmur-app -- --snap /tmp/history.png --scene history-light
cargo run -p stepmurmur-app -- --snap /tmp/settings.png --scene settings-dark
```
