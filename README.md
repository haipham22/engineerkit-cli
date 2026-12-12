# engineerkit-cli (`ek`)

Fast, zero-daemon native Rust CLI for token-efficient file CRUD and 1-spawn lifecycle hooks in AI coding agents (**Claude Code** & **Antigravity**).

- **Sub-millisecond file CRUD** (~0.5ms internal `exec_ms`) with inline-safe tee condensing, symbol outline, `:start-end` slices, archive reading (`.zip`/`.whl`/`.jar`), atomic syntax validation, ANSI-styled receipts, and compact red/green mini-diffs.
- **1-spawn unified lifecycle hooks** (`ek hooks session-start | pre-invocation | user-prompt | pre-tool | post-tool`) covering privacy guards, scout context guards, write-integrity checks, and file-tool routing.
- **Privacy-first telemetry**: Sentry crash reporting is **off by default** and only activates when `SENTRY_DSN` is explicitly set in the environment.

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
ek edit <file> --old '...' --new '...'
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
| `NO_COLOR` / `EK_COLOR` | color on | Set `NO_COLOR=1` or `EK_COLOR=0` for plain uncolored output |
| `SENTRY_DSN` | unset (off) | Optional Sentry DSN for opt-in crash reporting |
| `EK_NO_TELEMETRY` / `DO_NOT_TRACK` | unset | Force-disable crash reporting even when `SENTRY_DSN` is set |
| `EK_FILE_METRICS_DIR` | `~/.cache/ek-file-metrics` | Local JSONL metrics directory |

## License

MIT
