#!/usr/bin/env python3
"""Checks what gitview actually sends to a terminal.

The rendered-UI tests assert on ratatui's buffer, which happily stores a
24-bit colour that the terminal in front of you cannot display. Apple Terminal
is the case that bit us: it reports TERM=xterm-256color, does not set
COLORTERM, and misreads ESC[48;2;R;G;Bm as separate SGR parameters -- so a
true-colour background painted the whole diff instead of failing quietly.

This runs the real binary in a pty of a real size, presses q, and counts the
colour sequences it wrote. What matters:

  * a 256-colour terminal must receive no 38;2 or 48;2 at all
  * turning highlighting on must raise the colour count over --no-highlight

Usage:
    python3 scripts/ansi-check.py <label> <ENV=VAL,...> <command...>

    # a repository whose newest commit touches one source file works best
    python3 scripts/ansi-check.py "256" "COLORTERM=,TERM=xterm-256color" \
        target/release/gitview /path/to/repo

An empty value unsets the variable, which is how the Apple Terminal case is
reproduced.
"""
import fcntl, os, pty, struct, subprocess, sys, termios, time

def run(argv, env_overrides, rows=40, cols=130, settle=1.2):
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    env = dict(os.environ)
    for key, value in env_overrides.items():
        if value is None:
            env.pop(key, None)
        else:
            env[key] = value
    proc = subprocess.Popen(argv, stdin=slave, stdout=slave, stderr=slave, env=env, close_fds=True)
    os.close(slave)
    time.sleep(settle)          # let it draw at least one full frame
    os.write(master, b"q")
    out = b""
    deadline = time.time() + 5
    while time.time() < deadline:
        try:
            chunk = os.read(master, 1 << 16)
        except OSError:
            break
        if not chunk:
            break
        out += chunk
        if proc.poll() is not None and len(chunk) == 0:
            break
    proc.wait(timeout=5)
    os.close(master)
    return proc.returncode, out

if __name__ == "__main__":
    label = sys.argv[1]
    overrides = {}
    for pair in sys.argv[2].split(","):
        if not pair:
            continue
        k, _, v = pair.partition("=")
        overrides[k] = v or None
    code, out = run(sys.argv[3:], overrides)
    counts = {seq: out.count(seq.encode()) for seq in ("38;2;", "38;5;", "48;2;", "48;5;")}
    print(f"  {label:<34} exit={code} bytes={len(out):>6}  "
          + "  ".join(f"{k}{v:>4}" for k, v in counts.items()))
