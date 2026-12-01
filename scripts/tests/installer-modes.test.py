#!/usr/bin/env python3
"""Drive the public Unix installer against a synthetic loopback release."""
import hashlib
import http.server
import io
import json
import os
from pathlib import Path
import platform
import pty
import select
import shlex
import shutil
import signal
import subprocess
import tarfile
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "website/docs/public/install.sh"
VERSION = "9.8.7"


def target():
    machine = platform.machine()
    if platform.system() == "Darwin" and machine == "x86_64":
        arm = subprocess.run(["sysctl", "-n", "hw.optional.arm64"], capture_output=True)
        if arm.stdout.strip() == b"1":
            machine = "arm64"
    return (
        {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64"}[machine]
        + {"Darwin": "-apple-darwin", "Linux": "-unknown-linux-gnu"}[platform.system()]
    )


TARGET = target()
BINARY = b"""#!/bin/sh
case "$1 $2" in
    'skills refresh'|'skills setup')
        printf '%s\n' "$2" >> "$HOME/skills.log"
        case "${FIXTURE_REFRESH_STATUS:-0}" in
            2) echo "error: unrecognized subcommand 'skills'" >&2; exit 2 ;;
            7) echo "fixture refresh failed" >&2; exit 7 ;;
        esac
        ;;
    *) echo "fixture version" ;;
esac
"""


def archive(files):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        for name, body in files.items():
            info = tarfile.TarInfo(name)
            info.mode = 0o755 if name in ("meshc", "meshpkg") else 0o644
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    return buf.getvalue()


def release_routes():
    routes = {"/latest": json.dumps({"tag_name": "v" + VERSION}).encode()}
    prefix = "/good/v" + VERSION + "/"
    checksums = []
    for name, files in (
        ("meshc", {"meshc": BINARY, "libmesh_rt.a": b"runtime", "libmesh_test_rt.a": b"test"}),
        ("meshpkg", {"meshpkg": BINARY}),
    ):
        filename = f"{name}-v{VERSION}-{TARGET}.tar.gz"
        payload = archive(files)
        routes[prefix + filename] = payload
        routes[prefix.replace("/good/", "/no-checksum/") + filename] = payload
        routes[prefix.replace("/good/", "/bad-checksum/") + filename] = payload
        checksums.append(f"{hashlib.sha256(payload).hexdigest()}  {filename}\n")
    routes[prefix + "SHA256SUMS"] = "".join(checksums).encode()
    routes[prefix.replace("/good/", "/bad-checksum/") + "SHA256SUMS"] = (
        "0" * 64 + checksums[0][64:]
    ).encode()
    return routes


class Release(http.server.BaseHTTPRequestHandler):
    routes = release_routes()

    def do_GET(self):
        body = self.routes.get(self.path)
        self.send_response(404 if body is None else 200)
        self.end_headers()
        if body is not None:
            self.wfile.write(body)

    def log_message(self, *_):
        pass


def environment(home, url, **extra):
    if not home.exists():
        home.mkdir()
        (home / ".zshrc").write_text("# original profile\n")
    env = dict(os.environ, HOME=str(home), SHELL="/bin/zsh", TERM="xterm",
               MESH_INSTALL_RELEASE_API_URL=url + "/latest",
               MESH_INSTALL_RELEASE_BASE_URL=url + "/good",
               MESH_INSTALL_STRICT_PROOF="1", MESH_INSTALL_DOWNLOAD_TIMEOUT_SEC="5")
    for key in ("CI", "NO_COLOR", "FIXTURE_REFRESH_STATUS"):
        env.pop(key, None)
    return dict(env, **extra)


def run_pipe(env, *args):
    result = subprocess.run(["sh", "-s", "--", *args], input=SCRIPT.read_bytes(),
                            env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            timeout=15)
    return result.returncode, result.stdout


def bootstrap_command(agent):
    index = (ROOT / "website/docs/docs/getting-started/index.md").read_text()
    return next(line for line in index.splitlines()
                if line.startswith("sh -c ") and ("--agent" in line) == agent)


def test_bootstrap(root, url):
    curl = shutil.which("curl")
    assert curl, "the published bootstrap command requires curl"
    bin_dir = root / "bootstrap-bin"
    bin_dir.mkdir()
    fake = bin_dir / "curl"
    fake.write_text("""#!/bin/sh
case "$*" in
    *https://meshlang.dev/install.sh*)
        cat "$MESH_BOOTSTRAP_FIXTURE_SCRIPT"
        exit "$MESH_BOOTSTRAP_FIXTURE_STATUS"
        ;;
esac
exec "$MESH_BOOTSTRAP_REAL_CURL" "$@"
""")
    fake.chmod(0o755)
    for mode, agent in (("guided", False), ("agent", True)):
        for name, status, payload in (("failed", 22, SCRIPT),
                                      ("empty", 0, Path(os.devnull)),
                                      ("ok", 0, SCRIPT)):
            home = root / f"bootstrap-{mode}-{name}"
            env = environment(home, url, PATH=str(bin_dir) + os.pathsep + os.environ["PATH"],
                              MESH_BOOTSTRAP_FIXTURE_SCRIPT=str(payload),
                              MESH_BOOTSTRAP_FIXTURE_STATUS=str(status),
                              MESH_BOOTSTRAP_REAL_CURL=curl)
            result = subprocess.run(["sh", "-c", bootstrap_command(agent) + " --no-modify-path"],
                                    env=env, capture_output=True, timeout=15)
            if name != "ok":
                assert result.returncode != 0, result
                if status:
                    assert result.returncode == status, result
                unchanged(home)
            else:
                success((result.returncode, result.stdout + result.stderr), agent=agent)
                installed(home, path=False)


def run_terminal(env, args=(), dialogue=()):
    command = f"cat {shlex.quote(str(SCRIPT))} | sh -s -- {shlex.join(args)}"
    pid, fd = pty.fork()
    if pid == 0:
        os.execve("/bin/sh", ["sh", "-c", command], env)

    transcript = b""
    cursor = 0
    pending = iter(dialogue)
    step = next(pending, None)
    status = None
    deadline = time.monotonic() + 15
    try:
        while time.monotonic() < deadline:
            if step and (index := transcript.find(step[0], cursor)) != -1:
                cursor = index + len(step[0])
                os.write(fd, step[1])
                step = next(pending, None)
            if not select.select([fd], [], [], 0.1)[0]:
                continue
            try:
                chunk = os.read(fd, 65536)
            except OSError:
                break
            if not chunk:
                break
            transcript += chunk
        else:
            raise AssertionError(f"installer did not exit: {transcript!r}")
        _, status = os.waitpid(pid, 0)
        assert step is None, f"missing prompt {step!r}: {transcript!r}"
        return os.waitstatus_to_exitcode(status), transcript.replace(b"\r\n", b"\n")
    finally:
        if status is None:
            os.killpg(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
        os.close(fd)


def installed(home, *, path=True, skills=("refresh",)):
    mesh = home / ".mesh"
    assert (mesh / "version").read_text().strip() == VERSION
    assert (mesh / "bin/meshc").read_bytes() == BINARY
    assert (mesh / "bin/meshpkg").read_bytes() == BINARY
    assert (mesh / "lib/libmesh_rt.a").read_bytes() == b"runtime"
    assert (mesh / "lib/libmesh_test_rt.a").read_bytes() == b"test"
    assert (mesh / "env").exists() == path
    assert ("# Mesh compiler" in (home / ".zshrc").read_text()) == path
    assert (home / "skills.log").read_text().splitlines() == list(skills)


def unchanged(home):
    assert not (home / ".mesh").exists()
    assert (home / ".zshrc").read_text() == "# original profile\n"
    assert not (home / "skills.log").exists()


def plain(output):
    assert b"\x1b" not in output and b"\r" not in output, output
    assert b"Select [1]:" not in output and b"Confirm [2]:" not in output, output


def success(result, *, agent=False):
    status, output = result
    assert status == 0, (status, output)
    if agent:
        plain(output)
        assert output.rstrip().endswith(b"result: success"), output
    return output


def test(root, url):
    for ext in ("sh", "ps1"):
        assert (ROOT / f"tools/install/install.{ext}").read_bytes() == (
            ROOT / f"website/docs/public/install.{ext}").read_bytes()

    test_bootstrap(root, url)

    home = root / "agent-pipe"
    env = environment(home, url)
    output = success(run_pipe(env, "--agent"), agent=True)
    assert output.count(b"Verified SHA-256:") == 2
    assert b"meshc skills setup --yes --target <agent>" in output
    installed(home)
    output = success(run_pipe(env, "--agent"), agent=True)
    assert b"already installed and up-to-date" in output
    assert b"Downloading" not in output
    installed(home, skills=("refresh", "refresh"))

    for name, args, extra, runner, path in [
        ("agent-terminal", ("--yes", "--agent", "--no-modify-path"), {}, run_terminal, False),
        ("yes-terminal", ("--yes",), {}, run_terminal, True),
        ("short-yes", ("-y",), {}, run_pipe, True),
        ("auto-pipe", (), {}, run_pipe, True),
        ("dumb-terminal", (), {"TERM": "dumb"}, run_terminal, True),
        ("ci-terminal", (), {"CI": "1"}, run_terminal, True),
    ]:
        home = root / name
        env = environment(home, url, **extra)
        result = runner(env, args) if runner == run_terminal else runner(env, *args)
        output = success(result, agent="--agent" in args)
        plain(output)
        installed(home, path=path)

    home = root / "agent-terminal"
    env = environment(home, url)
    output = success(run_pipe(env, "--agent"), agent=True)
    assert b"already installed and up-to-date" in output and b"Downloading" not in output
    installed(home, skills=("refresh", "refresh"))
    assert (home / ".zshrc").read_text().count("# Mesh compiler") == 1

    home = root / "human-default"
    output = success(run_terminal(environment(home, url, NO_COLOR="1"), dialogue=(
        (b"Select [1]:", b"\n"), (b"Confirm [2]:", b"1\n"),
    )))
    for stage in (b"[01/04]", b"[02/04]", b"[03/04]", b"[04/04]"):
        assert stage in output
    assert b"Review installation" in output and b"\x1b" not in output
    installed(home)

    home = root / "human-custom"
    output = success(run_terminal(environment(home, url), dialogue=(
        (b"Select [1]:", b"abc\n"), (b"Select [1]:", b"2\n"),
        (b"Version (latest", b"../oops\n"), (b"Version (latest", ("v" + VERSION).encode() + b"\n"),
        (b"PATH [1]:", b"2\n"), (b"Skills [1]:", b"2\n"),
        (b"Confirm [2]:", b"1\n"),
    )))
    assert b"Choose 1, 2, or 0 to cancel." in output
    assert b"Enter a valid release version or latest." in output
    assert b"Fetching latest version" not in output
    installed(home, path=False, skills=("refresh", "setup"))

    for name, dialogue in [
        ("cancel-menu", ((b"Select [1]:", b"0\n"),)),
        ("cancel-confirm", ((b"Select [1]:", b"\n"), (b"Confirm [2]:", b"\n"))),
        ("eof-menu", ((b"Select [1]:", b"\x04"),)),
        ("eof-confirm", ((b"Select [1]:", b"\n"), (b"Confirm [2]:", b"\x04"))),
    ]:
        home = root / name
        output = success(run_terminal(environment(home, url), dialogue=dialogue))
        assert b"cancelled. No changes made." in output
        unchanged(home)

    home = root / "uninstall-cancel"
    env = environment(home, url)
    success(run_pipe(env, "--yes"))
    output = success(run_terminal(env, ("--uninstall",), ((b"Select [1]:", b"\n"),)))
    assert b"cancelled" in output
    installed(home)
    success(run_pipe(env, "--uninstall", "--agent"), agent=True)
    assert not (home / ".mesh").exists()
    assert "# Mesh compiler" not in (home / ".zshrc").read_text()

    for name, base, message in [
        ("missing-checksum", "no-checksum", b"Could not download SHA256SUMS in staged-proof mode"),
        ("bad-checksum", "bad-checksum", b"Checksum verification failed"),
    ]:
        home = root / name
        env = environment(home, url, MESH_INSTALL_RELEASE_BASE_URL=url + "/" + base)
        status, output = run_pipe(env, "--agent")
        assert status == 1 and message in output and b"result: failed" in output, output
        assert b"Verified SHA-256:" not in output
        unchanged(home)

    home = root / "skip-checksum"
    output = success(run_pipe(environment(home, url, MESH_INSTALL_STRICT_PROOF="0",
                                          MESH_INSTALL_RELEASE_BASE_URL=url + "/no-checksum"),
                              "--agent"), agent=True)
    assert b"skipping checksum verification" in output
    assert b"Verified SHA-256:" not in output
    installed(home)

    home = root / "refresh-failed"
    status, output = run_pipe(environment(home, url, FIXTURE_REFRESH_STATUS="7"), "--agent")
    assert status == 1 and b"fixture refresh failed" in output and b"result: failed" in output
    home = root / "legacy-compiler"
    success(run_pipe(environment(home, url, FIXTURE_REFRESH_STATUS="2"), "--agent"), agent=True)
    installed(home)

    home = root / "help"
    env = environment(home, url)
    output = success(run_pipe(env, "--help"))
    assert ("Guided: " + bootstrap_command(False)).encode() in output
    assert ("Agent: " + bootstrap_command(True)).encode() in output
    unchanged(home)


if __name__ == "__main__":
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Release)
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        with tempfile.TemporaryDirectory(prefix="mesh-install-modes-") as directory:
            test(Path(directory), f"http://127.0.0.1:{server.server_port}")
    finally:
        server.shutdown()
        server.server_close()
        worker.join()
    print("installer modes: ok")
