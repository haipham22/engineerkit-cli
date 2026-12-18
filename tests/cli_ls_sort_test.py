#!/usr/bin/env python3
"""E2E tests for `ek ls` (-R, --sort name|lines|size|mtime, -r) and `ek sort`."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = Path(os.environ.get("EK_TEST_BIN") or ROOT / "target" / "release" / ("ek.exe" if os.name == "nt" else "ek"))


def _default_ek(args, stdin_text=None, extra_env=None, cwd=None):
    env = {**os.environ, "EK_NO_TELEMETRY": "1", **(extra_env or {})}
    p = subprocess.run([str(BIN), *args], input=stdin_text, text=True, capture_output=True, env=env, cwd=cwd, timeout=15)
    return p.returncode, p.stdout, p.stderr


def run_tests(ek=_default_ek):
    tmp = tempfile.mkdtemp(prefix="ek-ls-sort-test-")
    try:
        # 1. ek ls -R skips heavy dirs (node_modules/.git) and sorts by lines / size / mtime
        src_dir = os.path.join(tmp, "proj")
        os.makedirs(os.path.join(src_dir, "sub"), exist_ok=True)
        os.makedirs(os.path.join(src_dir, "node_modules", "pkg"), exist_ok=True)
        os.makedirs(os.path.join(src_dir, ".git"), exist_ok=True)
        short_f = os.path.join(src_dir, "a_short.txt")
        long_f = os.path.join(src_dir, "sub", "b_long.txt")
        wide_f = os.path.join(src_dir, "c_wide.txt")
        bin_f = os.path.join(src_dir, "d_bin.png")
        with open(short_f, "w") as f:
            f.write("one\ntwo\n")
        with open(long_f, "w") as f:
            f.write("\n".join(f"line {i}" for i in range(1, 26)) + "\n")
        with open(wide_f, "w") as f:
            f.write("x" * 2000 + "\n")
        with open(bin_f, "wb") as f:
            f.write(b"\x89PNG\r\n\x1a\n" + b"\x00" * 64)
        with open(os.path.join(src_dir, "node_modules", "pkg", "ignored.js"), "w") as f:
            f.write("\n".join("x" for _ in range(500)))
        with open(os.path.join(src_dir, ".git", "HEAD"), "w") as f:
            f.write("ref: refs/heads/main\n")

        now = time.time()
        os.utime(short_f, (now - 300, now - 300))
        os.utime(long_f, (now - 10, now - 10))
        os.utime(wide_f, (now - 100, now - 100))

        rc, out, err = ek(["ls", src_dir, "-R", "--sort", "lines", "-r"])
        assert rc == 0, (rc, err)
        assert "node_modules" not in out, out
        assert ".git" not in out, out
        lines = [l for l in out.splitlines() if "[FILE]" in l]
        assert lines[0].startswith("[FILE] sub/b_long.txt"), lines
        assert "(25L," in lines[0], lines
        assert any("d_bin.png" in l and "(bin," in l for l in lines), lines

        rc, out_sz, _ = ek(["ls", src_dir, "-R", "--sort=size", "-r"])
        assert rc == 0
        sz_lines = [l for l in out_sz.splitlines() if "[FILE]" in l]
        assert sz_lines[0].startswith("[FILE] c_wide.txt"), sz_lines
        assert "KB)" in sz_lines[0], sz_lines

        rc, out_mt, _ = ek(["ls", src_dir, "-R", "--sort", "mtime", "-r", "-g", r"\.txt$"])
        assert rc == 0
        mt_lines = [l for l in out_mt.splitlines() if "[FILE]" in l]
        assert len(mt_lines) == 3, mt_lines
        assert mt_lines[0].startswith("[FILE] sub/b_long.txt"), mt_lines

        rc, _, err_bad = ek(["ls", src_dir, "--sort", "bogus"])
        assert rc == 2, (rc, err_bad)
        assert "invalid --sort" in err_bad, (rc, err_bad)

        # 2. ek sort: stdin, numeric, human-numeric, column key + sep, unique, slice
        rc, out_s, _ = ek(["sort", "-nr"], stdin_text="2 a\n10 b\n-3 c\n100 d\n")
        assert rc == 0, out_s
        assert out_s.splitlines() == ["100 d", "10 b", "2 a", "-3 c"], out_s

        rc, out_h, _ = ek(["sort", "-hr"], stdin_text="512B small\n2K mid\n1.5M big\n100 tiny\n1G huge\n")
        assert rc == 0, out_h
        assert [l.split()[0] for l in out_h.splitlines()] == ["1G", "1.5M", "2K", "512B", "100"], out_h

        rc, out_k, _ = ek(["sort", "-t", ",", "-k", "2", "-n", "-u"], stdin_text="b,10\na,2\nc,100\nd,10\n")
        assert rc == 0, out_k
        assert out_k.splitlines() == ["a,2", "b,10", "c,100"], out_k

        rc, out_sl, _ = ek(["sort", "-s", "2", "-e", "3"], stdin_text="d\nb\na\nc\n")
        assert rc == 0, out_sl
        assert out_sl.splitlines() == ["b", "c"], out_sl

        # 3. ek sort -w: atomic in-place + user diff + idempotent no-op + privacy block
        gi = os.path.join(tmp, ".gitignore")
        with open(gi, "w") as f:
            f.write("dist/\n.DS_Store\nnode_modules/\ndist/\n")
        qdir = os.path.join(tmp, "udiff-q")
        sid = "sort-udiff-1"
        uenv = {"ANTIGRAVITY_CONVERSATION_ID": sid, "EK_DIFF_QUEUE_DIR": qdir}
        rc, out_w, err_w = ek(["sort", "-uw", gi], extra_env=uenv)
        assert rc == 0, (rc, out_w, err_w)
        assert "Sorted 3 lines" in out_w, (rc, out_w, err_w)
        assert "-1 dup" in out_w, (rc, out_w, err_w)
        assert open(gi).read() == ".DS_Store\ndist/\nnode_modules/\n"
        # No leftover temp files
        assert not [n for n in os.listdir(tmp) if n.startswith(".ek-sort-tmp-")], os.listdir(tmp)

        pev = json.dumps({"hookEventName": "PostInvocation", "conversationId": sid, "cwd": tmp, "workspacePaths": [tmp]})
        rc, out_pi, _ = ek(["hooks", "post-invocation"], stdin_text=pev, extra_env=uenv)
        pi_sm = json.loads(out_pi)["injectSteps"][0]["systemMessage"]
        assert rc == 0, pi_sm
        assert pi_sm["systemMessage"] == "", pi_sm
        assert ".gitignore" in pi_sm["metadata"]["user_markdown"], pi_sm

        # Second run is a clean no-op
        rc, out_w2, _ = ek(["sort", "-uw", gi], extra_env=uenv)
        assert rc == 0, out_w2
        assert "already sorted" in out_w2, out_w2

        # Privacy guard blocks .env
        env_file = os.path.join(tmp, ".env")
        with open(env_file, "w") as f:
            f.write("B=2\nA=1\n")
        rc, _, err_p = ek(["sort", env_file])
        assert rc == 2, (rc, err_p)
        assert "blocked sensitive" in err_p.lower(), (rc, err_p)
        rc, _, err_pw = ek(["sort", "-w", env_file])
        assert rc == 2, (rc, err_pw)
        assert "blocked sensitive" in err_pw.lower(), (rc, err_pw)

        # Inline byte-cap + tee on large file
        big = os.path.join(tmp, "big.txt")
        with open(big, "w") as f:
            f.write("\n".join(f"row-{i:04d}-" + ("x" * 60) for i in range(300)) + "\n")
        rc, out_big, _ = ek(["sort", big])
        assert rc == 0, len(out_big)
        assert len(out_big.encode("utf-8")) <= 6500, len(out_big)
        assert "tee:" in out_big, len(out_big)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    print("PASS cli_ls_sort_test")


if __name__ == "__main__":
    assert BIN.exists(), f"Missing release binary {BIN}"
    run_tests()
