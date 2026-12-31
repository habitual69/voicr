# Product requirements

Status: v0.4.1 is released, and the next version is in progress under
"Unreleased" in [CHANGELOG.md](../CHANGELOG.md). "MVP" below means what exists in
the code today. "v2" is proposed and not committed to.

## Problem

Developers type a lot of prose: prompts, commit messages, reviews, notes. Speaking
is faster, but the tools in the way are either closed, cloud-only subscriptions
such as Wispr Flow, or open-source desktop apps built on Electron. Neither suits
someone who lives in a terminal, wants to script their tools, and does not want
their voice sent to a third party by default.

**voicr** is a single binary that runs in the background. Hold a key, speak,
release, and the text appears where the cursor is. It is built by a developer, for
developers who want a tool that gets out of the way.

## Personas

| Persona | Needs |
|---|---|
| **Terminal developer** (primary) | Dictate into a terminal, editor or browser without switching apps. Configure once, then forget it. |
| **Privacy-bound developer** | Works on code or data that may not leave the machine. Needs offline operation and no telemetry. |
| **Multilingual speaker** | Switches between English and, for example, Hindi or Assamese during the day. |
| **Tinkerer** | Pipes transcripts into scripts, LLMs or a window manager over a documented protocol. |

## User stories

1. As a developer, I hold a hotkey and speak, so that my words land in the focused window.
2. As a new user, I run `voicr` with no arguments and it fetches a model and works.
3. As a privacy-bound user, I transcribe with no network access after the model download.
4. As a user with a slow machine, I use a cloud provider with my own API key.
5. As a multilingual speaker, I bind a hotkey per language, or let voicr detect the language.
6. As a developer, I teach voicr names such as "GitHub", so that I do not correct them by hand.
7. As a tinkerer, I control the daemon from a script and read results as JSON.
8. As a user, I find, replay or delete something I said earlier.
9. As a user, I never lose what I said because a model or a network request failed.

## Functional requirements

### MVP (implemented)

| ID | Requirement | Platforms |
|---|---|---|
| F-01 | Hold-to-talk global hotkey with a configurable combo | All |
| F-02 | Deliver text by pasting, to the clipboard or to a file | All |
| F-03 | Local engines: Parakeet, Moonshine, SenseVoice, GigaAM, IndicConformer, TinyASR, Whisper | All |
| F-04 | Cloud providers: Groq, OpenAI, Sarvam AI, custom OpenAI-compatible endpoint | All |
| F-05 | Model catalog: verified download with retries, cancel, delete | All |
| F-06 | Background daemon with a newline-delimited JSON protocol | All |
| F-07 | One-shot `transcribe` from the microphone or a WAV file, with auto-stop on silence | All |
| F-08 | Per-language hotkeys, and automatic routing to IndicConformer models | All |
| F-09 | Custom words, whole-word replacements, filler-word removal | All |
| F-10 | Searchable history with recordings, starring, export and retention | All |
| F-11 | Token-protected local Web UI | All |
| F-12 | Start on login | All |
| F-13 | Tray icon and floating status badge | Windows |

### v2 (proposed)

| ID | Requirement | Why |
|---|---|---|
| F-20 | Tray icon on Linux and macOS | Parity with F-13 |
| F-21 | API keys in the OS credential store | Keys are plain text in `config.toml` today |
| F-22 | Retry a failed take from the history | Today this takes `voicr transcribe --file` |
| F-23 | Package manager installs (Homebrew, winget, AUR) | Installing is manual today |
| F-24 | Partial results while speaking | Feedback during long takes |
| F-25 | Optional clean-up of a transcript by an LLM the user chooses | The history schema already has columns for it |

## Non-functional requirements

The latency figures are **proposed targets**. They have not been benchmarked;
[TASKS.md](TASKS.md) T-104 measures them.

| Area | Requirement |
|---|---|
| **Latency** | Recording starts within 50 ms of the hotkey when the microphone is warm |
| | Text is delivered within 1 s of release for a 10 s take, with Parakeet V3 already loaded on a recent laptop CPU |
| | No clipped words: 300 ms of pre-roll and a 120 ms tail |
| **Privacy** | Local by default, no telemetry. Audio is uploaded only in cloud mode. Transcripts are never logged |
| **Security** | Socket and Web UI are usable only by the owning user. Downloads are verified. See the rules in [CLAUDE.md](../CLAUDE.md) |
| **Reliability** | One failed take, client or request never stops the daemon. The recording survives a failed transcription |
| **Resources** | The model can be unloaded when idle (`model.unload_timeout`). No GPU required |
| **Scale** | One user on one machine. One take at a time. History stays usable at 10,000 entries (proposed target) |
| **Portability** | Linux x86_64, macOS arm64 and x86_64, Windows x86_64. One file, no runtime to install. On Linux, pasting uses a tool such as `ydotool`, `wtype` or `xdotool` |
| **Compatibility** | Existing config files keep loading. Protocol changes add fields; removing one is a breaking change noted in the changelog |

## Success measures

There is no telemetry, so these are checked by hand or from public data.

- A new user goes from download to first pasted sentence in under 5 minutes, excluding the model download.
- No open issue describes a lost recording or a stuck daemon.
- Releases build and pass CI on every supported platform.

## Out of scope

- Accounts, sync, a hosted voicr service, or billing
- Telemetry or usage analytics, including opt-out
- An Electron or other full desktop application
- Mobile platforms
- Meeting transcription, speaker separation and subtitles
- Voice commands that control the computer
- Text to speech
- Training or fine-tuning models
- Exposing the Web UI or the control socket on the network
