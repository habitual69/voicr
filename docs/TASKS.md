# Roadmap

Phases run in order. Tasks inside a phase are independent unless a dependency is
named. Phases 2 to 4 are proposals drawn from the code and [PRD.md](PRD.md); the
maintainer decides their order and whether they happen.

Verification follows the Testing & Storage Rules in [CLAUDE.md](../CLAUDE.md): run
the program and `scripts/check.sh`. No task asks for new tests. If a task needs
one, ask first.

Status: `[x]` done, `[ ]` open. Mark a task done in the change that completes it.

## Phase 0: Foundation

- [x] **T-001** v0.4.1 released: hotkey, daemon, local and cloud transcription, Web UI, history
- [x] **T-002** CI on Linux, macOS and Windows; releases with checksums
- [x] **T-003** Project documentation, agent rules, `scripts/check.sh`

## Phase 1: Ship the next release

The work under "Unreleased" in the changelog is on `feat/ui-overhaul-desktop-icons`.

- [ ] **T-101 Check the release candidate by hand**
  - Run each on Windows, Linux (X11 and Wayland) and macOS.
  - Accept when: a hotkey take pastes into a terminal and a browser; a profile
    hotkey uses its model for one take only; unplugging the microphone does not
    block the next take; a failed cloud request leaves a recording in the history.
- [ ] **T-102 Merge the branch into `main`**
  - Depends on T-101.
  - Accept when: CI is green on all three systems and the pull request is merged.
- [ ] **T-103 Release**
  - Depends on T-102. Set the version in `Cargo.toml` and `Cargo.lock`, rename
    "Unreleased" in the changelog, and push the tag. The release uses
    `CHANGELOG.md` as its notes.
  - Accept when: the release has four binaries and `SHA256SUMS`, and
    `voicr --version` prints the new version from a downloaded binary.
- [ ] **T-104 Measure latency**
  - Time from hotkey to recording and from release to delivery, with Parakeet V3
    and a 10 s take.
  - Accept when: PRD.md states measured figures and the machine they came from.
- [ ] **T-105 Measure a large history**
  - Time `voicr history list` and a Web UI search with 10,000 entries in a scratch `VOICR_DATA_DIR`.
  - Accept when: the figures are in DATABASE.md, with a decision for or against the index.

## Phase 2: Hardening

- [ ] **T-201 Stop returning API keys from `GET /api/config`**
  - Accept when: the response shows only whether each key is set; saving the page
    without touching a key keeps it; a key can still be replaced and cleared.
- [ ] **T-202 Do not echo API keys in the terminal**
  - `voicr config set cloud.*_api_key` prints the value it stored, and the `ok`
    event of the socket command `set` repeats it.
  - Accept when: both show a masked value, and other keys print as before.
- [ ] **T-203 Use the OS random generator for the Web UI token on every platform**
  - `generate_token` reads `/dev/urandom` on Unix and falls back to std's hasher on Windows.
  - Accept when: the fallback is gone, a failure disables the Web UI, and existing tokens stay valid.
- [ ] **T-204 Require HTTPS for a custom cloud endpoint**
  - Accept when: `http://` is accepted only for loopback hosts, every way of
    changing the setting rejects it with a clear message, and a config file that
    already contains one still loads.
- [ ] **T-205 Serve the settings page without third-party requests**
  - Accept when: the browser's network tab shows only `127.0.0.1`, and a
    `Content-Security-Policy` header blocks anything else.
- [ ] **T-206 Apply retention at startup and when it changes**
  - Accept when: starting the daemon removes expired entries, a shorter retention
    takes effect when saved, and starred entries stay.
- [ ] **T-207 Correct the `--cloud` help text**
  - It says "via Groq API", but uses the configured provider.
  - Accept when: `voicr --help` names no single provider.

- [ ] **T-208 Drop the local patch to `vendor/tinyasr`**
  - Wait until upstream pull request #169 is merged, then follow
    `vendor/tinyasr/README.md`.
  - Accept when: `src/model.rs` matches upstream, and one-word recordings still give text.

## Phase 3: Platform parity

- [ ] **T-301 Publish a Linux arm64 binary**
  - Accept when: the release includes it and it transcribes a WAV file on an arm64 machine.
- [ ] **T-302 Tray icon on Linux and macOS** (F-20)
  - Needs a plan first: library, main-thread rules on macOS, desktops without a tray.
  - Accept when: the icon shows the four states and offers the Windows menu, and
    the daemon still starts where no tray exists.
- [ ] **T-303 Install through package managers** (F-23)
  - Accept when: one documented command installs the current release with
    Homebrew, winget and the AUR.
- [ ] **T-304 Sign the Windows and macOS binaries**
  - Needs certificates, which cost money: a decision for the maintainer.
  - Accept when: a downloaded binary starts without an unknown-publisher warning.

## Phase 4: v2 features

Each needs its own plan before any code.

- [ ] **T-401 API keys in the OS credential store** (F-21)
  - Depends on T-201.
  - Accept when: keys are moved out of `config.toml` on first use, and systems
    without a credential store keep working with a warning.
- [ ] **T-402 Retry a failed take from the history** (F-22)
  - Accept when: the CLI and the Web UI can transcribe a stored recording again
    and update the same entry.
- [ ] **T-403 Partial results while speaking** (F-24)
  - Accept when: a streaming model emits a new event that existing clients can
    ignore, and the final text is the same as without it.
- [ ] **T-404 Optional LLM clean-up** (F-25)
  - Accept when: it is off by default, the user chooses the endpoint, the original
    text is kept, and a failure delivers the original.
- [ ] **T-405 Route detected languages to TinyASR models**
  - Automatic routing knows only IndicConformer models today.
  - Accept when: a downloaded TinyASR model is used for a detected language that
    has no IndicConformer model, and existing routing is unchanged.
- [ ] **T-406 Pass custom words to TinyASR as context phrases**
  - Needs a beam wider than 1, so measure the added delay first.
  - Accept when: listed names are recognized more often, and other words are not worse.
