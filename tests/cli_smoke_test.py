#!/usr/bin/env python3
"""Cross-platform E2E tests for `ek` CLI CRUD commands and opt-in Sentry."""

import http.server
import json
import os
import re
import shutil
import subprocess
import tempfile
import threading
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = "ek.exe" if os.name == "nt" else "ek"
BIN = os.environ.get("EK_TEST_BIN") or os.path.join(ROOT, "target", "release", EXE)
ANSI_RE = re.compile(r"\x1b\[[0-9;]*m")


def plain(s):
    return ANSI_RE.sub("", s)


def main():
    assert os.path.isfile(BIN), f"missing compiled binary at {BIN}"
    tmp = tempfile.mkdtemp(prefix="ek-cli-smoke-")
    try:
        base_env = {
            **os.environ,
            "EK_FILE_METRICS_DIR": tmp,
            "MCP_TOOL_HUB_TEE_DIR": os.path.join(tmp, "tee"),
            "EK_CONFIG_GLOBAL": "/nonexistent", "PLUGIN_ROOT": tmp,
            "TERM": "xterm-256color",
        }
        for k in ("NO_COLOR", "EK_COLOR", "EK_DIFF", "SENTRY_DSN", "EK_NO_TELEMETRY", "DO_NOT_TRACK", "CLAUDE_PLUGIN_ROOT", "ANTIGRAVITY_CONVERSATION_ID", "CLAUDE_SESSION_ID", "EK_SESSION_ID", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "EK_NO_USER_DIFF"):
            base_env.pop(k, None)

        def ek(args, stdin_text=None, extra_env=None):
            p = subprocess.run(
                [BIN, *args],
                input=stdin_text,
                capture_output=True,
                text=True,
                encoding="utf-8",
                timeout=15,
                env={**base_env, **(extra_env or {})},
                cwd=tmp,
            )
            return p.returncode, p.stdout.strip(), p.stderr.strip()

        # 1. doctor shows Sentry disabled by default when SENTRY_DSN is unset
        rc, doc, _ = ek(["doctor"])
        assert rc == 0, doc
        assert "sentry: disabled (default off" in doc, doc

        # 2. write (plain compact default, opt-in --diff / --color), ls, read (outline, slice, zip --json-path)
        src_rs = os.path.join(tmp, "pkg", "calc.rs")
        body = "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\npub fn mul(a: i32, b: i32) -> i32 {\n    a * b\n}\n"
        rc, out, err = ek(["write", src_rs], stdin_text=body)
        assert rc == 0, (rc, out, err)
        assert "\x1b[" not in out, (rc, out, err)
        assert out.isascii(), (rc, out, err)
        assert "Write(" in out, (rc, out, err)
        assert "calc.rs" in out, (rc, out, err)
        assert "pub fn add" not in out, (rc, out, err)

        rc, out_plain, _ = ek(["ls", os.path.join(tmp, "pkg")])
        assert rc == 0, out_plain
        assert "\x1b[" not in out_plain, out_plain
        assert out_plain.isascii(), out_plain
        assert "[FILE] calc.rs" in out_plain, out_plain
        rc, out_col, _ = ek(["--color", "ls", os.path.join(tmp, "pkg")])
        assert rc == 0, out_col
        assert "\x1b[" in out_col, out_col
        assert "[FILE] calc.rs" in plain(out_col), out_col
        rc, out_nocol, _ = ek(["ls", os.path.join(tmp, "pkg"), "--no-color"], extra_env={"EK_COLOR": "1"})
        assert rc == 0, out_nocol
        assert "\x1b[" not in out_nocol, out_nocol

        rc, out, _ = ek(["read", src_rs, "--outline"])
        assert rc == 0, out
        assert "pub fn add" in plain(out), out
        assert "pub fn mul" in plain(out), out
        rc, out, _ = ek(["read", f"{src_rs}:5-7"])
        assert rc == 0, out
        assert "pub fn mul" in plain(out), out
        assert "pub fn add" not in plain(out), out
        rc, out_tail, _ = ek(["read", f"{src_rs}:-3"])
        assert rc == 0, out_tail
        assert "pub fn mul" in plain(out_tail), out_tail
        assert "pub fn add" not in plain(out_tail), out_tail
        rc, out_tflag, _ = ek(["read", src_rs, "--tail", "3"])
        assert rc == 0, out_tflag
        assert "pub fn mul" in plain(out_tflag), out_tflag
        assert "pub fn add" not in plain(out_tflag), out_tflag
        rc, out_open, _ = ek(["read", f"{src_rs}:5-"])
        assert rc == 0, out_open
        assert "pub fn mul" in plain(out_open), out_open
        assert "pub fn add" not in plain(out_open), out_open

        zpath = os.path.join(tmp, "bundle.zip")
        with zipfile.ZipFile(zpath, "w") as zf:
            zf.writestr("meta/info.json", '{"version": "0.1.0"}')
        rc, out, _ = ek(["read", zpath, "--entry", "meta/info.json", "--json-path", "version"])
        assert rc == 0, out
        assert out == "0.1.0", out
        assert "\x1b[" not in out, out

        # 3. grep, edit, patch, patch-json, replace, rm (-f, protected path guard)
        rc, out, _ = ek(["grep", "pub fn mul", os.path.join(tmp, "pkg"), "-g", "*.rs"])
        assert rc == 0, out
        assert out.isascii(), out
        assert "GREP" in out, out
        assert "calc.rs:5:" in out, out

        rc_bad, _, err_bad = ek(["edit", src_rs, "--old", "a + b"])
        assert rc_bad == 2, (rc_bad, err_bad)
        assert "matching --old and --new" in err_bad, (rc_bad, err_bad)
        rc, out, _ = ek(["edit", src_rs, "--old", "a + b", "--new", "a + b + 0", "--old", "a * b", "--new", "a * b * 1"])
        assert rc == 0, out
        assert "\x1b[" not in out, out
        assert out.isascii(), out
        assert "Update(" in out, out
        assert "a + b + 0" not in out, out
        rc, out_diff, _ = ek(["edit", src_rs, "--old", "a + b + 0", "--new", "a + b + 1", "--diff"])
        assert rc == 0, out_diff
        assert "\x1b[" not in out_diff, out_diff
        assert "Update(" in out_diff, out_diff
        assert "a + b + 1" not in out_diff, out_diff
        rc, out_rgb, _ = ek(["edit", src_rs, "--old", "a + b + 1", "--new", "a + b + 0", "--diff", "--color"])
        assert rc == 0, out_rgb
        assert "\x1b[38;2;" in out_rgb, out_rgb
        assert "a + b + 0" not in plain(out_rgb), out_rgb
        rc, out_nodiff, _ = ek(["edit", src_rs, "--old", "a + b + 0", "--new", "a + b + 2", "--no-diff"], extra_env={"EK_DIFF": "1", "EK_COLOR": "1"})
        assert rc == 0, out_nodiff
        assert "\x1b[" in out_nodiff, out_nodiff
        assert "a + b + 2" not in plain(out_nodiff), out_nodiff

        rc, out, _ = ek(["patch", src_rs, "--start", "pub fn mul(", "--end", "}"], stdin_text="pub fn mul(a: i32, b: i32) -> i32 {\n    (a * b) * 1\n}")
        assert rc == 0, out
        assert "Update(" in plain(out), out

        jfile = os.path.join(tmp, "cfg.json")
        ek(["write", jfile], stdin_text='{"a":{"old":1},"keep":true}')
        rc, out, _ = ek(["patch-json", jfile, "--set", "a.new=[1,2]", "--del", "a.old"])
        assert rc == 0, out
        assert "Update(" in plain(out), out
        assert "~ a.new" in plain(out), out

        rc, out, _ = ek(["replace", "mul", "multiply", os.path.join(tmp, "pkg"), "-g", "*.rs"])
        assert rc == 0, out
        assert "REPLACE" in plain(out), out

        rc, out, _ = ek(["rm", jfile])
        assert rc == 0, out
        assert "Delete(" in plain(out), out
        assert not os.path.exists(jfile), out
        rc, out, _ = ek(["rm", "-f", jfile])
        assert rc == 0, out
        assert "already absent" in plain(out), out
        rc, _, err = ek(["rm", "-rf", "."])
        assert rc != 0, (rc, err)
        assert "protected" in err, (rc, err)

        # 4. Privacy guard; enclosing definitions; hooks calls from an older engineerkit
        env_p = os.path.join(tmp, ".env")
        open(env_p, "w", encoding="utf-8").write("SECRET=1\n")
        rc, _, err = ek(["read", env_p])
        assert rc == 2, (rc, err)
        assert "APPROVED:" in err, (rc, err)

        rc, out, _ = ek(["scope", f"{src_rs}:6", f"{env_p}:1"])
        assert rc == 0, out
        assert "calc.rs:5-7 multiply" in out, out
        rc, _, err = ek(["scope", src_rs])
        assert rc == 2, err

        rc, out, err = ek(["hooks", "pre-tool"], stdin_text="{}")
        assert rc == 0, out
        assert json.loads(out) == {"decision": "allow"}, out
        assert "2.9.15" in err, err
        rc, out, _ = ek(["hooks", "session-start"], stdin_text="{}", extra_env={"CLAUDE_PLUGIN_ROOT": tmp})
        assert rc == 0, out
        assert "2.9.15" in json.loads(out)["systemMessage"], out

        # 5. Sentry stays silent when SENTRY_DSN is unset, and sends Envelope v7 when SENTRY_DSN is provided
        envelopes = []

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                n = int(self.headers.get("Content-Length") or "0")
                envelopes.append((self.path, self.rfile.read(n).decode("utf-8")))
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b'{"id":"ok"}')

            def log_message(self, fmt, *args):
                pass

        srv = http.server.HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        try:
            rc, _, err = ek(["--__selftest-panic"])
            assert rc == 1, err
            assert "ek crashed" in err, err
            assert len(envelopes) == 0

            dsn = f"http://pub123@127.0.0.1:{srv.server_port}/4242"
            rc, _, err = ek(["--__selftest-panic"], extra_env={"SENTRY_DSN": dsn})
            assert rc == 1, err
            assert len(envelopes) == 1
            assert envelopes[0][0] == "/api/4242/envelope/"
        finally:
            srv.shutdown()
            srv.server_close()

        # 6. Each change is queued for the user; the model-facing receipt stays short
        qdir = os.path.join(tmp, "udiff-q")
        rc, out_u, _ = ek(["edit", src_rs, "--old", "a + b + 2", "--new", "a + b + 3"], extra_env={"ANTIGRAVITY_CONVERSATION_ID": "smoke-1", "EK_DIFF_QUEUE_DIR": qdir})
        assert rc == 0, out_u
        assert "a + b + 3" not in out_u, out_u
        with open(os.path.join(qdir, "ek-udiff-smoke-1.jsonl"), encoding="utf-8") as fh:
            row = json.loads(fh.read())
        assert "+    a + b + 3" in row["body"], row

        # 7. In a repository its own folders count, wherever the command runs; the name of the repository itself does not
        repo = os.path.join(tmp, "credentials-app")
        for folder in (".git", "sub", "credentials"):
            os.makedirs(os.path.join(repo, folder))
        for name in ("README.md", "credentials/db.txt"):
            with open(os.path.join(repo, name), "w", encoding="utf-8") as fh:
                fh.write("K=1")
        for folder, args, code in (("credentials", ["read", os.path.join(repo, "credentials/db.txt")], 2), ("credentials", ["read", "db.txt"], 2),
                                   ("sub", ["read", "../README.md"], 0), ("", ["grep", "K", "."], 0)):
            p = subprocess.run([BIN, *args], capture_output=True, text=True, timeout=15, env=base_env, cwd=os.path.join(repo, folder))
            assert p.returncode == code, (folder, args, p.returncode, p.stdout, p.stderr)

        # 8. Every folder given is searched, filters work as in ripgrep, and files left out are named so that they can be opened
        multi = os.path.join(tmp, "multi")
        for name in ("a/a.txt", "b/b.md", "a/.env", "credentials-prod/db.txt"):
            os.makedirs(os.path.dirname(os.path.join(multi, name)), exist_ok=True)
            with open(os.path.join(multi, name), "w", encoding="utf-8") as fh:
                fh.write("K=1\n")
        for args, code, seen, unseen in ((["grep", "K", "a", "b"], 0, ("a/a.txt:1", "b/b.md:1", "left out, may hold secrets: a/.env"), ()),
                                         (["grep", "K", "a", "gone"], 1, ("does not exist: gone",), ("a.txt",)),
                                         (["grep", "K", ".", "-l", "-g", "*.{txt,rs}"], 0, ("a/a.txt",), ("b.md", "db.txt:")),
                                         (["grep", "K", ".", "-g", "*.{txt"], 1, ("missing '}'",), ("a.txt",)),
                                         (["replace", "K", "J", "a", "b", "-g", "[a"], 1, ("missing ']'",), ()),
                                         (["replace", "K", "J", ".", "--dry-run"], 0, ("2 replacement(s)", "a/.env", "credentials-prod/db.txt"), ()),
                                         (["write", "APPROVED: new.md", "--text", "hi"], 0, ("APPROVED: new.md",), ())):
            p = subprocess.run([BIN, *args], capture_output=True, text=True, timeout=15, env=base_env, cwd=multi)
            out = plain(p.stdout + p.stderr)
            assert p.returncode == code and all(s in out for s in seen) and not any(s in out for s in unseen), (args, p.returncode, out)
        assert os.path.exists(os.path.join(multi, "APPROVED: new.md"))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    import cli_ls_sort_test
    cli_ls_sort_test.run_tests()
    print("PASS cli_smoke_test")


if __name__ == "__main__":
    main()
