## What's New in v0.5.0

### Added
- TinyASR models: 38 downloads of 36–46 MB for about 70 languages, fast on a CPU and light on memory. Models with several languages detect which one is spoken, or follow `transcription.language`. Parakeet V3 stays the default.
- A new app icon: a V drawn from sound-wave bars. The Windows program icon now has every size from 16 to 256 px, and the tray icon shows the same mark.
- Windows: the floating badge is now five small animated dots that turn into a moving wave of colour while you speak.
- Web UI: more languages in the Language list.
- One-line install and update commands for Windows, Linux and macOS.
- A new README with screenshots of the settings page.

### Faster
- Windows: text is pasted as soon as the hotkey is released, instead of after a fixed 0.28 s.
- The language detector no longer runs for takes that use a TinyASR model, which detects the language itself.

### Behaviour changes
- `output.method` now applies everywhere. With `clipboard` or `file`, hotkey takes are copied or written to the file **instead of** being pasted. The default, `stdout`, still pastes them.
- Whole-word replacements run last and insert their text exactly as written, including line breaks. An empty replacement deletes the phrase.
- `transcription.app_language` defaults to `auto`. `en`, the old default, is treated the same way, so English filler words such as "um" are no longer removed from other languages.
- `voicr daemon` returns once the daemon is running and fails if it could not start. The background daemon no longer writes transcripts to its log.
- The Web UI address with its token is printed by `voicr daemon` and the new `voicr ui`, and is no longer logged.
- Invalid values are rejected by `voicr config set`, the socket and the Web UI. A config file that cannot be read is reported with its name.
- The `partial_size` field is gone from the `models` response.

### Fixed: recording and transcription
- A microphone that is unplugged, fails or silently stalls no longer blocks the daemon. It is reopened for the next take, also when the default device or the setting changes.
- A failed transcription keeps the recording in the history instead of losing it.
- Fuzzy custom words no longer replace unrelated words, swallow neighbouring words or match across punctuation, and they work with non-Latin scripts.
- "ah" and "mm" are no longer removed as filler words ("5 mm" kept only the number).
- Stereo WAV files are mixed down instead of being read at half speed. 8, 24 and 32-bit files are supported.
- An idle timeout could unload a model right after it was preloaded.
- Sarvam AI is sent only the language codes it accepts.

### Fixed: daemon
- Start, stop, cancel and language detection can no longer overlap. A late language detection cannot change the model of a later take.
- Windows: a script that captures the output of `voicr daemon` no longer hangs until the daemon ends.
- A second daemon stops before touching anything that belongs to the first one.
- Slow or silent clients cannot hold up the daemon or make its memory grow, and a temporary error while accepting clients no longer ends it.
- Settings changed at the same time in the Web UI, the tray menu and the command line no longer overwrite each other.

### Fixed: hotkeys and pasting
- With overlapping combos, the one with the most modifiers wins.
- Windows: modifier keys no longer get stuck after the lock screen or a UAC prompt, and locking the screen ends a held recording.
- Linux: keyboards plugged in later are recognized.
- "Stop and transcribe" in the tray and badge menus pastes into the window you were working in.
- Text with several lines is pasted as a whole instead of being typed with Enter after each line (Linux, macOS).
- ydotool 1.x is given key codes, which it needs for Ctrl+V.

### Fixed: other
- Model downloads are retried after an interruption and checked against SHA-256 checksums. They can be cancelled and cannot run twice at the same time.
- Web UI: saving a hotkey, port or icon setting now restarts the daemon as intended. Saving writes only what was changed. Long requests no longer block the page. The output file and the history retention can be set.
- The floating badge returns to a visible monitor if its own is disconnected, and "Loading" is shown only while a model loads.
- `voicr setup` downloads the selected model instead of always the default one.
- Autostart entries work with spaces, special characters and non-ASCII letters in the path.

### Security
- Windows: only your own account can open the control pipe.
- Linux: the setup no longer passes a file in `/tmp` to a root shell.
- Linux, macOS: the config and data directories are private to your account.

### Build
- Rust is pinned to 1.99.0, because cargo 1.100 changed the build directory in a way that the ONNX Runtime bindings do not support.
- Releases are built from the locked dependencies after all tests pass, and include `SHA256SUMS`.

---

## What's New in v0.4.1

### Changed: full Web UI redesign (dark premium theme)
- The entire dashboard (every page: Model, Hotkey, Audio, Transcription, Output, History, Cloud, System) now uses a modern dark "console-style" design — new layout with a sidebar navigation, a status header (daemon state, port, version), a sticky action footer, and emerald accent styling.
- All styling is precompiled and served locally — no CDN calls at runtime, so the UI still works with no internet (Google Fonts load as a progressive enhancement).
- Model list upgraded: per-model status badges (Loaded / Ready on disk / Downloading / Not downloaded), model architecture captions, live search filter, explicit Download / Switch to buttons (row click still works), a real "N Available" count and real on-disk storage total.
- Local / Cloud can now be toggled from the Model page banner (it edits the same form state — press Save to persist, as before).
- All previous behavior is preserved: token-authorized `apiFetch`, Save writes the whole config, Restart asks for confirmation, autostart toggle hits its own endpoint.

### Fixed: daemon shutdown hang (SIGTERM / SIGINT / `send shutdown`)
- Sending SIGTERM or SIGINT to the foreground daemon, or using the Restart button / `voicr send shutdown`, left the process running after logging "Daemon shut down" — it parked forever in the tokio runtime's blocking-pool shutdown while the web UI thread stayed parked inside tiny_http's accept loop. All shutdown entry points now arm a 250 ms forced-exit timer, so the process actually terminates; final events and log lines still complete within the grace window.

### Security: Web UI access token
- The local web UI (`http://127.0.0.1:7898`) now requires an access token. Requests to the UI page and every `/api/*` route must carry either `?token=` or `Authorization: Bearer <token>` — any local process/viewing page can no longer read the config (which contains cloud API keys) unauthenticated.
- The token is generated once at first daemon start and stored with owner-only permissions at `ui_token` inside the voicr data directory, so the URL survives daemon restarts and the Web UI restart button.
- The daemon prints the ready-to-open URL (`http://127.0.0.1:7898/?token=…`) at startup; the built-in UI sends the token automatically.

---

## What's New in v0.4.0

### Local Web UI for Settings & Configuration
- Built-in embedded web dashboard automatically served alongside `voicr daemon` (at `http://127.0.0.1:7898`).
- Configure all voicr settings visually without manually editing config files:
  - Audio input device selection with system default detection
  - Download and switch local models with live download progress bars
  - Tune VAD thresholds, hotkey combinations, and language settings
  - Single-click toggle to save settings and restart the background daemon smoothly
  - Parameter annotations and helpful hints for all configuration options
  - Proper HTTP `Cache-Control` headers ensuring the UI stays fresh across restarts

### Multi-Provider Cloud Support (Groq, OpenAI, Sarvam AI, Custom)
- Added native cloud transcription support for **OpenAI** (`whisper-1`) and **Sarvam AI** (`saaras:v3`, `saaras:v2`).
- Added support for any **Custom OpenAI-compatible** endpoint (vLLM, LocalAI, etc.).
- Embedded official provider vector logos (Groq, OpenAI, Sarvam AI) in the Web UI.
- Built **"Fetch Models"** capability to dynamically retrieve available STT models directly from the selected provider.
- Added dynamic "Current Mode" banner clearly indicating whether Local or Cloud (and which provider) is active.

### Auto-Start on System Login
- Added `voicr autostart <enable|disable|status>` CLI subcommand.
- Added one-click toggle in the Web UI under the System tab.
- Cross-platform support using XDG Autostart on Linux (`~/.config/autostart/voicr.desktop`), LaunchAgents on macOS, and Startup folder on Windows.

---

## What's New in v0.3.3

### Fix: Cloud transcription in daemon mode

Running `voicr --cloud` or `voicr daemon --cloud` would transcribe correctly but then print
`[error] No model loaded. Call ensure_model_loaded() first.` — the transcription was being
discarded. The `transcribe()` function checked for a loaded local model before routing to the
cloud path; the cloud check is now first so no local model is needed in cloud mode.

### Fix: Multilingual / Unicode text not pasting

Non-ASCII transcriptions (Hindi, Japanese, Arabic, etc.) were transcribed correctly (visible in
logs) but nothing appeared in the target window. Keystroke-simulation tools (`ydotool type`,
`xdotool type`, `dotool type`) work by replaying key codes — there are no key codes for Unicode
characters outside ASCII, so the type command silently produced nothing.

**New auto-detected paste strategy on Linux:**

| Text content | Method | Latency |
|---|---|---|
| ASCII (English etc.) | Keystroke typing (dotool → ydotool → wtype → xdotool) | Zero added latency |
| Non-ASCII (Unicode) | wtype direct typing (wlroots) or clipboard + Ctrl+V | +80 ms for clipboard settle |

English dictation is completely unaffected. Non-ASCII text is placed in the clipboard and
Ctrl+V is simulated via whichever tool is available (ydotool → xdotool → dotool).

---

## What's New in v0.3.2

### Performance: Eliminated VAD overhead in push-to-talk mode

In daemon and hotkey (hold-to-talk) modes, the recording start and stop are controlled entirely by
the key press and release — VAD has no role in those boundaries. Despite this, Silero VAD was
running ONNX inference on every 30 ms audio frame during every recording, silently dropping frames
classified as silence (natural mid-sentence pauses) and adding unnecessary CPU overhead.

**Changes:**
- Removed VAD from the daemon recording path (`do_start_recording`) — recordings are now raw and
  unfiltered, preserving natural pauses and reducing CPU usage during hold-to-talk
- Removed VAD from the standalone hotkey mode (`voicr hotkey` / default `voicr` mode) for the same reason
- Removed the VAD model download step that was triggered even in daemon/hotkey mode (saves startup time and disk I/O on first run)
- VAD is **kept** for `voicr transcribe --auto-stop`, where silence detection is genuinely needed to
  determine when to stop recording

### Configurable VAD parameters for transcribe mode

The VAD hangover and prefill were previously hardcoded at 450 ms each. They are now configurable
and the defaults have been tuned for faster response:

| Setting | Old (hardcoded) | New default | Effect |
|---------|----------------|-------------|--------|
| `audio.vad_hangover_frames` | 15 frames (450 ms) | 8 frames (240 ms) | Stops recording ~210 ms sooner after silence |
| `audio.vad_prefill_frames` | 15 frames (450 ms) | 5 frames (150 ms) | Shorter lead-in buffer |

```bash
# Tune for your environment
voicr config set audio.vad_hangover_frames 8   # 240ms silence before stopping (default)
voicr config set audio.vad_prefill_frames 5    # 150ms lead-in capture (default)
```

---

## What's New in v0.2.2

### Build Fix
- Eliminated all 21 compiler warnings from cross-platform conditional compilation by properly gating unix-only imports, types, and functions behind `#[cfg(unix)]` / `#[cfg_attr]` attributes

## What's New in v0.2.1

### Windows Icon
The Windows `.exe` now has an embedded application icon (visible in Explorer, taskbar, and Alt+Tab). macOS iconset included for `.app` bundle packaging.

### Build Improvements
- Added `build.rs` with `winresource` to embed icon and version metadata into Windows binaries
- Suppressed unused code warnings for cross-platform conditional compilation

## Installation

Download the binary for your platform, make it executable, and place it somewhere in your `$PATH`.

### Linux (x86_64)
```bash
curl -LO https://github.com/habitual69/voicr/releases/latest/download/voicr-linux-x86_64
chmod +x voicr-linux-x86_64
sudo mv voicr-linux-x86_64 /usr/local/bin/voicr
```

### macOS (Apple Silicon)
```bash
curl -LO https://github.com/habitual69/voicr/releases/latest/download/voicr-macos-arm64
chmod +x voicr-macos-arm64
sudo mv voicr-macos-arm64 /usr/local/bin/voicr
```

### macOS (Intel)
```bash
curl -LO https://github.com/habitual69/voicr/releases/latest/download/voicr-macos-x86_64
chmod +x voicr-macos-x86_64
sudo mv voicr-macos-x86_64 /usr/local/bin/voicr
```

### Windows (x86_64)
Download `voicr-windows-x86_64.exe`, rename to `voicr.exe`, and add to a folder in your `%PATH%`.

## Quick Start
```bash
voicr                    # hold-to-talk mode (downloads model on first run)
voicr model list         # see available models
voicr config show        # show current settings
voicr --help             # full help
```
