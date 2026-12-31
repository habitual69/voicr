<div align="center">

<img src="icons/voicr.png" alt="voicr" width="96" />

<h1>voicr</h1>

<p><strong>Press a key. Speak. Release. Your words appear wherever your cursor is.</strong><br>
No GUI. Runs entirely on your machine — or via Groq, OpenAI, Sarvam, or a custom cloud endpoint for faster cold-start.</p>

[![Release](https://img.shields.io/github/v/release/habitual69/voicr?style=flat-square&color=4a90d9)](https://github.com/habitual69/voicr/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-green?style=flat-square)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange?style=flat-square&logo=rust)](https://www.rust-lang.org)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20macOS%20%7C%20Windows-blue?style=flat-square)](#installation)

</div>

---

<div align="center">
  <img src="video/demo.gif" alt="voicr demo" width="700" />
</div>

---

## Why voicr?

Most voice-to-text tools on the market are either a polished but closed, cloud-only, subscription product ([Wispr Flow](https://wisprflow.ai)), or an open, hybrid local/cloud tool wrapped in a full Electron desktop app ([OpenWhispr](https://github.com/OpenWhispr/openwhispr)). voicr takes a different shape entirely: **headless by default**. It's a single static binary that runs as a background daemon — no Electron, no main window to manage. On Windows you can optionally show a native tray icon and a draggable floating status badge; on every platform a small local Web UI is there when you need it.

It's built by a developer, for developers who want a tool that gets out of the way. Set it up once — pick a local model or a cloud provider (Groq, OpenAI, Sarvam, or your own OpenAI-compatible endpoint) — and forget it exists. From then on it's just a hotkey: hold it, talk, release, and the words land wherever your cursor already is — terminal, editor, browser, anywhere.

The optional configuration UI is a tiny page served directly by the daemon itself (`http://127.0.0.1:7898`) — open it in any browser only when you need to change a setting; it adds no runtime overhead when you don't.

It runs as a **background daemon** you control with a hotkey or a Unix socket. Hold `Ctrl+Space`, speak, release — the transcription is pasted directly into whatever window is focused. No switching apps. No clicking. Just talk.

```
Hold Ctrl+Space → speak → release → text appears in your editor / terminal / browser
```

Run **fully offline** with a local model, or add `--cloud` to route transcription through Groq, OpenAI, Sarvam, or a custom endpoint for near-instant results without downloading any model.

---

## Features

- **Hold-to-talk hotkey** — configurable combo (`Ctrl+Space` by default), pastes into the active window automatically
- **Desktop tray icon (Windows)** — animated status icon (idle pulse, red recording, transcribing spinner) and a quick menu for start/stop, model switching, settings, and quit
- **Floating desktop badge (Windows)** — a draggable, always-on-top status badge; click/right-click for the same quick menu, drag anywhere and the position is remembered
- **Per-language hotkeys** — bind extra combos to specific models (`ctrl+alt+h` → Hindi, `ctrl+alt+a` → Assamese); the model preloads while you speak
- **Auto language routing** — an optional VoxLingua107 ECAPA detector listens ~1.5 s into the take and switches to the matching IndicConformer model while you keep speaking
- **Vocabulary & snippets** — deterministic whole-word replacements such as `github => GitHub` or canned signature expansions, applied to local and cloud transcripts
- **Daemon mode** — persistent background process, scriptable over a Unix socket with newline-delimited JSON
- **Local Web UI** — token-protected dashboard (`http://127.0.0.1:7898`) with grouped categories and an Overview page showing live daemon state, loaded/default models, hotkeys, profiles, and routing status; per-language profile editor, vocabulary/snippet editor, detector download, and automatic restart when a setting needs one
- **Per-take model routing** — profile and auto-routing choices apply to the current take only; the global hotkey always returns to your default model
- **No clipped words or stray spaces** — the microphone stays warm with a 300 ms pre-roll and a tail flush; on Windows/macOS the trigger key is swallowed instead of typing into the focused app
- **Multiple engines** — Parakeet, Moonshine (streaming), SenseVoice, GigaAM, IndicConformer, Whisper (including custom `.bin` auto-discovery)
- **Multi-provider Cloud mode** — route transcription through **Groq**, **OpenAI**, **Sarvam AI**, or any custom OpenAI-compatible endpoint with dynamic model fetching
- **Auto-start on login** — single-command or one-click toggle to automatically start voicr when logging into your desktop
- **Multilingual paste** — auto-detects Unicode text and uses clipboard + Ctrl+V; ASCII text uses zero-latency keystroke typing
- **Voice Activity Detection** — silence filtering for `--auto-stop` transcription mode
- **Transcription history** — SQLite-backed log with search, export, and retention policies
- **Fully offline option** — local inference, no API keys, no telemetry
- **Single binary** — one file, no runtime dependencies, works on Linux / macOS / Windows

---

## What's new

- **Redesigned Web UI** — grouped sidebar, an Overview dashboard with live daemon state, consistent section labels, and automatic save → restart → reload when a setting needs a fresh process.
- **Per-language hotkeys** — bind a shortcut per model. Profile takes are per-take, so a profile no longer changes the model used by the default `Ctrl+Space`.
- **Auto language routing** — a VoxLingua107 detector listens ~1.5 s into the take and switches to a downloaded IndicConformer model while you keep speaking; low-confidence takes keep the current model.
- **Vocabulary & snippets** — deterministic whole-word replacements (`github => GitHub`, canned signatures) applied to local and cloud output, plus fuzzy custom words.
- **Desktop status icons (Windows)** — a tray icon and a draggable floating badge with animated idle/recording/transcribing states and a shared quick menu.
- **Cleaner audio** — warm microphone with a 300 ms pre-roll and tail flush; on Windows/macOS the hotkey trigger key is suppressed so `Ctrl+Space` no longer inserts spaces while you talk.

---

## Installation

### Download a pre-built binary

Go to the [latest release](https://github.com/habitual69/voicr/releases/latest) and grab the binary for your platform.

**Linux (x86_64)**
```bash
curl -L https://github.com/habitual69/voicr/releases/latest/download/voicr-linux-x86_64 -o voicr
chmod +x voicr
sudo mv voicr /usr/local/bin/
```

**macOS (Apple Silicon)**
```bash
curl -L https://github.com/habitual69/voicr/releases/latest/download/voicr-macos-arm64 -o voicr
chmod +x voicr
sudo mv voicr /usr/local/bin/
```

**macOS (Intel)**
```bash
curl -L https://github.com/habitual69/voicr/releases/latest/download/voicr-macos-x86_64 -o voicr
chmod +x voicr
sudo mv voicr /usr/local/bin/
```

**Windows (x86_64)**

Download `voicr-windows-x86_64.exe`, rename it to `voicr.exe`, and move it to a folder in your `%PATH%` (e.g. `C:\Windows\System32\`).

> **Note:** On Linux and macOS the daemon listens on a per-user Unix socket (`$XDG_RUNTIME_DIR/voicr/voicr.sock`, falling back to a per-user temp directory) with `0600` permissions. On Windows it uses the `\\.\pipe\voicr` named pipe, which only your account can open. If two people are logged in to the same PC, the second one needs a different name: `voicr daemon --socket \\.\pipe\voicr-second` and `voicr send ... --socket \\.\pipe\voicr-second`.
>
> Each release includes a `SHA256SUMS` file to check downloads against.

### Build from source

Requires [Rust](https://rustup.rs/). The version is pinned in `rust-toolchain.toml`, and rustup installs it on the first build. (cargo 1.100 and later cannot build the current ONNX Runtime bindings.)

The default build includes the CPU Whisper backend (whisper.cpp), which needs CMake and libclang for bindgen:

```bash
# Linux (Debian/Ubuntu)
sudo apt-get install -y libasound2-dev pkg-config cmake libclang-dev

# macOS
xcode-select --install        # clang + libclang
brew install cmake            # if not already installed

# Windows
# Install Visual Studio Build Tools (Desktop development with C++) and LLVM,
# then set LIBCLANG_PATH to the LLVM bin directory (contains libclang.dll).

git clone https://github.com/habitual69/voicr
cd voicr
cargo build --release
# binary at: target/release/voicr
```

To build without CPU Whisper (and without the libclang/CMake requirement):
```bash
cargo build --release --no-default-features
```

The default build includes a CPU-only Whisper backend (whisper.cpp), so the multilingual Whisper models — including Hindi, Bengali, Tamil, Telugu, Marathi, Gujarati, Kannada, Malayalam, Punjabi, Urdu, Assamese and Sindhi — run without a GPU.

For Vulkan-accelerated Whisper on Linux/Windows (or Metal on macOS), build with the GPU backend:
```bash
cargo build --release --features whisper
```
This requires the Vulkan SDK (`libvulkan-dev` + `glslang-tools` on Ubuntu).

---

## Quick Start

```bash
# 1. Download a model
voicr model download parakeet-tdt-0.6b-v3

# 2. Run — hold Ctrl+Space, speak, release
voicr

# 3. Or run as a daemon and control it from anywhere
voicr daemon
voicr send toggle        # start recording
voicr send toggle        # stop and transcribe

# 4. Open the Web UI at the address this prints
voicr ui                 # http://127.0.0.1:7898/?token=...
```

On Windows the daemon also shows a tray icon and a floating desktop badge by default. Right-click either for Start/Stop, model switching, settings, and quit; drag the floating badge anywhere and its position is remembered. Both can be turned off under **System → Desktop icons**.

> On Windows/macOS, holding `Ctrl+Space` no longer types spaces into the focused app: the trigger key is swallowed by the hotkey listener.

---

## Guides

### Desktop status icons (Windows)

The daemon starts both desktop helpers by default. Enable or disable each under **System → Desktop icons** (saving restarts the daemon automatically).

**Tray icon** — in the notification area (Windows 11 may hide new icons in the overflow; pin it to keep it visible):
- double-click → open the Web UI
- right-click → Start/Stop, Model submenu, Open settings, Quit voicr

**Floating badge** — an always-on-top circle you can place anywhere:
- green pulse = idle · red pulse = recording · blue spinner = transcribing · amber = model loading
- drag with the left mouse button to move it; the position is saved to `[float] x/y`
- left-click or right-click (without dragging) → quick menu
- **Hide floating icon** in its menu turns it off; re-enable it in System
- clicks outside the circle pass through to whatever is underneath

Both helpers are currently Windows-only; Linux and macOS use the Web UI.

### Per-language hotkeys

1. Open the Web UI → **Hotkey**.
2. Under **Per-language profiles**, click **+ Add profile**.
3. Click the shortcut box and press the keys you want to hold (for example `Ctrl+Alt+H`), then pick the model (for example `indicconformer-120m-hi`).
4. Press **Save**. The daemon restarts automatically.

Hold the profile combo to record with that model. The choice is per-take: the next global `Ctrl+Space` take returns to your default model. A profile cannot reuse the global combo; duplicates are ignored with a warning.

### Vocabulary & snippets

Open **Transcription → Whole-word replacements** and add one rule per line:

```text
github => GitHub
voicr => Voicr
my signature => Best regards, Arbind
```

Matching is case-insensitive and whole-word; longer phrases win over shorter ones, and punctuation around a match is preserved. Write `\n` in the replacement to start a new line. Rules run last, on local and cloud transcripts alike, and insert their text exactly as written. **Fuzzy custom words** in the same card correct near-misses (`Voicr`, `IndicConformer`, `Parakeet`).

### Auto language routing

1. Open **Transcription → Auto language detection**.
2. Click **Download (22 MB)** to fetch the VoxLingua107 ECAPA detector (one time).
3. Enable **Auto language detection**, set **Minimum confidence** (default `0.6`), and press **Save**.
4. Download the per-language IndicConformer models you want it to route to.

About 1.5 s into a take the detector runs. If the confidence clears the threshold and the matching `indicconformer-120m-<code>` model is downloaded, it switches while you keep speaking. The switch is per-take; your default model is unchanged. Low confidence leaves the current model alone.

Caveats: closely related languages (Hindi/Urdu/Nepali, Assamese/Bengali) and very short clips can be confused, and VoxLingua107 has no Odia label. Use per-language hotkeys where precision matters.

You can check a file directly (download the detector first):

```bash
voicr lid --file recording.wav
```

The detector is a utility model, not a transcriber — it does not appear in `voicr model list` and cannot be selected as the active model.

### Automatic restarts and reloads

Saving a setting that needs a fresh process (hotkey combo/profiles, Web UI port, tray/float toggles) restarts the daemon automatically. The page waits for the new process, then reloads; a port change moves the page to the new port. The **Restart daemon** button remains as a manual fallback. Saving settings that are read live (VAD, vocabulary, thresholds, output) refreshes the form without a restart.

Changes made with `voicr config set` and `voicr model set` reach a running daemon right away, except for those same settings that need a fresh process: for these, run `voicr send shutdown` and start the daemon again, or use the Web UI. After editing `config.toml` by hand, run `voicr send reload`.

---

## Cloud Mode (Groq, OpenAI, Sarvam AI, Custom)

Skip local model downloads and route transcription through cloud APIs for near-instant latency and high accuracy:

- **⚡ Groq:** Ultra-fast inference with `whisper-large-v3-turbo` or `whisper-large-v3`.
- **🟩 OpenAI:** Standard cloud transcription with `whisper-1`.
- **🇮🇳 Sarvam AI:** Optimized transcription for Indian languages and English using `saaras:v3`.
- **⚙️ Custom:** Any OpenAI-compatible `/audio/transcriptions` endpoint (e.g. self-hosted vLLM or LocalAI).

### Setup via Web UI
Open the Web UI (`http://127.0.0.1:7898`) while the daemon is running, head to the **Cloud** tab, select your provider, enter your API key, and click **"Fetch Models"** to automatically load available models.

### Setup via CLI
```bash
# Choose provider: groq, openai, sarvam, or custom
voicr config set cloud.provider groq
voicr config set cloud.groq_api_key YOUR_GROQ_KEY
voicr config set cloud.model whisper-large-v3-turbo

# For OpenAI:
voicr config set cloud.provider openai
voicr config set cloud.openai_api_key YOUR_OPENAI_KEY
voicr config set cloud.model whisper-1

# For Sarvam AI:
voicr config set cloud.provider sarvam
voicr config set cloud.sarvam_api_key YOUR_SARVAM_KEY
voicr config set cloud.model saaras:v3

# Enable cloud mode permanently
voicr config set cloud.enabled true
```

**Use:**
```bash
voicr --cloud                          # hold-to-talk, cloud transcription
voicr --cloud hotkey                   # hotkey mode via cloud
voicr --cloud daemon                   # daemon mode via cloud
voicr --cloud transcribe               # one-shot via cloud
```

---

## Commands

### Default mode

```bash
voicr          # hold-to-talk with auto-paste (Ctrl+Space)
```

On first run, voicr downloads the recommended model automatically. After that, just hold the hotkey and speak.

### `voicr daemon`

Starts a background daemon that listens on a Unix socket (or named pipe) for commands. The command returns once the daemon is running, and reports an error if it could not start. Only one daemon can run per socket.

```bash
voicr daemon                          # default per-user socket (see below)
voicr daemon --socket /run/voicr.sock # custom socket path
voicr daemon --foreground             # stay attached to the terminal
```

The daemon loads the configured model at startup, then waits for commands. Transcription results are broadcast to all connected clients. With `--foreground` they are also printed to stdout (useful for piping). The background daemon writes its messages, but never what you said, to `daemon.log` in the data directory.

If a transcription fails, for example because the cloud provider cannot be reached, the recording is kept in the history as "(transcription failed, recording kept)", so nothing you said is lost.

### `voicr send <command>`

Sends a command to a running daemon.

```bash
voicr send start           # start recording
voicr send stop            # stop recording and transcribe
voicr send toggle          # start if idle, stop if recording
voicr send cancel          # cancel recording without transcribing
voicr send status          # query current state
voicr send reload          # re-read the config file
voicr send shutdown        # shut the daemon down

# wait for and print the result
voicr send toggle --wait
```

### `voicr transcribe`

One-shot: record from microphone, transcribe, print result.

```bash
voicr transcribe                      # record until Ctrl+C (5 min safety cap)
voicr transcribe --duration 10        # stop after 10 seconds
voicr transcribe --auto-stop          # stop when you stop speaking
voicr transcribe --no-vad             # disable silence filtering
voicr transcribe --file audio.wav     # transcribe a WAV file
voicr transcribe --output result.txt  # save to file instead of stdout
```

### `voicr hotkey`

Push-to-talk mode with a custom hotkey combo.

```bash
voicr hotkey                          # uses configured combo
voicr hotkey --combo "alt+shift+r"    # override combo
voicr hotkey --no-paste               # print to stdout instead of pasting
```

### `voicr lid`

Identify the spoken language in a WAV file with the VoxLingua107 detector.

Download the detector once from the Web UI (**Transcription → Auto language detection → Download**), then:

```bash
voicr lid --file recording.wav        # prints the top languages and confidence
```

The detector is a utility model, not a transcriber; it is hidden from `voicr model list` and cannot be selected with `voicr model set`.

### `voicr model`

```bash
voicr model list                      # list all models with status
voicr model download <id>             # download a model
voicr model set <id>                  # set as active model
voicr model delete <id>               # delete a downloaded model
voicr model info <id>                 # show model details
```

### `voicr config`

```bash
voicr config show                     # print current config
voicr config set <key> <value>        # update a setting
voicr config path                     # print config file location
```

### `voicr history`

```bash
voicr history list                    # list recent transcriptions
voicr history list --limit 50         # show more entries
voicr history get <id>                # show full text of an entry
voicr history save <id>               # toggle saved/starred status
voicr history delete <id>             # delete an entry
voicr history export                  # export all history as JSON
voicr history export --output out.json
```

### `voicr ui`

```bash
voicr ui                              # print the Web UI address, including its access token
```

### `voicr devices`

```bash
voicr devices                         # list audio input/output devices
```

### `voicr autostart`

Manage automatic startup on system login:

```bash
voicr autostart enable                # enable launch on system login
voicr autostart disable               # disable launch on system login
voicr autostart status                # print current autostart status
```

---

## Web Configuration UI

When the daemon is running, voicr serves a dark, console-style configuration dashboard locally at:

```
http://127.0.0.1:7898
```

> **Access token required.** Every route — the page itself and all `/api/*` endpoints — needs the token: open the URL printed by `voicr ui` (the token is also stored in `ui_token` inside the voicr data directory with owner-only permissions). Without it you get a 401. The token is never written to the log.

The dashboard is a single self-contained page served directly from the binary: all styles are precompiled and inlined, so it renders identically with no internet access (fonts load as a progressive enhancement).

The sidebar is grouped into **Workspace**, **Recognition**, **Capture**, **Text & delivery**, and **Services & system**. A new **Overview** page shows the live daemon state (idle / recording / transcribing), the loaded and default models, the global hotkey, language profiles, and auto-routing status, with shortcuts into each category. A live status pill in the header is fed by `/api/status`.

- **Model** — a model gallery with per-model status badges (Loaded / Ready on disk / Downloading / Not downloaded), architecture captions, disk sizes, a live search filter, and explicit **Download / Switch to** buttons. A **Local | Cloud** banner on the same page toggles the active transcription mode
- **Hotkey / Audio / Transcription / Output / History** — settings cards with hints for every option. **Hotkey** also has a per-language profile editor (click-to-record shortcut + model picker), and **Transcription** has the vocabulary/snippet editor (`heard phrase => replacement`), fuzzy custom words, and the auto-language-detection card (toggle, confidence, detector download). The **History** page also lists recent transcriptions (search, audio playback, star, delete) backed by `/api/history`
- **Downloads & retention** — every transcription made in daemon, hotkey, or one-shot mode is archived to the local SQLite history when `history.enabled` is on. Model downloads are checked against known SHA-256 checksums, retried after an interruption, and can be cancelled
- **Cloud** — provider selection (Groq, OpenAI, Sarvam AI, Custom) with API keys and dynamic **Fetch Models**
- **System** — autostart-on-login toggle, the Web UI port, and toggles for the tray icon and floating desktop badge

Changes are staged in the browser; press **Save** (or `Ctrl+S`) to write them. Only the settings you changed are written. Settings that need a fresh process restart the daemon automatically, and the page reloads (or moves to the new Web UI port) once the replacement is up. The **Restart daemon** button remains as a manual override. Model selection applies instantly — the daemon preloads the chosen model in the background so the next hotkey press does not wait for a load.

Auto language detection uses the VoxLingua107 ECAPA detector (~22 MB, downloaded separately). It analyzes the take while you speak and switches only when the confidence clears the threshold and the matching per-language model is already downloaded; otherwise the current model stays. Closely related languages (Hindi/Urdu/Nepali, Assamese/Bengali) and very short clips can be confused — use per-language profiles where precision matters. Odia has no detector label, so it cannot be auto-routed.

Per-language profiles let one key be bound per model (for example `ctrl+alt+h` → Hindi, `ctrl+alt+a` → Assamese). Pressing a profile combo selects and preloads that model while the take is being recorded, so the model load overlaps with speech instead of delaying the result.

Vocabulary replacements are deterministic, case-insensitive, whole-word phrase swaps applied to local and cloud transcripts alike: `github => GitHub`, `my signature => Best regards, Arbind`. Longer phrases win over shorter ones, and punctuation around a match is preserved.

The daemon keeps the microphone stream warm between takes with a 300 ms pre-roll and a short tail flush on release, so the first and last words are not clipped by hotkey latency. A change to the configured input device is picked up on the next recording.

---

## Models

| ID | Name | Size | Languages | Notes |
|----|------|------|-----------|-------|
| `moonshine-tiny-streaming-en` | Moonshine V2 Tiny | 31 MB | English | Ultra-fast, lowest latency |
| `moonshine-base` | Moonshine Base | 58 MB | English | Fast, handles accents well |
| `moonshine-small-streaming-en` | Moonshine V2 Small | 100 MB | English | Great speed/accuracy balance |
| `moonshine-tiny` | Moonshine Tiny (EN) | 106 MB | English | CPU-only, ultra-low RAM |
| `moonshine-tiny-ar` | Moonshine Tiny (AR) | 144 MB | Arabic | CPU-only, ultra-low RAM |
| `moonshine-tiny-zh` | Moonshine Tiny (ZH) | 144 MB | Chinese | CPU-only, ultra-low RAM |
| `moonshine-tiny-ja` | Moonshine Tiny (JA) | 144 MB | Japanese | CPU-only, ultra-low RAM |
| `moonshine-tiny-ko` | Moonshine Tiny (KO) | 144 MB | Korean | CPU-only, ultra-low RAM |
| `moonshine-tiny-uk` | Moonshine Tiny (UK) | 144 MB | Ukrainian | CPU-only, ultra-low RAM |
| `moonshine-tiny-vi` | Moonshine Tiny (VI) | 144 MB | Vietnamese | CPU-only, ultra-low RAM |
| `sense-voice-int8` | SenseVoice | 160 MB | EN / ZH / JA | CJK + English specialist |
| `moonshine-medium-streaming-en` | Moonshine V2 Medium | 192 MB | English | Near-Parakeet accuracy |
| `gigaam-v3-e2e-ctc` | GigaAM v3 | 225 MB | Multilingual | Strong on Russian |
| `parakeet-tdt-0.6b-v2` | Parakeet V2 | 473 MB | English | Best English accuracy |
| `parakeet-tdt-0.6b-v3` ⭐ | Parakeet V3 | 478 MB | 25 European | Best overall — recommended |
| `tiny` | Whisper Tiny | 75 MB | 100+ | CPU-friendly; low accuracy for Indian languages |
| `base` | Whisper Base | 142 MB | 100+ | Low RAM; use Small for Hindi |
| `small` | Whisper Small | 487 MB | 100+ | Multilingual; fallback for languages not covered by IndicConformer |
| `medium` | Whisper Medium | 492 MB | 100+ | Higher accuracy, slower |
| `large` | Whisper Large | 1100 MB | 100+ | Max accuracy, slow |
| `turbo` | Whisper Turbo | 1600 MB | 100+ | Balanced large variant |
| `breeze-asr` | Breeze ASR | 1080 MB | ZH-TW / EN | Taiwanese Mandarin specialist |

⭐ Recommended starting point. Whisper runs on CPU by default (no GPU needed); `--features whisper` adds Vulkan/Metal acceleration. Whisper supports 100+ languages including Hindi, Bengali, Tamil, Telugu, Marathi, Gujarati, Kannada, Malayalam, Punjabi, Urdu, Assamese and Sindhi.

The `moonshine-tiny*` models are CPU-only ONNX models (106–144 MB on disk) and are intended for low-spec machines: 8 GB of RAM and no GPU is sufficient. They are language-specific, so pick the model matching the speech (EN, AR, ZH, JA, KO, UK, or VI). They are downloaded as a small ONNX encoder/decoder pair plus a tokenizer, not a single archive.

For **Hindi, Bengali, Gujarati, Kannada, Malayalam, Marathi, Odia, Punjabi, Tamil, Telugu, Urdu and Assamese**, use **IndicConformer 120M** (recommended): fast CPU-only CTC models, ~470 MB each, about **0.6 s for a 12 s clip** and ~630 MB RAM. Whisper Small is a fallback for languages not covered by IndicConformer; Whisper Tiny/Base are faster but less accurate, and Base may render Hindi in Urdu script.

### IndicConformer 120M (recommended for Indian languages)

Per-language CPU-only CTC models. Download only the language you need:

| ID | Language |
|----|----------|
| `indicconformer-120m-as` | Assamese |
| `indicconformer-120m-bn` | Bengali |
| `indicconformer-120m-gu` | Gujarati |
| `indicconformer-120m-hi` | Hindi |
| `indicconformer-120m-kn` | Kannada |
| `indicconformer-120m-ml` | Malayalam |
| `indicconformer-120m-mr` | Marathi |
| `indicconformer-120m-or` | Odia |
| `indicconformer-120m-pa` | Punjabi |
| `indicconformer-120m-ta` | Tamil |
| `indicconformer-120m-te` | Telugu |
| `indicconformer-120m-ur` | Urdu |

```bash
voicr model download indicconformer-120m-hi
voicr model set indicconformer-120m-hi
```

Models are derived from AI4Bharat's IndicConformer (MIT); the ONNX conversions are by `sulabhkatiyar` and licensed **CC-BY-4.0** — attribution is required when redistributing them.

Models are stored in `~/.local/share/voicr/models/` on Linux (`~/Library/Application Support/voicr/models/` on macOS) or `%LOCALAPPDATA%\voicr\models\` (Windows).

---

## Configuration

Config file location:
```bash
voicr config path
# ~/.config/voicr/config.toml  (Linux)
# ~/Library/Application Support/voicr/config.toml  (macOS)
# %APPDATA%\voicr\config.toml  (Windows)
```

The environment variables `VOICR_CONFIG_DIR` and `VOICR_DATA_DIR` override the config directory and the directory for models, history and recordings.

Full config with defaults:
```toml
[audio]
vad_enabled = true              # silence filtering for --auto-stop transcription
vad_threshold = 0.3             # VAD sensitivity (0.0–1.0, lower = more sensitive)
vad_hangover_frames = 8         # silence frames before stopping (1 frame = 30ms)
vad_prefill_frames = 5          # lead-in frames captured before speech onset
max_duration_secs = 0           # max recording length in seconds for one-shot transcription
                                # (0 = 5-minute safety cap)
device = ""                     # audio device name (empty = system default)

[model]
selected = ""                   # active model ID
unload_timeout = "never"        # when to unload model from memory after use
                                # values: never | immediately | 2min | 5min | 10min | 15min | 1h

[transcription]
language = "auto"               # language code or "auto" for detection
translate_to_english = false    # translate to English (Whisper only)
custom_words = []               # fuzzy-correct near-misses (e.g. ["Alice", "Bob"])
filter_filler_words = true      # remove um/uh/etc from output
word_correction_threshold = 0.3
app_language = "auto"           # language whose filler words are removed when the
                                # transcription language is not known
auto_route = false              # detect the language mid-take and switch models
lid_threshold = 0.6             # detector confidence needed before switching

# Deterministic whole-word replacements / snippets, applied to every
# transcript (local and cloud). Case-insensitive; longer phrases win.
[[transcription.replacements]]
from = "github"
to = "GitHub"

[[transcription.replacements]]
from = "my signature"
to = "Best regards, Arbind"

[history]
enabled = true                  # save transcriptions to local SQLite database
limit = 100                     # max entries to keep (only with preserve_limit)
retention = "months3"           # how long to keep entries
                                # values: never | preserve_limit | 3days | 2weeks | 3months

[output]
method = "stdout"               # stdout: hotkey takes are pasted into the focused window,
                                #   other results are printed
                                # clipboard: copy only
                                # file: append to file_path only
file_path = ""                  # path when method = "file"
append_newline = true
append_trailing_space = false

[hotkey]
combo = "ctrl+space"            # global hotkey combo

# Extra hold-to-talk combos. Pressing one records with that model for the
# current take only; the global combo keeps the default model.
# The Web UI applies profile changes by restarting the daemon automatically.
[[hotkey.profiles]]
combo = "ctrl+alt+h"
model = "indicconformer-120m-hi"

[[hotkey.profiles]]
combo = "ctrl+alt+a"
model = "indicconformer-120m-as"

[tray]
enabled = true                  # animated status icon + quick menu (Windows)
                                # Linux/macOS: native tray backends are not included yet

[float]
enabled = true                  # draggable always-on-top status badge (Windows)
# x = 1632                      # saved automatically when you drag the badge
# y = 802

[web]
enabled = true                  # serve the local config UI
port = 7898

[cloud]
enabled = false                 # use cloud transcription instead of a local model
provider = "groq"               # groq | openai | sarvam | custom
model = "whisper-large-v3-turbo"
groq_api_key = ""               # console.groq.com
openai_api_key = ""             # platform.openai.com
sarvam_api_key = ""             # dashboard.sarvam.ai
custom_api_key = ""             # for a custom OpenAI-compatible endpoint
```

### Common config examples

```bash
# Set active model
voicr config set model.selected parakeet-tdt-0.6b-v3

# Use a specific microphone
voicr devices                               # find device name
voicr config set audio.device "HyperX SoloCast"

# Unload model 5 minutes after last use (saves RAM)
voicr config set model.unload_timeout 5min

# Transcribe in Spanish
voicr config set transcription.language es

# Tune silence detection for --auto-stop
voicr config set audio.vad_hangover_frames 8    # 240ms (default, snappy)
voicr config set audio.vad_hangover_frames 15   # 450ms (more forgiving pauses)

# Keep recordings for 2 weeks only
voicr config set history.retention 2weeks

# Enable cloud mode permanently
voicr config set cloud.groq_api_key YOUR_KEY
voicr config set cloud.enabled true

# Auto language routing (download the detector in the Web UI first)
voicr config set transcription.auto_route true
voicr config set transcription.lid_threshold 0.6

# Collect everything in a file instead of pasting it
voicr config set output.file_path ~/notes.txt
voicr config set output.method file

# Desktop status icons (Windows; restart the daemon after CLI changes)
voicr config set tray.enabled false
voicr config set float.enabled false

# Replacements and profiles are arrays; edit them in the Web UI or config.toml.
```

> A running daemon picks up `voicr config set` changes immediately, except for the hotkeys, the Web UI port and the desktop icons. For those, restart it with `voicr send shutdown` and `voicr daemon`, or use the Web UI, which restarts it automatically.

---

## Daemon protocol

The daemon speaks newline-delimited JSON over a Unix socket (or named pipe). Any number of clients can connect simultaneously — events are broadcast to all. A client that stops reading is disconnected once 256 events are waiting for it.

### Commands (client → daemon)

```json
{"cmd":"start"}
{"cmd":"stop"}
{"cmd":"toggle"}
{"cmd":"cancel"}
{"cmd":"status"}
{"cmd":"models"}
{"cmd":"set","key":"model.selected","value":"parakeet-tdt-0.6b-v3"}
{"cmd":"reload"}
{"cmd":"shutdown"}
```

### Events (daemon → clients)

```json
{"type":"recording","state":"started"}
{"type":"recording","state":"stopped"}
{"type":"recording","state":"cancelled"}
{"type":"transcribing"}
{"type":"transcription","text":"Hello, world."}
{"type":"model_status","status":"loading","model_id":"parakeet-tdt-0.6b-v3"}
{"type":"model_status","status":"loaded","model_id":"parakeet-tdt-0.6b-v3","model_name":"Parakeet V3"}
{"type":"model_status","status":"unloaded"}
{"type":"models","models":[{"id":"parakeet-tdt-0.6b-v3","name":"Parakeet V3","is_downloaded":true,...}]}
{"type":"ok","message":"Set model.selected = parakeet-tdt-0.6b-v3"}
{"type":"status","state":"idle","model":"parakeet-tdt-0.6b-v3"}
{"type":"error","message":"..."}
{"type":"shutdown"}
```

### Integrations

**Auto-type transcriptions (X11)** — replace the socket path with the one the
daemon prints at startup (default: `$XDG_RUNTIME_DIR/voicr/voicr.sock`).
```bash
voicr daemon
nc -U "$XDG_RUNTIME_DIR/voicr/voicr.sock" | while IFS= read -r line; do
  text=$(echo "$line" | jq -r 'select(.type=="transcription") | .text')
  [ -n "$text" ] && xdotool type --clearmodifiers "$text"
done
```

**Hotkey daemon (`sxhkd`)**
```
# ~/.config/sxhkd/sxhkdrc
super + space
    echo '{"cmd":"toggle"}' | nc -U "$XDG_RUNTIME_DIR/voicr/voicr.sock"
```

**Pipe to an LLM**
```bash
voicr transcribe | llm "answer concisely:"
```

---

## Autostart (systemd)

```ini
# ~/.config/systemd/user/voicr.service
[Unit]
Description=voicr speech-to-text daemon
After=sound.target

[Service]
ExecStart=/usr/local/bin/voicr daemon --foreground
# For cloud mode: ExecStart=/usr/local/bin/voicr --cloud daemon --foreground
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
```

```bash
systemctl --user enable --now voicr
systemctl --user status voicr
```

---

## License

MIT
