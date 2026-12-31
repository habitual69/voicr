# voicr: agent instructions

voicr is a headless speech-to-text daemon and CLI for developers. Hold a hotkey,
speak, release, and the text is pasted into the focused window. It is one Rust
binary for Windows, Linux and macOS, with local inference by default and
optional cloud providers.

| Read | For |
|---|---|
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Components, threads, socket and HTTP contracts |
| [docs/DATABASE.md](docs/DATABASE.md) | History schema, migrations, files on disk |
| [docs/PRD.md](docs/PRD.md) | What is in and out of scope |
| [docs/TASKS.md](docs/TASKS.md) | What to work on, with acceptance criteria |
| [AGENTS.md](AGENTS.md) | Roles, handoffs and file ownership with several agents |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Branches, commits, pull requests |

## Commands

```bash
cargo check                          # fastest feedback while editing
cargo build --release                # target/release/voicr
cargo build --no-default-features    # no Whisper: needs no CMake or libclang
cargo run -- daemon --foreground     # run attached to the terminal
cargo run -- --debug transcribe --file sample.wav
cargo fmt --all                      # format
bash scripts/check.sh                # the lint checks CI runs; run before finishing
```

- The toolchain is pinned to 1.99.0 in `rust-toolchain.toml`. Do not raise it
  while `ort` is at `2.0.0-rc.10`: cargo 1.100 breaks its build script.
- The default build compiles whisper.cpp and needs CMake and libclang. On
  Windows, set `LIBCLANG_PATH` to the LLVM `bin` directory.
- To keep a development run away from your real settings and history, set
  `VOICR_CONFIG_DIR` and `VOICR_DATA_DIR` (see `.env.example`), and pass
  `--socket` if a daemon is already running.

## Testing & Storage Rules (mandatory)

- **No Unsolicited Tests:** Do NOT write, generate, or run test files unless explicitly asked in the prompt.
- **Keep Tests Minimal:** When asked to write tests, write only concise happy-path and critical edge-case tests in a single file. Do not create exhaustive test suites, mock fixtures, or large snapshot files.
- **No Heavy Artifacts:** Do not generate code coverage reports, HTML test reports, or visual snapshots.
- **Clean Up:** If you create temporary scripts or test files to verify a fix, delete them before finishing the task.

In this repository:

- Unit tests already exist in `#[cfg(test)]` modules, and CI runs them on every
  pull request. Leave them in place. `scripts/check.sh` compiles but never runs
  them.
- If your change stops an existing test from compiling, make the smallest edit
  that restores it. If a change contradicts what a test asserts, stop and say so
  instead of rewriting the assertion.
- Verify with `scripts/check.sh` and by running the affected command. State what
  you did not verify, such as another operating system.

## Architecture boundaries

Dependencies point downwards. A lower layer never imports a higher one.

```
main, cli, setup                 parse arguments, talk to the terminal
daemon, web, hotkey              long-running modes
managers, microphone, output     models, transcription, history, delivery
client, autostart                talk to a running daemon, start on login
audio_toolkit                    capture, resampling, VAD, text clean-up
config, paths, sync              foundations
```

- `audio_toolkit` knows nothing about `Config`. Pass values in as arguments.
- `managers` never import `daemon`, `web` or `hotkey`. They report through callbacks.
- Two upward imports exist: `config` calls `hotkey::parse_combo` to validate
  combos, and `hotkey` calls `setup::cmd_exists` on Linux. Do not add more.
- Only `managers/history.rs` uses `rusqlite`.
- Transcription engines are used only on the worker thread in
  `managers/transcription.rs`. Send it a `WorkerCommand`.
- Change settings through `config::update_config`. It merges with the file on
  disk, takes the file lock and writes atomically. Never write `config.toml` directly.
- Get every path from `paths.rs`. Never build one from `$HOME` or `%APPDATA%`.
- `cfg(target_os)` code stays in the module that owns that platform concern:
  `daemon/{tray,float,menu,ipc}.rs`, `hotkey/{listener,paste}.rs`, `autostart.rs`,
  `setup.rs`, `paths.rs`.

### Concurrency

- Lock with `.locked()` from `sync::LockExt`, not `.lock().unwrap()`. A panic in
  one thread must not take down the rest.
- Lock order: `microphone` before `take`. Release the config lock before calling
  `update_config`, which takes it itself.
- Do not hold the config, `take` or `microphone` lock across a model load, a
  network request or an `.await`.
- Blocking work started from async code goes through `spawn_blocking`.

## Security rules

- **Secrets:** never hardcode API keys or tokens, or put real ones in docs, tests
  or commits. User keys live in `config.toml`, which is written with mode 0600 on Unix.
- **Logs:** never log transcripts, API keys or the Web UI token. Logs are kept
  on disk and shared in bug reports. Log lengths and durations instead.
- **Web UI:** bind to `127.0.0.1` only. `/` and every `/api/*` route need the
  token; only static icons are exempt. Do not weaken either rule.
- **Control socket:** only the owner may connect (mode 0600, or an owner-only
  pipe descriptor on Windows).
- **Input:** bound everything that arrives from outside. Commands are limited to
  64 KiB and HTTP bodies to 1 MiB. Settings must pass `Config::validate`, and
  names used in paths must not contain separators.
- **Downloads:** every catalog model needs a SHA-256 entry in
  `managers/model_files.rs`. Pin Hugging Face URLs to a commit, not to `main`.
- **Subprocesses:** pass arguments as a list. No outside input may reach a shell,
  least of all the root shell in `setup.rs`.
- **Network:** no telemetry. Audio leaves the machine only in cloud mode.

## Error handling

- Return `anyhow::Result` and add `.context(...)` that names the file, device or
  model involved. User-facing messages say what to do next.
- Avoid `unwrap()` and `expect()` outside tests, except for invariants that
  cannot fail, such as a constant header.
- Never lose the user's speech. A failed transcription still saves the recording,
  and a history error never discards a transcript.
- A failure in one take, client or request must leave the daemon running and back in `idle`.

## Code style

- `rustfmt` defaults. Clippy warnings are errors, with and without the Whisper feature.
- Comments explain why, in full sentences. New modules start with a `//!` summary.
- New `unsafe` blocks get a `// SAFETY:` comment. Much of the older Win32 code in
  `daemon/{tray,float,menu}.rs` has none yet.
- Prefer the standard library and existing dependencies. Justify a new crate in the pull request.
- `vendor/` is third-party code. Do not edit, reformat or lint it. `vendor/tinyasr/README.md`
  lists its source, local changes and how to update it.
- `src/web_ui.html` is one self-contained file with inlined, precompiled CSS. No CDN scripts, no build step.

## When you change this, update that

| Change | Also update |
|---|---|
| A config key | `Config` and its default, `set_config_key`, `validate`, the README config block (a test parses it), the Web UI form |
| A socket command or event | The header of `src/daemon.rs`, README "Daemon protocol", `docs/ARCHITECTURE.md` |
| An HTTP route | `src/web_ui.html`, `docs/ARCHITECTURE.md` |
| The history schema | A new migration at the end of the list, `docs/DATABASE.md` |
| Anything a user notices | "Unreleased" in `CHANGELOG.md` |

Commit, push, tag or publish only when the user asks.
