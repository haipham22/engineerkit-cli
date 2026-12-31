## [0.1.21] (2026-12-31)

### 🐛 Bug Fixes

* **cli (`ek grep`):** searches every folder and file given; only the last one was searched, without a word. With more than one, hits carry the full path. A path that does not exist stops the search
* **cli (`ek grep`, `ek replace`):** `-g` reads filters as ripgrep does: `*.{ts,md}`, `!*.md`, `[!a]*.md` and `?` work, and a broken filter is an error; such filters used to find nothing, without a word. A filter with a `/` counts from the searched folder
* **cli (`ek grep`, `ek replace`):** files in folders such as `credentials-prod/` are left out and named, as `ek read` refuses them; source code in them is still searched
* **cli (`ek grep`, `ek replace`):** files left out are named with their folder, so the name can be used in the next command
* **cli (all file commands):** `secrets.sh`, `.sql`, `.csv`, `.config`, `.jsonc`, `.hcl`, `.backup` and files in `secrets.d/` are sensitive like `secrets.yaml`; `rotate-secrets.sh` is not
* **cli (`ek write`):** a new file called `APPROVED: notes.md`, with a space, gets that name

## [0.1.20] (2026-12-28)

### 🐛 Bug Fixes

* **cli (`ek grep`, `ek replace`):** a folder-wide search or replace no longer follows symlinks inside the folder, like `grep -r`. A link could lead out of the folder, print a `.env` file or change a file elsewhere. A link given as the path itself is still followed
* **cli (all file commands):** a path that is a link to a sensitive file such as `.env` is refused like the file itself; only the name of the path used to be checked, so `ek read app.conf` or `ek write app.conf` went through the link. `APPROVED:<path>` still opens it, and `ek rm` removes the link without showing the text of the file it leads to. `.ENV`, `secrets.toml`, `.json`, `.txt`, `.ini` and `.properties` count as sensitive too. A hard link has no name to follow and is not recognised
* **cli (`ek replace`):** a refused path stops the command with an error; it used to be skipped without a word
* **cli (`ek grep`, `ek replace`):** the answer names the files a folder-wide search or replace left out because they may hold secrets
* **cli (`ek read`):** the notice of a long file names the lines that are really missing, with the line numbers of the file, and the saved copy holds the whole text. The output was cut twice, so the notice of 1,500 lines said one line was missing
* **cli (`ek grep`, `ek replace`):** source files with `credentials` in the name, such as `credentials.ts`, are searched and changed too; a rename over a project used to miss them without a word
* **cli (all file commands):** guides such as `docs/credentials-guide.md`, examples such as `secrets.example.yaml` and files of a repository kept in a folder such as `credentials-service/` are no longer taken for secrets; SSH keys named `id_ecdsa` and `id_dsa`, `secrets.local.toml`, `secrets.prod.json`, `secrets.conf`, `.xml`, `.tf` and backups such as `secrets.toml.bak` are
* **cli (all file commands):** inside a repository its own folder names count wherever the command runs, so `ek read db.txt` in `credentials/` is refused like `ek read credentials/db.txt`
* **cli (`ek patch`):** a patch no longer deletes the rest of a file with old Mac line ends (`\r`), or the text before a `\r` inside a line: it is refused and names `ek edit`. Windows and mixed line ends are kept
* **cli (all file commands):** a file whose name starts with `APPROVED:` is opened under that name when it exists
* **cli (`ek read`):** a text file with an archive name, such as a Git LFS pointer called `data.zip`, is shown as text
* **cli (`ek grep`, `ek replace`):** `-g 'src/**/*.ts'` also finds files directly in `src/`, and `-g '\[id\].ts'` finds `[id].ts`

## [0.1.19] (2026-12-27)

### 🚀 Features

* **cli (`ek grep -m N` / `--max-count N`):** show only the first `N` matches with their context, counted over all files (GNU `grep -m` counts per file); with `-l` it limits files. The header still reports the full count and says when matches are left out, so there is no need to pipe into `head`

## [0.1.18] (2026-12-27)

### ⚠ BREAKING CHANGES

* **hooks:** `ek` is only a file tool now. Every lifecycle hook (guards, file-tool routing, reminders, update check, user-diff display) moved into engineerkit `2.9.15`. `ek hooks <event>` stays as a stub that never blocks and says so; with an older engineerkit its guards and reminders are off, so update the plugin first or stay on `0.1.17`
* **cli (`ek check-update`):** removed, it checked engineerkit rather than `ek`

### 🚀 Features

* **cli (`ek scope`):** `ek scope <file>:<line>[,<line>...] ...` prints the definition enclosing each line, for hits found by another search tool

### 🐛 Bug Fixes

* **cli:** an internal crash prints `error: ek crashed: …` and exits `1`; it used to exit `0` silently, so a failed edit looked like a success

## [0.1.17] (2026-12-27)

### 🚀 Features

* **hooks (`prototype-guard`):** the approval gate reads the `Status:` line of `prototype/APPROVED.md` instead of the file's mere existence, and defaults on when `screens-map.json` declares `uiDirs` (`"requireApproval": false` opts out)

### 🐛 Bug Fixes

* **hooks (`prototype-guard`):** only `Status: APPROVED` passes; any other or empty status blocks, also when written with Markdown decoration (`**Status:** PENDING`). Sheets without a `Status:` line still count as approved

## [0.1.16] (2026-12-23)

### 🐛 Bug Fixes

* **hooks (`user-prompt` / `pre-invocation`):** drop the per-prompt "Markdown files are organized in docs/" rules and the `paths.docs` config key that fed them, matching the Python `dev_rules_reminder.py`

## [0.1.15] (2026-12-22)

### 🚀 Features

* **cli (`ek grep --scope`):** append one `↳ file:start-end Outer/name ← lines` line per enclosing definition of the matches, parsed by embedded tree-sitter (py, pyi, js, jsx, mjs, cjs, ts, mts, cts, tsx, go, rs, java); scopes are keyed by start line so overloads and same-name redefinitions stay separate
* **cli (`ek read --def`):** read exactly one definition by `name`, `Outer/name`, or `name@line`; an ambiguous name exits `1` listing the `@line` candidates instead of guessing
* **hooks (`post-tool`):** annotate Claude Code's native `Grep` content results with the same enclosing definitions via `additionalContext` (disable with `.ek.json` `hooks."grep-scope": false`)
* **hooks (session guidance):** advertise `ek grep --scope` and `ek read --def` in the file-tool routing notice

### ⚡ Performance

* **cli (`ek patch`):** `.py`/`.pyi` syntax check runs in-process with tree-sitter; the `python3` AST subprocess now runs only to confirm a suspected error, so grammar lag never blocks a valid patch

### 🐛 Bug Fixes

* clippy clean on all targets (`int_plus_one`, `needless_range_loop`, `needless_lifetimes`, `unnecessary_map_or`)

### 👷 CI

* add Dependabot for `cargo` and `github-actions` (weekly, grouped)

### 📦 Build

* binary grows from ~2.4 MB to ~8 MB (tree-sitter runtime + 7 grammars, C compiled per release triple)

## [0.1.14] (2026-12-18)

### 🐛 Bug Fixes

* **hooks (`scout_block` heredocs):** a quoted heredoc delimiter followed by more args (`cat <<'EOF' > f`) is now recognized, so lines after the heredoc body are scout-checked again (previously every later line was skipped)
* **hooks (`scout_block` broad pattern):** `**/*.ts` keeps its extension in suggestions (`src/**/*.ts` instead of `src/**/*`); drop the duplicate `src/**/*.{ts,js}` suggestion
* **hooks (`fs_bypass`):** create the state dir before writing the MCP error lease, so it is not silently lost when `EK_FILE_METRICS_DIR` does not exist yet
* **hooks (`dev_rules`):** accept hour-only ISO-8601 offsets (`+07`); timestamps further in the future than the TTL (clock skew) no longer count as fresh
* **cli (`ek read`):** `file:-0` is an invalid range instead of silently reading lines 1–80

### 👷 CI

* run `cargo test --locked` on ubuntu and macOS (Windows still runs the E2E suite only)

## [0.1.13] (2026-12-18)

### 🐛 Bug Fixes

* **cli (`ek replace`):** without `-E`, `$` in the replacement is now written literally (`$5`, `$name` no longer expand as regex group references to empty strings)

### ♻️ Code Refactoring

* **quality (SonarQube clean):** resolve all 90 SonarQube findings — split 41 Rust functions over Cognitive Complexity 15 (`rust:S3776`, worst 64) into helpers/child modules (`src/<mod>/*.rs`, no `main.rs`/public-signature changes, byte-identical CLI/hook output on ~750 old-vs-new binary cases), escape the `MOJIBAKE` soft hyphen as `"Ã\u{AD}"` (also fixes the `clippy::invisible_characters` deny error), split 46 composite Python test asserts, simplify `scripts/release-helper.py`

### ✅ Tests

* **unit tests (coverage 0 → 97.5%):** add 435 hermetic Rust unit tests in `src/<mod>/tests*.rs` (`#[cfg(test)]`, std-only, temp-dir isolated, env-mutating tests serialized via `crate::TEST_ENV_LOCK`, no network); combined with the Python E2E suite, Sonar line coverage is 97.5% (4,882 lines to cover); `tests/cli_ls_sort_test.py` honors `EK_TEST_BIN` like `cli_smoke_test.py`

## [0.1.12] (2026-12-14)

### 🚀 Features

* **hooks (sentry runtime tag):** `report_error` events now carry `ek.runtime = rust-cli/<claude|antigravity>` (resolved via `adapter::detect_runtime` env heuristic — `CLAUDE_PLUGIN_ROOT` vs `PLUGIN_ROOT`-only), so Sentry dashboards can split ek CLI crash reports by calling agent runtime

## [0.1.11] (2026-12-13)

### 🚀 Features

* **hooks (`fs_router` cheatsheet):** add "Prefer over native file tools" bullet — `ek edit`/`ek patch` instead of the `Edit` tool and `ek write` instead of `Write` for non-interactive changes (measured −40% update cost-eq: 625t vs 1,097t per edit; native Edit is Claude Code's biggest remaining adoption gap at 373 calls/7d vs ~3 ek edits)

## [0.1.10] (2026-12-13)

### 🚀 Features

* **cli (zero-content receipts everywhere):** extend the `ek write` receipt treatment to `ek edit`, `ek patch` (anchor), `ek patch-json`, and `ek sort -w` — never echo applied content/diff hunks to stdout even under `--diff`/`EK_DIFF`, mirroring Claude Code's own Edit/Write harness (tool result carries only a 1-line summary; humans read diffs through the zero-token `user_diff` side-channel / `ek diff`); removed now-dead `render_hunk` + `CTX_LINES` from `cli_diff.rs` (`render_all_lines` kept for `ek rm` receipts)

## [0.1.9] (2026-12-13)

### 🚀 Features

* **cli (`ek write` zero-content receipts):** stop echoing written content back to the caller even under `--diff`/`EK_DIFF` (hunk/listing removal) — the model just authored the bytes it wrote, and human-readable diffs already live in the zero-token `user_diff` queue (`ek diff`); receipts are now a single header line (`Write(path): Overwrote N -> M lines (size)`), cutting write tool-result tokens by ~95-99% for diff-enabled sessions

## [0.1.8] (2026-12-13)

### 🚀 Features

* **cli (`ek ls` recursive & sorting):** split `src/cli_ls.rs` and add `-R` (recursive, automatically skipping heavy directories in `DEFAULT_PATTERNS` like `.git`, `node_modules`, `target`), `--sort name|lines|size|mtime`, and `-r` reverse sorting with compact `(lines, size)` / timestamp metadata and binary/privacy line-count guards
* **cli (`ek sort` subcommand):** add `src/cli_sort.rs` supporting `[file...]` or `stdin`, `-u` unique, `-n` numeric, `-h` human-numeric (`K/M/G/T/P`), `-r` reverse, `-i`/`-f` case-insensitive, `-k <col>` / `-t <sep>` key sorting, `-s`/`-e` slicing, privacy guards, inline byte-cap + tee, and atomic in-place `-w`/`--write` with 1-line receipts and zero-token user diffs
* **hooks (`fs_router`):** advertise `ek ls -R --sort` and `ek sort` in `SessionStart` cheatsheet and periodic `PreInvocation` reminders

## [0.1.7] (2026-12-13)

### 🚀 Features

* **cli (`ek read` tail slices & UTF-8 byte caps):** support inline `file:-N` (last N lines), `file:N-` (line N to EOF), and `-t`/`--tail N` (including multi-file per-file tail batches like `ek read PRD.md:-3 DECISIONS.md:-6`), plus lower inline output caps to `5,500`/`7,600` UTF-8 bytes so wide Markdown tables never spill to external tool-output files
* **hooks (`fs_router`, `shell_read`, `dev_rules`, `user_diff`):** format CLI redirect hints strictly relative to `cwd` (or full absolute path outside `cwd`), translate chained `tail -n` shell pipelines directly to `ek read <file>:-<N>`, inject a compact `ek` reminder on periodic `PreInvocation` turns to prevent long-context drift, and fall back to `~/.cache/ek-file-metrics` when `TMPDIR` is an ephemeral `/tmp/oacp-*` sandbox

## [0.1.6] (2026-12-13)

### 🚀 Features

* **hooks (`user_diff.rs`, `ek hooks post-invocation`):** emit zero-model-token side-channel unified diffs on `ek write`, `ek edit`, `ek patch`, `ek patch-json`, `ek replace`, and `ek rm` while keeping stdout as a compact 1-line receipt — flushed to Antigravity UI via `PostInvocation` (plus `PreInvocation` safety net) as `injectSteps` with `systemMessage: ""` + `metadata.user_markdown` (4-backtick safe for Markdown files) and to Claude Code via `PostToolUse` `systemMessage` (opt-out via `EK_NO_USER_DIFF=1` or `.ek.json` `hooks."user-diff": false`, skipped on standalone terminals and explicit `--diff`)

## [0.1.5] (2026-12-12)

### 🚀 Features

* **cli (pure ASCII default):** strip all emojis (`📁`, `📖`, `🔍`) and decorative Unicode ornaments (`●`, `⎿`, `⇄`, `↳`, `•`, `·`, `│`, `──`, `⋮`, `…`, `—`, `✓`) from default plain-text output across all `ek` file commands and privacy notices, collapsing `Write`/`Update`/`Delete` receipts to a single ~9–15 token ASCII line (full styled icons and RGB diffs remain opt-in via `--color` / `--diff`)

## [0.1.4] (2026-12-12)

### 🚀 Features

* **cli (`--color` / `--no-color`, `--diff` / `--no-diff`, `EK_DIFF`):** turn ANSI/RGB color codes and inline diff hunks **off by default** across `ek write`, `ek edit`, `ek patch`, `ek patch-json`, `ek rm`, `ek ls`, `ek read`, `ek grep`, and `ek replace`, cutting mutation receipt size by 91–96% (~15–30 tokens default vs ~325–650 tokens with RGB diffs) while keeping full opt-in toggle flags before or after any subcommand (`--diff`, `--no-diff`, `--color`, `--no-color`, `EK_DIFF=1`, `EK_COLOR=1`)

## [0.1.3] (2026-12-12)

### 🚀 Features

* **cli (`ek edit` multi-hunk):** accept repeatable `--old '<old>' --new '<new>'` pairs in a single `ek edit` invocation with clean `⋮` gap separators between distant hunks in the unified diff view and advertise multi-hunk batching in the File CLI routing cheatsheet

## [0.1.2] (2026-12-12)

### 🚀 Features

* **ui (`cli_diff.rs`, `cli_syntax.rs`):** match Claude Code native diff blocks 1:1 across `ek write`, `ek edit`, `ek patch`, `ek patch-json`, and `ek rm` — clean `● Write/Update/Delete(path)` headers with underlined workspace-relative paths, continuous full-row muted dark olive/wine tints (`#2b3826` / `#402329`), 3-line surrounding context, intra-hunk LCS unchanged-line preservation + word-span diff highlights, and zero-dep foreground syntax highlighting (comments, strings, YAML/JSON keys, keywords, numbers)
* **release (`CHANGELOG.md`, `scripts/release-helper.py`, `release.yml`):** auto-tag and publish structured `CHANGELOG.md` release notes automatically whenever `Cargo.toml` version is bumped on `main` (with conventional-commit grouping fallback)

## [0.1.1] (2026-12-12)

### 🚀 Features

* **ui (`cli_diff.rs`):** introduce numbered unified diff blocks and LCS line pairing for `write`, `edit`, `patch`, and `rm`

### 🐞 Bug Fixes

* **ci:** set `FORCE_JAVASCRIPT_ACTIONS_TO_NODE24=true` across `ci.yml` and `release.yml` to eliminate GitHub Actions Node.js 20 deprecation warnings

## [0.1.0] (2026-12-12)

### 🚀 Features

* **cli (`ek` CRUD):** initial standalone Rust release of `engineerkit-cli` (`ek ls`, `ek grep`, `ek read`, `ek write`, `ek edit`, `ek patch`, `ek patch-json`, `ek replace`, `ek rm`) with `:start-end` slice shorthand, `--outline` symbol extraction, SHA-1 tee condensing (`6,000–9,000` char budget), archive inspection (`.zip`/`.whl`/`.jar`/`.tar.*` with Windows `bsdtar` fallback), atomic syntax rollback, and `NO_COLOR`/`EK_COLOR` controls
* **hooks (`ek hooks`):** unified 1-spawn lifecycle commands (`session-start`, `pre-invocation`, `user-prompt`, `pre-tool`, `post-tool`) covering `.ekignore` scout block (with multi-line heredoc stripping), `.env` privacy gate (`APPROVED:` token), write-integrity guards, and file/shell CLI routing (`~6–11ms` vs `~202ms` legacy Python spawns)
* **telemetry (`sentry.rs`):** privacy-first opt-in Sentry Envelope v7 crash reporting (`SENTRY_DSN` env only — disabled by default) with fail-open hook recovery for both Claude Code and Google Antigravity
* **release:** native 5-target GitHub Actions release matrix (`ek-linux-x86_64`, `ek-linux-aarch64`, `ek-darwin-arm64`, `ek-darwin-x86_64`, `ek-windows-x86_64.exe` + `mise` `ubi:` archives + `SHA256SUMS.txt`) and `install.sh`
