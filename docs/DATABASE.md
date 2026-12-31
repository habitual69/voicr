# Data models and storage

voicr stores everything on the user's machine: one SQLite database for the
history, plain files for the rest. There is no server and no remote database. The
code is in `src/managers/history.rs`, the only module that uses SQLite.

## Overview

```mermaid
erDiagram
    TRANSCRIPTION_HISTORY ||--o| RECORDING_FILE : "file_name"
    TRANSCRIPTION_HISTORY {
        INTEGER id PK "autoincrement"
        TEXT file_name "voicr-{unix ms}.wav"
        INTEGER timestamp "Unix seconds, UTC"
        BOOLEAN saved "starred, default 0"
        TEXT title "local date and time"
        TEXT transcription_text
        TEXT post_processed_text "nullable, unused"
        TEXT post_process_prompt "nullable, unused"
    }
    RECORDING_FILE {
        WAV audio "in recordings/"
    }
```

The link to the recording is a file name, not a constraint. The file can be
missing, and readers must handle that.

## Files on disk

| Path | Content |
|---|---|
| `<config>/config.toml` | Settings and API keys. Mode 0600 on Unix |
| `<config>/config.lock` | Serializes writers |
| `<data>/history.db` | The database |
| `<data>/recordings/` | One WAV per entry |
| `<data>/models/` | Downloaded models, `.lock` and `.partial` files |
| `<data>/ui_token` | Web UI token. Mode 0600 on Unix |
| `<data>/daemon.log`, `daemon.log.old` | Log, rotated at start when over 5 MB |

| | Linux | macOS | Windows |
|---|---|---|---|
| `<config>` | `~/.config/voicr` | `~/Library/Application Support/voicr` | `%APPDATA%\voicr` |
| `<data>` | `~/.local/share/voicr` | `~/Library/Application Support/voicr` | `%LOCALAPPDATA%\voicr` |

`VOICR_CONFIG_DIR` and `VOICR_DATA_DIR` override them. On Unix both directories
have mode 0700.

## Table: `transcription_history`

| Column | Notes |
|---|---|
| `id` | Used by the CLI and the HTTP API. Never reused |
| `file_name` | Milliseconds in the name keep takes in the same second apart. Never contains a path |
| `timestamp` | Sort key and retention key |
| `saved` | Starred entries are never removed by retention |
| `title` | Formatted once, in the local time of the recording |
| `transcription_text` | Final text after clean-up, or `(transcription failed, recording kept)` |
| `post_processed_text`, `post_process_prompt` | Added by migrations 2 and 3. Nothing writes them today; they are kept for PRD F-25 |

## Access rules

- Each operation opens its own short-lived connection, so the daemon, the Web UI
  and the CLI can use the database at the same time. SQLite does the locking.
- Always bind values with `params![]`. Never build SQL from strings.
- History is best effort. An error is logged and must not discard the transcript.
- Write the WAV before the row, so that a row never refers to audio that was not saved.
- Read rows one at a time. Do not load the whole history into memory to search it.

## Indexes

There are none besides the primary key. Every list and search reads the table
ordered by `timestamp DESC, id DESC`, and search compares text in Rust because
SQLite's `LIKE` ignores case only for ASCII.

This suits the default three months of history. If T-105 shows that it is too slow
with 10,000 entries, the first step is one migration:

```sql
CREATE INDEX idx_history_timestamp ON transcription_history (timestamp DESC, id DESC);
```

It lets a list stop after `limit` rows without sorting. It does not speed up a
search with few matches; that would need FTS5. Do not add either without a measurement.

## Migrations

`rusqlite_migration` runs the `MIGRATIONS` list when the history is opened, and
records the version in SQLite's `user_version`.

1. Append new migrations to the end. Never edit, reorder or remove a released one.
2. New columns are nullable or have a default, so existing rows stay valid.
3. Migrations only go forward. An older voicr cannot open a newer database, so
   note a schema change under "Behaviour changes" in the changelog.
4. Do not drop a column or rewrite user data without a decision from the maintainer.
5. Debug builds validate the list at startup.
6. Before release, open a copy of a database written by the previous version.
   Copy it to a scratch directory and point `VOICR_DATA_DIR` there.
7. Update `HistoryEntry`, the `SELECT` lists and this document in the same change.

## Retention

| `history.retention` | Removes |
|---|---|
| `never` | Nothing |
| `preserve_limit` | Unstarred entries beyond the newest `history.limit` (0 = no limit) |
| `3days`, `2weeks` | Unstarred entries older than that |
| `3months` (default) | Unstarred entries older than 90 days |

- Removing an entry also deletes its recording.
- Clean-up runs only after a new entry is saved. A shorter retention takes effect
  with the next take, and turning the history off leaves old entries in place (T-206).
- With `history.enabled = false`, no text and no recording is stored.
- Users delete entries with `voicr history delete <id>` or in the Web UI, and
  export them with `voicr history export`.
- Deleting is a normal SQLite and file system delete, not a secure erase.
- Uninstalling the binary leaves these directories behind. Delete both to remove all data.
