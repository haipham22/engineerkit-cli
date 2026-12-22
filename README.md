# engineerkit-cli (`ek`)

[![CI](https://github.com/haipham22/engineerkit-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/haipham22/engineerkit-cli/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/haipham22/engineerkit-cli)](https://github.com/haipham22/engineerkit-cli/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Fast, zero-daemon native Rust CLI for token-efficient file CRUD and 1-spawn lifecycle hooks in AI coding agents (**Claude Code** & **Google Antigravity**).

- **Sub-millisecond file CRUD** (`0.6 ms` p50 internal `exec_ms`, `50.9 ms` end-to-end) with inline-safe UTF-8 byte tee condensing (`5,500–7,600` bytes), recursive/sorted `ek ls -R --sort`, atomic in-place `ek sort -w`, symbol outline, **symbol-aware navigation** (`ek grep --scope`, `ek read --def` via embedded tree-sitter), `:start-end` / `:-N` tail slices, archive reading (`.zip`/`.whl`/`.jar`), atomic syntax validation, pure ASCII 1-line receipts by default, opt-in ANSI/RGB mini-diffs (`--diff`, `--color`), and **zero-model-token inline user diffs** via side-channel hooks.
- **1-spawn unified lifecycle hooks** (`ek hooks session-start | pre-invocation | user-prompt | pre-tool | post-tool | post-invocation`) covering privacy guards, scout context guards, write-integrity checks, file-tool routing, native `Grep` enclosing-definition annotation, and zero-token user diff flushing in `3.5–11 ms`.
- **Small & privacy-first**: `regex` + `serde_json` + embedded tree-sitter grammars for 7 languages (~8 MB binary, no runtime downloads), static musl Linux / native macOS / native Windows binaries, and **default-off** telemetry (`SENTRY_DSN` is opt-in only).

## Benchmarks

Measured across **4,800+ live agent tool calls** (last 7 days) in production sessions on Apple Silicon (`darwin-arm64`):

### 1. File I/O Latency & Token Efficiency

| Channel | Calls (R/U/W) | p50 / p95 Latency | Read Gen+Res | Read Saved | UpdCostEq | Error Rate |
|---|---:|---:|---:|---:|---:|---:|
| Antigravity (Built-in tools) | 825 (517/171/137) | `140.8 / 6000.0 ms` | `30+1262t` | baseline | `2749t` | 0.0% |
| Claude Code (Built-in tools) | 631 (212/340/79) | `122.0 / 347.0 ms` | `29+1048t` | baseline | `1414t` | 7.4% |
| Stdio File MCP Hub (Python) | 1,570 (1053/393/124) | `100.2 / 196.4 ms` | `61+902t` | 79.4% | `2582t` | 5.3% |
| **`ek` CLI (End-to-end w/ hooks)** | **1,802 (1008/578/216)** | **`50.9 / 205.4 ms`** | **`19+946t`** | **99.8%** | **`1620t`** | **0.0%** |
| **`ek` CLI (Internal Rust `exec_ms`)** | **1,802 (1008/578/216)** | **`0.6 / 14.7 ms`** | **`19+946t`** | **99.8%** | **`1620t`** | **0.0%** |

- **2.8× faster** end-to-end than Antigravity built-in file tools, **2.4× faster** than Claude Code built-in tools, and **2.0× faster** than a persistent stdio MCP daemon (with zero background daemon RAM).
- **99.8% raw read character reduction** via `:start-end` / `:-N` tail slices, `--outline` symbol extraction, and automatic SHA-1 tee condensing (`5,500–7,600` UTF-8 byte inline budget with omitted-symbol gap maps), plus **41% lower update cost equivalent** vs Antigravity built-in (`1620t` vs `2749t`).

### 2. Per-Command Internal Rust Execution (`exec_ms`)

| Command | p50 | p95 | Notes |
|---|---:|---:|---|
| `ek ls` | `0.36 ms` | `0.68 ms` | Recursive `-R` (skips heavy dirs) + `--sort name\|lines\|size\|mtime` `-r` + regex filter |
| `ek rm` | `0.40 ms` | `0.40 ms` | Protected-root & `.env` privacy guard + line/byte receipt |
| `ek read` (single file / slice / outline) | `0.41 ms` | `0.95 ms` | Gutter formatting + symbol outline + tee condensing |
| `ek patch-json` | `0.43 ms` | `0.92 ms` | Dotted-key JSON mutation + key diff preview |
| `ek write` | `0.44 ms` | `0.82 ms` | Auto-mkdir + overwrite delta receipt |
| `ek edit` | `0.51 ms` | `18.7 ms` | Exact-match hunk replacement + red/green mini-diff |
| `ek patch` | `0.63 ms` | `16.4 ms` | Anchor block patch + atomic syntax rollback (`.py` parsed in-process by tree-sitter; `python3 ast` runs only to confirm a suspected error — p95 measured before this change) |
| `ek read` (batch multi-file) | `0.85 ms` | `2.06 ms` | Multi-file batched read in 1 turn |
| `ek grep` | `2.92 ms` | `66.3 ms` | Workspace regex/literal search with glob & context lines |

### 3. Unified Lifecycle Hook Overhead

Replacing 4–10 per-event Python hook subprocesses with a single compiled `ek hooks <event>` binary invocation:

| Lifecycle Event | Legacy Python Hooks | `ek hooks` (Native Rust) | Speedup |
|---|---:|---:|---:|
| Read / Shell `PreToolUse` (Claude Code, 2 guards) | `43.4 ms` | **`3.5 – 6.2 ms`** | **~7–12×** |
| Read / Shell `PreToolUse` (Antigravity, 4 guards) | `87.9 ms` | **`6.2 – 11.1 ms`** | **~8–14×** |
| Write / Edit Full Lifecycle (`PreToolUse` + `PostToolUse`, 10 guards) | `202.0 ms` | **`6.5 – 11.5 ms`** | **~18–31×** |

## Install

### With `mise`

```sh
mise use -g "ubi:haipham22/engineerkit-cli[exe=ek]"
```

### With install script (Linux & macOS)

```sh
curl -fsSL https://raw.githubusercontent.com/haipham22/engineerkit-cli/main/install.sh | sh
```

### From source (Cargo)

```sh
cargo install --git https://github.com/haipham22/engineerkit-cli
```

## File CRUD Commands

```sh
ek ls [dir] [-R] [--sort name|lines|size|mtime] [-r] [-g '<regex>'] [-s 1 -e 50]
ek grep '<pattern>' [dir_or_files...] [-g '*.rs'] [-C 2] [-l] [-F] [-i] [--scope]  # --scope: enclosing def per match (py, js, ts, tsx, go, rs, java)
ek read <file[:start-end|:-N|:N-]...> [--outline] [-t|--tail N] [-g '<pat>' -C 2] [--json-path a.b] [--entry inner/path] [--def Name|Outer/name|name@line]
ek sort [file...] [-u] [-n] [-h] [-r] [-i] [-k <col>] [-t <sep>] [-w|--write] [-s 1 -e 50]
ek write <file> [--text '...']            # or pass content via stdin / heredoc
ek edit <file> --old '...' --new '...' [--old '...' --new '...']
ek patch <file> --near 42 --start 'fn foo(' --end '}' <<'EOF'
...replacement block...
EOF
ek patch-json <file.json> --set 'scripts.test="pytest"' --del 'old.key'
ek replace '<old>' '<new>' [dir] [-g '*.ts'] [-E] [--dry-run]
ek rm [-f] [-r] <file_or_dir...>
```

## Symbol-Aware Navigation

Agents that grep see only `file:line`, then read ~100 lines around each hit to find the enclosing function. `ek` parses the file with tree-sitter and names the definition instead.

Supported: `.py` `.pyi` `.js` `.jsx` `.mjs` `.cjs` `.ts` `.mts` `.cts` `.tsx` `.go` `.rs` `.java` (other files keep plain output).

```sh
$ ek grep 'return' src/pets.py --scope
pets.py:3:         return find(id)
pets.py:6:         return by_name(name)
  ↳ pets.py:2-3 PetApi/get_pet ← 3
  ↳ pets.py:5-6 PetApi/get_pet ← 6
```

- Each `↳` line is `file:start-end Outer/name ← matched lines`. Scopes are keyed by **start line**, so overloads and redefinitions with the same name stay separate.
- Matches outside any definition get no `↳` line; `-l` (files only) ignores `--scope`.

```sh
$ ek read src/pets.py --def get_pet
error: src/pets.py: 'get_pet' matches 2 definitions — pick one with @line:
  PetApi/get_pet@2 (2-3)
  PetApi/get_pet@5 (5-6)
$ ek read src/pets.py --def PetApi/get_pet@5    # reads exactly lines 5-6
```

- `--def` takes `name`, `Outer/name`, or either with `@line`; ambiguity exits `1` with the candidates instead of guessing.
- The `post-tool` hook applies the same annotation to Claude Code's native `Grep` (`output_mode: content`) via `additionalContext`. Disable it with `.ek.json` `{"hooks": {"grep-scope": false}}`.
- Known limit: Python decorator lines are not included in a definition's range.

## Lifecycle Hooks

```sh
ek hooks session-start
ek hooks pre-invocation
ek hooks user-prompt
ek hooks pre-tool
ek hooks post-tool
ek hooks post-invocation
ek doctor
```

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `EK_COLOR` / `NO_COLOR` | off (`0`) | Set `EK_COLOR=1` (or pass `--color`) to enable ANSI/RGB color palette; `--no-color` / `NO_COLOR=1` forces plain text |
| `EK_DIFF` | off (`0`) | Set `EK_DIFF=1` (or pass `--diff`) to include inline diff hunks on `write`/`edit`/`patch`/`patch-json`/`sort -w`/`rm`; `--no-diff` forces compact receipts |
| `EK_NO_USER_DIFF` | off (`0`) | Set `EK_NO_USER_DIFF=1` (or `.ek.json` `hooks."user-diff": false`) to disable side-channel user diffs (`PostInvocation` `metadata.user_markdown` on Antigravity, `PostToolUse` `systemMessage` on Claude Code) |
| `EK_DIFF_QUEUE_DIR` | OS temp dir | Optional directory for session-scoped `ek-udiff-<session>.jsonl` side-channel diff queues |
| `SENTRY_DSN` | unset (off) | Optional Sentry DSN for opt-in crash reporting |
| `EK_NO_TELEMETRY` / `DO_NOT_TRACK` | unset | Force-disable crash reporting even when `SENTRY_DSN` is set |
| `EK_FILE_METRICS_DIR` | `~/.cache/ek-file-metrics` | Local JSONL metrics directory |

## License

MIT
