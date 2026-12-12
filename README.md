# engineerkit-cli (`ek`)

[![CI](https://github.com/haipham22/engineerkit-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/haipham22/engineerkit-cli/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/haipham22/engineerkit-cli)](https://github.com/haipham22/engineerkit-cli/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Fast, zero-daemon native Rust CLI for token-efficient file CRUD and 1-spawn lifecycle hooks in AI coding agents (**Claude Code** & **Google Antigravity**).

- **Sub-millisecond file CRUD** (`0.5 ms` p50 internal `exec_ms`, `54.0 ms` end-to-end) with inline-safe tee condensing, symbol outline, `:start-end` slices, archive reading (`.zip`/`.whl`/`.jar`), atomic syntax validation, compact plain-text receipts by default, and opt-in ANSI/RGB mini-diffs (`--diff`, `--color`).
- **1-spawn unified lifecycle hooks** (`ek hooks session-start | pre-invocation | user-prompt | pre-tool | post-tool`) covering privacy guards, scout context guards, write-integrity checks, and file-tool routing in `3.5–11 ms`.
- **Zero-bloat & privacy-first**: 9 pure-Rust crates (`regex` + `serde_json`), static musl Linux / native macOS / native Windows binaries, and **default-off** telemetry (`SENTRY_DSN` is opt-in only).

## Benchmarks

Measured across **4,200+ live agent tool calls** in production sessions on Apple Silicon (`darwin-arm64`):

### 1. File I/O Latency & Token Efficiency

| Channel | Calls | p50 / p95 Latency | Avg Output (~Tokens) | Context Saved | Read/Edit Ratio | Error Rate |
|---|---:|---:|---:|---:|---:|---:|
| Antigravity (Built-in tools) | 467 | `175.6 / 4000.0 ms` | 3,413 chars (~853t) | baseline | 2.24 | 0.0% |
| Claude Code (Built-in tools) | 1,787 | `118.0 / 299.0 ms` | 988 chars (~247t) | baseline | 0.36 | 6.2% |
| Stdio File MCP Hub (Python) | 1,570 | `100.2 / 196.4 ms` | 2,446 chars (~612t) | 81.3% | 2.04 | 5.3% |
| **`ek` CLI (End-to-end w/ hooks)** | **411** | **`54.0 / 83.6 ms`** | **2,016 chars (~504t)** | **97.2%** | **1.07** | **0.0%** |
| **`ek` CLI (Internal Rust `exec_ms`)** | **411** | **`0.5 / 15.4 ms`** | **2,016 chars (~504t)** | **97.2%** | **1.07** | **0.0%** |

- **3.2× faster** end-to-end than Antigravity built-in file tools, **2.2× faster** than Claude Code built-in tools, and **1.9× faster** than a persistent stdio MCP daemon (with zero background daemon RAM).
- **97.2% raw character reduction** via `:start-end` slices, `--outline` symbol extraction, and automatic SHA-1 tee condensing (`6,000–9,000` char inline budget with omitted-symbol gap maps).

### 2. Per-Command Internal Rust Execution (`exec_ms`)

| Command | p50 | p95 | Notes |
|---|---:|---:|---|
| `ek ls` | `0.36 ms` | `0.68 ms` | Sorted `[DIR]` / `[FILE]` listing + regex filter |
| `ek rm` | `0.40 ms` | `0.40 ms` | Protected-root & `.env` privacy guard + line/byte receipt |
| `ek read` (single file / slice / outline) | `0.41 ms` | `0.95 ms` | Gutter formatting + symbol outline + tee condensing |
| `ek patch-json` | `0.43 ms` | `0.92 ms` | Dotted-key JSON mutation + key diff preview |
| `ek write` | `0.44 ms` | `0.82 ms` | Auto-mkdir + overwrite delta receipt |
| `ek edit` | `0.51 ms` | `18.7 ms` | Exact-match hunk replacement + red/green mini-diff |
| `ek patch` | `0.63 ms` | `16.4 ms` | Anchor block patch + atomic syntax rollback (`<0.8ms` non-Python; `~16ms` when invoking `python3 ast`) |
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
ek ls [dir] [-g '<regex>'] [-s 1 -e 50]
ek grep '<pattern>' [dir_or_files...] [-g '*.rs'] [-C 2] [-l] [-F] [-i]
ek read <file[:start-end]...> [--outline] [-g '<pat>' -C 2] [--json-path a.b] [--entry inner/path]
ek write <file> [--text '...']            # or pass content via stdin / heredoc
ek edit <file> --old '...' --new '...' [--old '...' --new '...']
ek patch <file> --near 42 --start 'fn foo(' --end '}' <<'EOF'
...replacement block...
EOF
ek patch-json <file.json> --set 'scripts.test="pytest"' --del 'old.key'
ek replace '<old>' '<new>' [dir] [-g '*.ts'] [-E] [--dry-run]
ek rm [-f] [-r] <file_or_dir...>
```

## Lifecycle Hooks

```sh
ek hooks session-start
ek hooks pre-invocation
ek hooks user-prompt
ek hooks pre-tool
ek hooks post-tool
ek doctor
```

## Environment Variables

| Variable | Default | Description |
|---|---|---|
| `EK_COLOR` / `NO_COLOR` | off (`0`) | Set `EK_COLOR=1` (or pass `--color`) to enable ANSI/RGB color palette; `--no-color` / `NO_COLOR=1` forces plain text |
| `EK_DIFF` | off (`0`) | Set `EK_DIFF=1` (or pass `--diff`) to include inline diff hunks on `write`/`edit`/`patch`/`patch-json`/`rm`; `--no-diff` forces compact receipts |
| `SENTRY_DSN` | unset (off) | Optional Sentry DSN for opt-in crash reporting |
| `EK_NO_TELEMETRY` / `DO_NOT_TRACK` | unset | Force-disable crash reporting even when `SENTRY_DSN` is set |
| `EK_FILE_METRICS_DIR` | `~/.cache/ek-file-metrics` | Local JSONL metrics directory |

## License

MIT
