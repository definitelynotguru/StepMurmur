<div align="center">
  <img src="assets/brand/stepmurmur-icon.png" alt="StepMurmur icon" width="96" height="96" />
  <h1>StepMurmur</h1>
  <p><strong>Talk into your microphone and type into any Linux app.</strong></p>
  <p>System-wide voice dictation and voice editing for Linux Wayland, powered by StepFun AI and built in Rust with <a href="https://github.com/anomalyco/rune">Rune</a>.</p>
  <p>
    <a href="https://github.com/definitelynotguru/StepMurmur/releases/latest">Download AppImage</a>
    &middot;
    <a href="#quick-start">Quick Start</a>
    &middot;
    <a href="#how-to-use-it">Controls</a>
    &middot;
    <a href="#build-from-source">Build from Source</a>
  </p>
</div>

<p align="center">
  <img src="assets/screenshots/dashboard-light.png" alt="StepMurmur History view in Paper Light theme" width="820" />
</p>

## What it does

StepMurmur sits quietly in your system tray and shows a small floating capsule at the bottom of your screen.

- **Dictate anywhere.** Hold one key, speak, and let go. Your words are pasted straight into whatever window or terminal you are using.
- **Edit text with your voice ("Hey Step").** Highlight any text, hold the Voice Edit key, and say something like *"make this shorter"* or *"translate to Chinese"*. You can also start normal dictation with *"Hey Step..."*.
- **Clean up your speech.** Pick a preset (`Raw`, `Clean`, `Casual`, `Professional`, `Code`, or write your own) to fix filler words and punctuation before pasting.
- **Learn your words.** Add up to 1,000 custom names or technical terms so StepFun hears them right, and create spoken shortcuts (for example, saying *"my email"* types your email address).
- **Keep your history local.** Every take is saved in a local SQLite database on your computer so you can search, inspect the raw transcript, copy, or paste again anytime.

<p align="center">
  <img src="assets/screenshots/voice-edit.png" alt="StepMurmur Voice Edit studio" width="49%" />
  <img src="assets/screenshots/dashboard-dark.png" alt="StepMurmur Settings view in Night Dark theme" width="49%" />
</p>

---

## Quick start

### 1. Install the Linux tools StepMurmur needs

StepMurmur uses `wl-clipboard` to handle the clipboard, `ydotool` to paste into Wayland apps, and PipeWire or PulseAudio for your microphone.

**Arch / CachyOS / EndeavourOS**
```bash
sudo pacman -S wl-clipboard ydotool pipewire-pulse
```

**Ubuntu / Debian / Pop!_OS**
```bash
sudo apt install wl-clipboard ydotool libpulse0 pipewire-audio
```

**Fedora**
```bash
sudo dnf install wl-clipboard ydotool pipewire-pulseaudio
```

Optional for KDE Plasma Wayland: install `kdotool` so StepMurmur can detect terminal windows and paste with `Ctrl+Shift+V` instead of `Ctrl+V`.

### 2. Enable global hotkeys and pasting

Add your user to the `input` group so StepMurmur can listen for your push-to-talk key in any app, then enable the `ydotool` background service:

```bash
sudo usermod -aG input "$USER"
systemctl --user enable --now ydotool
```

Log out and log back in once so the new `input` group takes effect.

### 3. Download and run the AppImage

1. Grab `StepMurmur-x86_64.AppImage` from the [latest GitHub Release](https://github.com/definitelynotguru/StepMurmur/releases/latest).
2. Make it executable and start it:

```bash
chmod +x StepMurmur-*-x86_64.AppImage
./StepMurmur-*-x86_64.AppImage
```

Want a menu shortcut with the StepFun icon? Run the desktop helper script from this repo, passing the path to your AppImage or binary:

```bash
./packaging/linux/install-desktop.sh /path/to/StepMurmur-x86_64.AppImage
```

### 4. Add your StepFun API key

1. Open the **Settings** tab in StepMurmur.
2. Paste your StepFun API key and click **Save Key** (or export `STEPFUN_API_KEY` in your shell).
3. Choose the **Channel** that matches where you created your key (see the table below).
4. Click **Test Connection**. When it turns green (`CONNECTED`), you are ready to dictate.

---

## How to use it

| Action | Default key | What happens |
|---|---|---|
| **Push-to-talk** | Hold `Right Alt` | Records while held. Release to transcribe and paste. |
| **Hands-free mode** | Double-tap `Right Alt` | Keeps recording until you tap `Right Alt` again. |
| **Voice Edit ("Hey Step")** | Hold `Right Ctrl` | Rewrites your selected text, or answers a spoken prompt in a card. |
| **Cancel** | `Esc` | Stops and discards the current recording. |

You can rebind both keys anytime in **Settings**.

---

## Which StepFun channel should I pick?

Pick the option in **Settings > Channel** that matches your StepFun account:

| Channel | Billing | Speech models available |
|---|---|---|
| **Step Plan .ai** or **Step Plan .com** | Uses your Step Plan quota | `StepAudio 2.5 (SSE)` |
| **API .ai** or **API .com** | Pay-as-you-go per token | `StepAudio 2.5 (SSE)`, `StepAudio 3 Max (SSE)`, `StepAudio 2.5 (WS)` live streaming |
| **Custom** | Your own compatible URL | Depends on your endpoint |

Pick `.ai` for global StepFun accounts (`platform.stepfun.ai`) or `.com` for China accounts (`platform.stepfun.com`).

---

## Command line options

You can control a running StepMurmur instance from scripts or desktop shortcuts:

```text
stepmurmur                Open the dashboard and floating pill (focuses the running window)
stepmurmur --background   Start hidden in the system tray with the floating pill
stepmurmur --toggle       Start or stop dictation on the running instance
stepmurmur --voice-edit   Start or stop Voice Edit on the running instance
stepmurmur --show-pill    Show the floating pill
stepmurmur --hide-pill    Hide the floating pill
```

---

## Build from source

You need Rust 1.100+ and the Linux development headers for Wayland, xkbcommon, and PulseAudio.

```bash
git clone https://github.com/definitelynotguru/StepMurmur.git
cd StepMurmur
cargo build --release --bin stepmurmur
./target/release/stepmurmur
```

### Build an AppImage locally

Install `appimagetool`, then run:

```bash
./packaging/linux/build-appimage.sh
```

The AppImage and its `.sha256` checksum are written to `dist/`.

### Run checks and headless UI renders

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Render any UI screen headlessly with Rune
cargo run -p stepmurmur-app -- --list-scenes
cargo run -p stepmurmur-app -- --scene history-light --snap /tmp/history.png
```

---

## Project structure

```text
crates/
├── stepmurmur-core/   # Dictation state machine, StepFun API clients, config, presets, shortcuts, SQLite store
└── stepmurmur-app/    # Rune GPU UI (floating pill, dashboard, animations, tray) and Linux Wayland integration
assets/
├── brand/             # StepFun-branded app icon (PNG/SVG) and monochrome marks
├── screenshots/       # UI screenshots shown above
└── sounds/            # Short start, stop, complete, cancel, and error earcon WAVs
packaging/linux/       # AppImage builder, AppRun, .desktop launcher, and desktop install helper
```

## License

MIT. See [LICENSE](LICENSE).
