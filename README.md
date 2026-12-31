<div align="center">

<img src="icons/voicr.png" alt="voicr logo" width="112" />

# voicr

**Hold a key. Speak. Release. Your words appear at the cursor.**

Fast, private speech-to-text for every app on your computer.<br>
One small Rust program for Windows, Linux and macOS. No account, no telemetry.

[![Release](https://img.shields.io/github/v/release/habitual69/voicr?style=flat-square&color=00b37a)](https://github.com/habitual69/voicr/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/habitual69/voicr/ci.yml?branch=main&style=flat-square&label=checks)](https://github.com/habitual69/voicr/actions/workflows/ci.yml)
[![Platforms](https://img.shields.io/badge/Windows%20%7C%20Linux%20%7C%20macOS-1b2230?style=flat-square)](#install)
[![License: MIT](https://img.shields.io/badge/license-MIT-1b2230?style=flat-square)](LICENSE)

[Install](#install) · [Quick start](#quick-start) · [Settings](#settings) · [Models](#models) · [Reference](#reference)

<br>

<img src="docs/images/demo.gif" alt="Hold Ctrl+Space and speak while the voicr dots move as a coloured wave. On release, the sentence appears in the editor." width="760" />

</div>

## Install

**Windows** (PowerShell)

```powershell
irm https://github.com/habitual69/voicr/releases/latest/download/install.ps1 | iex
```

**Linux (x86_64) and macOS**

```bash
curl -fsSL https://github.com/habitual69/voicr/releases/latest/download/install.sh | sh
```

Run the same command again to update. The download is checked against its SHA-256
checksum, and your settings, models and history are kept.

<details>
<summary><b>Install options, manual download and requirements</b></summary>

<br>

**Where it goes.** An existing copy is updated where it is. Otherwise voicr is
installed to `%LOCALAPPDATA%\Programs\voicr`, which is added to your `PATH`, or to
`~/.local/bin`. Set these environment variables to change that:

| Variable | Meaning |
|---|---|
| `VOICR_INSTALL_DIR` | Install to this folder |
| `VOICR_VERSION` | Install this release, such as `v0.5.0` (the first that supports the installer) |

**Manual download.** Take the file for your system from the
[latest release](https://github.com/habitual69/voicr/releases/latest), rename it to
`voicr` (`voicr.exe` on Windows) and put it in a folder on your `PATH`. On Linux and
macOS, run `chmod +x voicr` first. `SHA256SUMS` in the same release lists the checksums.

| System | File |
|---|---|
| Windows x86_64 | `voicr-windows-x86_64.exe` |
| Linux x86_64 | `voicr-linux-x86_64` |
| macOS, Apple silicon | `voicr-macos-arm64` |
| macOS, Intel | `voicr-macos-x86_64` |

**Linux** needs glibc 2.34, OpenSSL 3, ALSA and XTest (Ubuntu 22.04, Debian 12,
Fedora 36 or newer). On first run, voicr sets up
[ydotool](https://github.com/ReimuNotMoe/ydotool) for typing and access to the
`input` group for the hotkey, and may ask for your password.

**macOS** asks for microphone access. If the hotkey does nothing, allow your terminal
under **System Settings → Privacy & Security → Accessibility**.

</details>

## Quick start

```bash
voicr              # first run: downloads the default model (478 MB), then listens
```

Hold **Ctrl+Space**, speak, and let go. The text is pasted into whatever window you
are in: editor, terminal, browser or chat.

To keep voicr running in the background instead:

```bash
voicr daemon             # start in the background
voicr autostart enable   # start when you log in
voicr ui                 # print the address of the settings page
```

## Why voicr

| Feature | What it means for you |
|---|---|
| 🔒 **Private by default** | Speech is recognized on your computer. Audio leaves it only if you turn on cloud mode. |
| ⚡ **Quick** | A short sentence takes a fraction of a second on an ordinary CPU. No graphics card needed. |
| 🌍 **Many languages** | 72 local models for about 100 languages, with a hotkey per language if you like. |
| 🪶 **Out of the way** | One program and a hotkey. No Electron, no main window. |
| 🎯 **Your words, your way** | Fix names, expand snippets and drop filler words automatically. |
| 🛟 **Nothing gets lost** | A failed transcription keeps the recording. History is searchable and stays local. |
| 🔧 **Scriptable** | A full command line, and JSON over a local socket for your own tools. |

## Settings

Everything can be changed in a settings page that voicr serves on your own computer.
Run `voicr ui` to get its address. The page works offline, is only reachable from your
machine, and needs the access token in that address.

<div align="center">
<img src="docs/images/models.png" alt="The Model page lists every model with its size, status, and Download or Switch buttons" width="860" />
<br>
<sub><b>Models:</b> search, download and switch. Cloud mode is one click away.</sub>
</div>

<br>

<table>
<tr>
<td width="50%"><img src="docs/images/hotkeys.png" alt="Hotkey page with the global combo and one shortcut each for Hindi and Assamese" /><br><sub><b>Hotkeys:</b> one for everyday use, plus one per language.</sub></td>
<td width="50%"><img src="docs/images/transcription.png" alt="Transcription page with language, filler words and whole-word replacements" /><br><sub><b>Transcription:</b> language, filler words, vocabulary and snippets.</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/images/history.png" alt="History page with recent transcriptions, audio players and search" /><br><sub><b>History:</b> search, replay, star or delete what you said.</sub></td>
<td width="50%"><img src="docs/images/overview.png" alt="Overview page with daemon state, loaded model, hotkeys and language routing" /><br><sub><b>Overview:</b> what voicr is doing right now.</sub></td>
</tr>
</table>

Press **Save** or `Ctrl+S` to apply. If a setting needs a restart, voicr restarts
itself and the page reconnects.

### Dots on your desktop (Windows)

Five small dots float above your other windows and show what voicr is doing:

| Dots | Meaning |
|---|---|
| Breathing green | Ready |
| Moving wave of colour | Listening |
| Hopping blue | Transcribing |
| Amber | Loading a model |

Drag them anywhere. Click them for a menu to start and stop, switch models or open the
settings. A tray icon offers the same menu. Both can be turned off under **System**.

## Get more out of it

### One hotkey per language

Under **Hotkey → Per-language profiles**, click **+ Add profile**, press the keys and
pick a model. For example, `Ctrl+Alt+H` for Hindi. The model loads while you speak, and
`Ctrl+Space` keeps using your default model.

### Vocabulary and snippets

Under **Transcription → Whole-word replacements**, add one rule per line:

```text
github => GitHub
my signature => Best regards, Alex
```

Rules ignore case, match whole words and apply to local and cloud results. Write `\n`
for a new line. **Fuzzy custom words** on the same page correct near misses of names
and product terms.

### Automatic language detection

For Indian languages, voicr can notice what you speak about 1.5 seconds in and switch
to the matching IndicConformer model while you continue.

1. Under **Transcription → Auto language detection**, download the detector (22 MB).
2. Turn detection on and save.
3. Download the IndicConformer models for your languages.

If the detector is not sure, your current model stays. Close relatives such as Hindi
and Urdu, or Assamese and Bengali, can be confused, and Odia cannot be detected. Use a
hotkey per language where that matters. TinyASR models detect the language themselves.

### Cloud mode

Prefer a cloud service? Under **Cloud**, pick a provider, enter your own API key and
choose a model. Your audio is then sent to that provider.

| Provider | Models |
|---|---|
| **Groq** | `whisper-large-v3-turbo`, `whisper-large-v3` |
| **OpenAI** | `whisper-1` |
| **Sarvam AI** | `saaras:v3`, for Indian languages and English |
| **Custom** | Any OpenAI-compatible `/audio/transcriptions` endpoint |

<details>
<summary><b>Set it up from the command line</b></summary>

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

`voicr --cloud`, `voicr --cloud daemon` and `voicr --cloud transcribe` use the cloud
for that run only.

</details>

## Models

Which one should you pick?

| You want | Model | Size |
|---|---|---|
| The best start: English and 24 other European languages | `parakeet-tdt-0.6b-v3` ⭐ default | 478 MB |
| Speed and low memory use | `tinyasr-*`, by language | 36–46 MB |
| Hindi, Tamil, Bengali and 9 more Indian languages | `indicconformer-120m-*` | 470 MB each |
| The lightest English model | `moonshine-tiny-streaming-en` | 31 MB |
| Any other language | `small` or `turbo` (Whisper) | 487 MB / 1.6 GB |

```bash
voicr model list
voicr model download tinyasr-en-es-it-pt
voicr model set tinyasr-en-es-it-pt
```

All of them run on the CPU. Downloads are checked against known checksums.

**Parakeet V3 or TinyASR?** Measured on one Windows PC with 30 short English clips:

| | Parakeet V3 | TinyASR |
|---|---|---|
| Typical time per clip | 0.67 s | **0.17 s** |
| Peak memory | 888 MB | **126 MB** |
| Words wrong | **3.3%** | 6.7% |

<details>
<summary><b>All models</b></summary>

<br>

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
| `tinyasr-*` | TinyASR | 36–46 MB | 1–6 per model | 38 small, fast models; [see below](#tinyasr-small-and-fast) |
| `breeze-asr` | Breeze ASR | 1080 MB | ZH-TW / EN | Taiwanese Mandarin specialist |

Whisper models also cover Hindi, Bengali, Tamil, Telugu, Marathi, Gujarati, Kannada,
Malayalam, Punjabi, Urdu, Assamese and Sindhi, but IndicConformer is the better choice
where it exists. Your own Whisper `.bin` files are found if you put them in the models
folder.

</details>

<details>
<summary><b>IndicConformer: 12 Indian languages</b></summary>

<br>

About 0.6 s for a 12 s clip, and about 630 MB of memory.

| ID | Language | ID | Language |
|---|---|---|---|
| `indicconformer-120m-as` | Assamese | `indicconformer-120m-mr` | Marathi |
| `indicconformer-120m-bn` | Bengali | `indicconformer-120m-or` | Odia |
| `indicconformer-120m-gu` | Gujarati | `indicconformer-120m-pa` | Punjabi |
| `indicconformer-120m-hi` | Hindi | `indicconformer-120m-ta` | Tamil |
| `indicconformer-120m-kn` | Kannada | `indicconformer-120m-te` | Telugu |
| `indicconformer-120m-ml` | Malayalam | `indicconformer-120m-ur` | Urdu |

</details>

<a id="tinyasr-small-and-fast"></a>
<details>
<summary><b>TinyASR: 38 small and fast models</b></summary>

<br>

A model with several languages follows `transcription.language` if it knows that
language, and otherwise detects which of its own languages you speak. If it guesses
wrong on very short phrases, set the language.

| ID | Languages | Size |
|----|-----------|------|
| `tinyasr-am` | Amharic | 43 MB |
| `tinyasr-ar` | Arabic | 37 MB |
| `tinyasr-be` | Belarusian | 43 MB |
| `tinyasr-bg-sr-hr-bs-sl-mk` | Bulgarian, Serbian, Croatian, Bosnian, Slovenian, Macedonian | 43 MB |
| `tinyasr-bn` | Bengali | 42 MB |
| `tinyasr-el` | Greek | 42 MB |
| `tinyasr-en-es-it-pt` | English, Spanish, Italian, Portuguese | 38 MB |
| `tinyasr-en-fa` | English, Persian | 36 MB |
| `tinyasr-en-km` | English, Khmer | 36 MB |
| `tinyasr-en-ru-uk` | English, Russian, Ukrainian | 39 MB |
| `tinyasr-fa` | Persian | 42 MB |
| `tinyasr-fr-de` | French, German | 38 MB |
| `tinyasr-gu-bn-pa-si-or-as` | Gujarati, Bengali, Punjabi, Sinhala, Odia, Assamese | 44 MB |
| `tinyasr-he` | Hebrew | 44 MB |
| `tinyasr-hi-mr-ur` | Hindi, Marathi, Urdu | 38 MB |
| `tinyasr-hu-fi-et` | Hungarian, Finnish, Estonian | 44 MB |
| `tinyasr-id-ms` | Indonesian, Malay | 37 MB |
| `tinyasr-ja` | Japanese | 45 MB |
| `tinyasr-ka-hy` | Georgian, Armenian | 43 MB |
| `tinyasr-kk-ky` | Kazakh, Kyrgyz | 44 MB |
| `tinyasr-ko` | Korean | 44 MB |
| `tinyasr-ku` | Kurdish | 43 MB |
| `tinyasr-lt-lv` | Lithuanian, Latvian | 43 MB |
| `tinyasr-mn` | Mongolian | 43 MB |
| `tinyasr-my` | Burmese | 42 MB |
| `tinyasr-nl-sv-no-da-is-af` | Dutch, Swedish, Norwegian, Danish, Icelandic, Afrikaans | 44 MB |
| `tinyasr-pl-cs-sk` | Polish, Czech, Slovak | 38 MB |
| `tinyasr-ro-sq` | Romanian, Albanian | 43 MB |
| `tinyasr-ta-te-kn-ml` | Tamil, Telugu, Kannada, Malayalam | 45 MB |
| `tinyasr-tg` | Tajik | 43 MB |
| `tinyasr-th-lo` | Thai, Lao | 43 MB |
| `tinyasr-tk` | Turkmen | 43 MB |
| `tinyasr-tr-az` | Turkish, Azerbaijani | 37 MB |
| `tinyasr-tt-ba` | Tatar, Bashkir | 44 MB |
| `tinyasr-uz` | English, Uzbek | 40 MB |
| `tinyasr-vi` | Vietnamese | 43 MB |
| `tinyasr-yue` | Cantonese | 46 MB |
| `tinyasr-zh` | Chinese | 43 MB |

</details>

Models are stored in `%LOCALAPPDATA%\voicr\models` on Windows,
`~/.local/share/voicr/models` on Linux and
`~/Library/Application Support/voicr/models` on macOS.

## Reference

<details>
<summary><b>Commands</b></summary>

<br>

| Command | What it does |
|---|---|
| `voicr` | Hold to talk in this terminal, with automatic setup |
| `voicr daemon` | Run in the background. `--foreground` stays attached, `--socket` uses another address |
| `voicr send <command>` | Control the running daemon |
| `voicr transcribe` | Record or read a WAV file once and print the text |
| `voicr hotkey` | Hold to talk with `--combo "alt+shift+r"` or `--no-paste` |
| `voicr model` | List, download, choose and delete models |
| `voicr config` | `show`, `set <key> <value>`, or `path` |
| `voicr history` | List, read, star, delete and export past transcriptions |
| `voicr ui` | Print the address of the settings page |
| `voicr devices` | List microphones |
| `voicr lid --file audio.wav` | Identify the language in a WAV file |
| `voicr autostart` | `enable`, `disable` or `status` |
| `voicr setup` | Go through the first-time setup again |

**Control the daemon**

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

**Transcribe once**

```bash
voicr transcribe                      # record until Ctrl+C (5 min safety cap)
voicr transcribe --duration 10        # stop after 10 seconds
voicr transcribe --auto-stop          # stop when you stop speaking
voicr transcribe --no-vad             # disable silence filtering
voicr transcribe --file audio.wav     # transcribe a WAV file
voicr transcribe --output result.txt  # save to file instead of stdout
```

**Models**

```bash
voicr model list                      # list all models with status
voicr model download <id>             # download a model
voicr model set <id>                  # set as active model
voicr model delete <id>               # delete a downloaded model
voicr model info <id>                 # show model details
```

**History**

```bash
voicr history list                    # list recent transcriptions
voicr history list --limit 50         # show more entries
voicr history get <id>                # show full text of an entry
voicr history save <id>               # toggle saved/starred status
voicr history delete <id>             # delete an entry
voicr history export                  # export all history as JSON
voicr history export --output out.json
```

</details>

<details>
<summary><b>Configuration file</b></summary>

<br>

`voicr config path` prints where it is: `%APPDATA%\voicr\config.toml` on Windows,
`~/.config/voicr/config.toml` on Linux and
`~/Library/Application Support/voicr/config.toml` on macOS. `VOICR_CONFIG_DIR` and
`VOICR_DATA_DIR` override the folders for settings and for models and history.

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
to = "Best regards, Alex"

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

**Common changes**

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

A running daemon picks up `voicr config set` right away, except for hotkeys, the port of
the settings page and the desktop icons. For those, run `voicr send shutdown` and
`voicr daemon`, or use the settings page. After editing the file by hand, run
`voicr send reload`.

</details>

<a id="daemon-protocol"></a>
<details>
<summary><b>Daemon protocol and integrations</b></summary>

<br>

The daemon speaks newline-delimited JSON over a Unix socket
(`$XDG_RUNTIME_DIR/voicr/voicr.sock`, or a per-user temporary folder) or the Windows
named pipe `\\.\pipe\voicr`. Only your own account can connect. Events go to every
client, and a client that stops reading is disconnected once 256 events are waiting.

**Commands (client → daemon)**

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

**Events (daemon → clients)**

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

If two people are logged in to the same Windows PC, the second one needs another name:
`voicr daemon --socket \\.\pipe\voicr-second`, and the same option for `voicr send`.

</details>

<details>
<summary><b>Run as a systemd service (Linux)</b></summary>

```ini
# ~/.config/systemd/user/voicr.service
[Unit]
Description=voicr speech-to-text daemon
After=sound.target

[Service]
ExecStart=%h/.local/bin/voicr daemon --foreground
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
```

```bash
systemctl --user enable --now voicr
```

</details>

<details>
<summary><b>Build from source</b></summary>

<br>

You need [Rust](https://rustup.rs/), CMake and libclang. The Rust version is pinned in
`rust-toolchain.toml` and installed on the first build.

```bash
# Debian/Ubuntu
sudo apt-get install -y libasound2-dev libxtst-dev libevdev-dev pkg-config cmake libclang-dev

# macOS
xcode-select --install && brew install cmake

# Windows: install Visual Studio Build Tools (Desktop development with C++), CMake
# and LLVM, then set LIBCLANG_PATH to the LLVM bin folder.

git clone https://github.com/habitual69/voicr
cd voicr
cargo build --release        # target/release/voicr
```

| Option | Effect |
|---|---|
| `--no-default-features` | Leaves out Whisper, so CMake and libclang are not needed |
| `--features whisper` | Whisper on the GPU: Metal on macOS, Vulkan elsewhere (needs the Vulkan SDK) |

</details>

## Privacy and security

- Local mode needs no internet connection once a model is downloaded.
- voicr collects nothing. Its log never contains what you said.
- The settings page listens on `127.0.0.1` only and requires a token.
- History and recordings stay in your user folder. You choose how long to keep them, or
  turn them off under **History**.

## Contributing

Bug reports and pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md)
and the [architecture overview](docs/ARCHITECTURE.md). Changes are listed in the
[changelog](CHANGELOG.md).

## License

voicr is released under the [MIT License](LICENSE).

- **TinyASR:** the models and the [tinyasr](https://github.com/dkaraush/tinyasr) library,
  included in `vendor/tinyasr`, are licensed under Apache-2.0.
- **IndicConformer:** the models come from AI4Bharat (MIT), in ONNX conversions by
  `sulabhkatiyar` (CC-BY-4.0, attribution required).
