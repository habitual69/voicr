# Architecture

One Rust binary with several modes. `voicr daemon` is the long-running one, and
most other commands either talk to it or do one job and exit. `voicr` with no
arguments and `voicr hotkey` run hold-to-talk in the terminal without the socket
or the Web UI.

## System overview

```mermaid
flowchart LR
    user([User])
    cli[voicr CLI]
    scripts[Scripts, sxhkd, nc]
    browser[Browser]

    subgraph daemon[voicr daemon]
        listener[Hotkey listener]
        ipc[Control socket]
        web[Web UI, 4 workers]
        desk["Tray and badge (Windows)"]
        core["Daemon: take state machine"]
        mic[Microphone and recorder]
        lid[Language detector]
        worker[Transcription worker]
        out[Paste or output]
    end

    subgraph disk[User's disk]
        cfg[(config.toml)]
        hist[(history.db and recordings)]
        models[(models)]
    end

    cloud[[Groq, OpenAI, Sarvam, custom]]
    hosts[[Hugging Face, blob.handy.computer]]
    app[Focused application]

    user -- holds key --> listener --> core
    cli --> ipc
    scripts --> ipc
    ipc <--> core
    browser --> web --> core
    desk --> core
    core --> mic
    core --> lid
    core --> worker
    core --> out --> app
    worker --> hist
    worker --> models
    worker -. cloud mode only .-> cloud
    web --> cfg
    web -. model download .-> hosts
```

## Components

| Component | Files | Responsibility |
|---|---|---|
| CLI | `main.rs`, `cli.rs` | Parse arguments, run one-shot commands, detach the daemon |
| Daemon | `daemon.rs` | Owns the take state machine, broadcasts events, runs commands |
| Control endpoint | `daemon/ipc.rs`, `client.rs` | Unix socket or named pipe. Holding it is what makes a process *the* daemon |
| Desktop | `daemon/{tray,float,menu,badge}.rs` | Windows status icons and quick menu |
| Hotkeys | `hotkey.rs`, `hotkey/listener.rs` | Global listener: evdev on Linux, rdev elsewhere |
| Delivery | `hotkey/paste.rs`, `output.rs` | Paste, clipboard, file |
| Microphone | `microphone.rs`, `audio_toolkit/audio/` | Warm input stream, pre-roll, resampling to 16 kHz mono |
| VAD | `audio_toolkit/vad/` | Silero voice detection, only for `transcribe` |
| Text | `audio_toolkit/text.rs` | Custom words, filler words, replacements |
| Models | `managers/model.rs`, `managers/model_files.rs` | Catalog, verified downloads, installation |
| Transcription | `managers/transcription.rs` | Worker thread that owns the loaded engine, cloud requests |
| Engines in this repo | `managers/{indic_conformer,tiny_asr,whisper_cpu,language_id}.rs` | IndicConformer, TinyASR (library in `vendor/tinyasr`), CPU Whisper, VoxLingua107 detector |
| History | `managers/history.rs` | SQLite and recordings, see [DATABASE.md](DATABASE.md) |
| Web UI | `web.rs`, `web_ui.html` | Local settings page and JSON API |
| Foundations | `config.rs`, `paths.rs`, `sync.rs` | Settings, directories, poison-tolerant locking |
| Setup | `setup.rs`, `autostart.rs` | First run, Linux input permissions, start on login |

The allowed dependency directions are in [CLAUDE.md](../CLAUDE.md#architecture-boundaries).

## Data flow of one take

```mermaid
sequenceDiagram
    actor U as User
    participant H as Hotkey listener
    participant D as Daemon
    participant M as Microphone
    participant L as Language detector
    participant W as Worker
    participant A as Focused app

    U->>H: press combo
    H->>D: start (profile model, if any)
    D->>M: start, with 300 ms pre-roll
    D-->>W: load the take's model in the background
    opt auto_route is on and usable, and the model is not TinyASR
        D->>L: audio so far, from 1.5 s on, up to 3 tries
        L-->>D: language and confidence
        D-->>W: load the matching IndicConformer model
    end
    U->>H: release
    H->>D: stop
    D->>M: stop, after a 120 ms tail
    D->>W: transcribe(audio, model for this take)
    W->>W: recognize locally or in the cloud
    W->>W: custom words, filler words, replacements
    W->>W: save recording and text to history
    W-->>D: text
    D->>A: paste, or clipboard, or file
```

- **States:** `idle → recording → transcribing → idle`. State, take id and model
  sit under one lock, so two callers cannot both start or stop a take. Work that
  finishes late compares the take id and is ignored if a newer take has begun.
- **Per-take model:** a profile hotkey or language detection changes the model
  for one take only. `model.selected` stays as configured.
- **Custom words** are fuzzy-matched after local recognition. Whisper and the
  OpenAI-compatible providers receive them as a prompt instead.
- **Failure:** the recording is still saved, with the text
  `(transcription failed, recording kept)`, and the daemon returns to `idle`.

## Threads

| Thread | Work |
|---|---|
| tokio runtime | Socket clients, downloads |
| Hotkey listener and signal loop | Blocking OS hooks, then start and stop |
| Recorder | Audio stream |
| `voicr-transcription` | All engine work, one job at a time |
| `lid-route` | Language detection for one take |
| Web workers (4) | `tiny_http` requests; one may wait for a provider without blocking the page |
| Tray, badge | Win32 message loops |

An engine panic is caught, the engine is dropped, and the next job reloads it.
Shutdown force-exits after 250 ms because `tiny_http` never leaves its accept loop.

## Control protocol

Newline-delimited JSON over `$XDG_RUNTIME_DIR/voicr/voicr.sock` (Linux; a per-user
temp directory is the fallback and the macOS location) or `\\.\pipe\voicr`
(Windows). A command line may be up to 64 KiB. A client with 256 unread events is disconnected.

| Command | Effect |
|---|---|
| `{"cmd":"start"}`, `stop`, `toggle`, `cancel` | Control the take |
| `{"cmd":"status"}` | Replies with `status` |
| `{"cmd":"models"}` | Replies with `models` |
| `{"cmd":"set","key":"…","value":"…"}` | Change one setting; replies with `ok` or `error` |
| `{"cmd":"reload"}` | Re-read `config.toml`; replies with `ok` or `error` |
| `{"cmd":"shutdown"}` | Stop the daemon |

| Event | Fields | Sent to |
|---|---|---|
| `recording` | `state`: `started`, `stopped`, `cancelled` | All |
| `transcribing` | | All |
| `transcription` | `text` | All |
| `model_status` | `status`: `loading`, `loaded`, `unloaded`; `model_id`, `model_name` when known | All |
| `error` | `message` | All, or the sender of a bad `set`, `reload` or JSON line |
| `shutdown` | | All |
| `status` | `state`: `idle`, `recording`, `transcribing`; `model` | Sender |
| `models` | `models` | Sender |
| `ok` | `message` | Sender |

Text from a socket command is reported, not pasted. Only the hotkey and the
desktop menus paste.

## HTTP API

`http://127.0.0.1:7898` by default. `/` and all `/api/*` routes need
`Authorization: Bearer <token>` or `?token=`, otherwise they answer 401. Errors are
`{"error": "…"}`. Bodies are limited to 1 MiB.

| Method and path | Purpose |
|---|---|
| `GET /` | Settings page |
| `GET /api/ping` | Instance id; changes after a restart |
| `GET /api/status` | State, loaded and default model, hotkey, modes |
| `GET /api/config` | Full settings, **including API keys** |
| `PUT /api/config` | Partial update; fields left out keep their value. 400 if invalid |
| `GET /api/models` | Catalog with download progress |
| `POST /api/models/download` | `{"id"}`; 202, then poll `/api/models`. 409 if already running |
| `POST /api/models/cancel`, `/select` | `{"id"}` |
| `GET /api/lid`, `POST /api/lid/download` | Language detector |
| `GET /api/cloud_models` | Models of the configured provider |
| `GET /api/audio_devices` | Input devices |
| `GET /api/history?q=&limit=` | Search; default 100, at most 500 |
| `DELETE /api/history/{id}` | Delete an entry and its recording |
| `POST /api/history/{id}/save` | Toggle the star |
| `GET /api/history/{id}/audio` | WAV |
| `GET /api/autostart`, `POST /api/autostart` | `{"enabled": bool}` |
| `POST /api/restart` | Replace the process |

This API serves the bundled page and is not versioned. Scripts should use the
control socket.

## Settings

`config.toml` is shared by the daemon, the CLI and the Web UI. `update_config`
takes a file lock, reads the current file, applies the change, and replaces the file
atomically, so concurrent edits do not undo each other. After `voicr config set`
the CLI tells a running daemon to reload. Hotkeys, the Web UI port and the desktop
icons are read only at startup and need a restart.

## Tech stack

| Choice | Reason |
|---|---|
| Rust | One native binary per platform, no runtime, safe concurrency across audio, hotkey and inference threads |
| `transcribe-rs`, `ort` (ONNX Runtime) | Several engines behind one crate, fast on a CPU. Pinned to `ort 2.0.0-rc.10`, which `vad-rs` also needs |
| `whisper-rs` | whisper.cpp on the CPU, default feature. The `whisper` feature uses Vulkan or Metal instead |
| `tinyasr` (vendored) | Small models for many languages, without dependencies. Copied into `vendor/tinyasr` because its repository includes 2 GB of models |
| `cpal`, `rubato` | Cross-platform capture, resampling to 16 kHz |
| `tokio` | Socket clients and streaming downloads |
| `tiny_http` | A small blocking server is enough for one local user |
| `rusqlite` (bundled) | History without a system SQLite |
| `rdev`, `evdev` | Global key events. evdev also works on Wayland |
| `windows-sys` | Tray, badge and pipe permissions without a GUI framework |

## Third-party services

| Service | When | What is sent |
|---|---|---|
| Groq, OpenAI, custom endpoint | Cloud mode | Recording, API key, model, language, custom words |
| | "Fetch Models" in the Web UI | API key |
| Sarvam AI | Cloud mode | Recording, API key, model, mode, language |
| Hugging Face, `blob.handy.computer` | Model download | A plain HTTPS request. Files are checked against SHA-256 |
| Google Fonts | Opening the Web UI | The browser requests two fonts. The page works without them |

## Known limitations

| Limitation | Task |
|---|---|
| API keys are plain text in `config.toml` and returned by `GET /api/config` | T-201, T-401 |
| On Windows the Web UI token comes from std's randomly seeded hasher, not directly from the OS random generator | T-203 |
| A custom cloud URL may be plain `http://`, which sends the key unencrypted | T-204 |
| The settings page loads fonts from Google | T-205 |
| Tray and badge exist only on Windows | T-302 |
