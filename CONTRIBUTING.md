# Contributing

Code rules are in [CLAUDE.md](CLAUDE.md) and apply to people as well as agents.
The design is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), open work in
[docs/TASKS.md](docs/TASKS.md).

## Set up

Install [Rust](https://rustup.rs/); rustup picks the pinned version. The default
build also needs CMake and libclang. The README lists the packages for each
system under "Build from source".

```bash
git clone https://github.com/habitual69/voicr
cd voicr
cargo build
bash scripts/check.sh      # Git Bash on Windows
```

CI also installs `libxtst-dev` and `libevdev-dev` on Linux.

## Environment variables

voicr needs none. The optional ones are in [`.env.example`](.env.example). voicr
does not read `.env` files, so export them in your shell. API keys are settings,
not environment variables: `voicr config set cloud.groq_api_key …`.

## Branches

- `main` is always releasable. Do not commit to it directly.
- Branch from `main` and keep branches short-lived:
  `feat/…`, `fix/…`, `docs/…`, `refactor/…`, `perf/…`, `ci/…`, `chore/…`
- Rebase on `main` rather than merging it into your branch.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/), as in the existing history:

```
fix(cloud): keep the recording when the provider times out

Why the change is needed, if the subject does not say it.
```

- Types: `feat`, `fix`, `docs`, `refactor`, `perf`, `test`, `ci`, `style`, `chore`.
- The scope is optional: `cloud`, `daemon`, `hotkey`, `web`, `models`, `history`.
- Imperative mood, lower case, no full stop, about 72 characters.
- Mark a breaking change with `!` and explain it in the body.
- One logical change per commit.

## Pull request checklist

- [ ] The description says what changed, why, and which task or issue it covers
- [ ] `bash scripts/check.sh` passes
- [ ] I ran the affected command, and name the systems I tried it on
- [ ] Behaviour on Windows, Linux and macOS was considered
- [ ] User-visible changes are under "Unreleased" in `CHANGELOG.md`
- [ ] README and `docs/` match the new behaviour
- [ ] Schema changes are new migrations (see [docs/DATABASE.md](docs/DATABASE.md))
- [ ] No secrets, transcripts, recordings, models or generated reports are included
- [ ] New dependencies are justified

CI checks formatting, runs Clippy and the existing unit tests on all three
systems. Add new tests only when the maintainer or the issue asks for them, and
keep them small.

## Releases

Maintainers only. The steps are in T-103 of [docs/TASKS.md](docs/TASKS.md). Pushing
a `v*` tag runs CI, builds all binaries and publishes the release.

## Security problems

Do not open a public issue with details of a vulnerability. Contact the maintainer
privately first. Remove API keys, the Web UI token and transcripts from anything
you attach to an issue.
