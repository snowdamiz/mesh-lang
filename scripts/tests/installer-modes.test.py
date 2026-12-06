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
import re
import select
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
SGR = re.compile(rb"\x1b\[[0-9;]*m")
# Keys as a terminal sends them, and the guided installer's active-prompt mark.
UP, DOWN, ENTER, ESCAPE, CTRL_C, CTRL_D = b"\x1b[A", b"\x1b[B", b"\r", b"\x1b", b"\x03", b"\x04"
ACTIVE = "◆  ".encode()
INSTALL = ACTIVE + b"Install Mesh v" + VERSION.encode() + b"?"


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
        path = self.path
        if path.startswith("/slow/"):
            # Long enough for a test to interrupt the download.
            time.sleep(3)
            path = path.replace("/slow/", "/good/", 1)
        body = self.routes.get(path)
        try:
            self.send_response(404 if body is None else 200)
            self.end_headers()
            if body is not None:
                self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def log_message(self, *_):
        pass


def environment(home, url, **extra):
    if not home.exists():
        home.mkdir()
        (home / ".zshrc").write_text("# original profile\n")
    env = dict(os.environ, HOME=str(home), SHELL="/bin/zsh", TERM="xterm", LANG="C.UTF-8",
               MESH_INSTALL_RELEASE_API_URL=url + "/latest",
               MESH_INSTALL_RELEASE_BASE_URL=url + "/good",
               MESH_INSTALL_STRICT_PROOF="1", MESH_INSTALL_DOWNLOAD_TIMEOUT_SEC="5")
    for key in ("CI", "NO_COLOR", "FIXTURE_REFRESH_STATUS", "LC_ALL", "LC_CTYPE", "ZDOTDIR",
                "COLORTERM"):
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
    pid, fd = pty.fork()
    if pid == 0:
        # Wait for the installer itself, not a pipeline shell that can die on
        # terminal SIGINT before reporting the installer's cancellation status.
        with SCRIPT.open("rb") as script:
            os.dup2(script.fileno(), 0)
        os.execve("/bin/sh", ["sh", "-s", "--", *args], env)

    transcript = b""
    cursor = 0
    pending = iter(dialogue)
    step = next(pending, None)
    status = None
    deadline = time.monotonic() + 15
    try:
        while time.monotonic() < deadline:
            # Match prompts in the text as drawn, ignoring the colours around it.
            visible = SGR.sub(b"", transcript)
            if step and (index := visible.find(step[0], cursor)) != -1:
                cursor = index + len(step[0])
                # An optional third item waits before pressing the keys.
                time.sleep(step[2] if len(step) > 2 else 0)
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
    # zsh gets the PATH line in .zshenv, which every zsh reads before .zshrc.
    zshenv = home / ".zshenv"
    assert (zshenv.exists() and "# Mesh compiler" in zshenv.read_text()) == path
    assert (home / ".zshrc").read_text() == "# original profile\n"
    assert (home / "skills.log").read_text().splitlines() == list(skills)


def unchanged(home):
    assert not (home / ".mesh").exists()
    assert (home / ".zshrc").read_text() == "# original profile\n"
    assert not (home / ".zshenv").exists()
    assert not (home / "skills.log").exists()


def plain(output):
    assert b"\x1b" not in output and b"\r" not in output, output
    assert b"Toolchain installer" not in output and b"Install Mesh v" not in output, output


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
    assert (home / ".zshenv").read_text().count("# Mesh compiler") == 1

    home = root / "human-default"
    output = success(run_terminal(environment(home, url, NO_COLOR="1"), dialogue=(
        (INSTALL, ENTER),
    )))
    assert not SGR.search(output), output
    for text in (b"Toolchain installer", b"Install plan", b"Add to ~/.zshenv",
                 b"Installed meshc v9.8.7  SHA-256 verified", b"Next steps",
                 b"meshc skills setup", b"Mesh v9.8.7 is ready."):
        assert text in output, (text, output)
    installed(home)

    output = success(run_terminal(environment(home, url), dialogue=((INSTALL, ENTER),)))
    assert b"Mesh v9.8.7 is already installed" in output and b"Downloading" not in output
    installed(home, skills=("refresh", "refresh"))
    assert (home / ".zshenv").read_text().count("# Mesh compiler") == 1

    home = root / "human-custom"
    output = success(run_terminal(environment(home, url, COLORTERM="truecolor"), dialogue=(
        (INSTALL, b"x" + DOWN + ENTER),
        (ACTIVE + b"Version", b"../oops\n"),
        (b"Enter a release version like 0.1.12, or latest", ("v" + VERSION).encode() + b"\n"),
        (ACTIVE + b"Add Mesh to your shell PATH?", DOWN + ENTER),
        (ACTIVE + b"Set up the Mesh skill", UP + ENTER),
        (INSTALL, ENTER),
    )))
    assert b"\x1b[38;2;255;90;31m" in output, "the guided installer uses the Mesh accent"
    assert b"Leave unchanged" in output and b"Refresh, then run meshc skills setup" in output
    assert b"Mesh skill setup" in output
    installed(home, path=False, skills=("refresh", "setup"))

    home = root / "pinned"
    output = success(run_terminal(environment(home, url), ("--version", "v" + VERSION),
                                  ((INSTALL, ENTER),)))
    assert b"Finding the latest Mesh release" not in output
    installed(home)

    home = root / "ascii"
    output = success(run_terminal(environment(home, url, LANG="C"), dialogue=(
        (b"*  Install Mesh v9.8.7?", ENTER),
    )))
    assert all(byte < 0x80 for byte in output), output
    installed(home)

    for name, dialogue in [
        ("cancel-escape", ((INSTALL, ESCAPE),)),
        ("cancel-option", ((INSTALL, DOWN + DOWN + ENTER),)),
        ("cancel-wrap", ((INSTALL, UP + ENTER),)),
        ("eof-menu", ((INSTALL, CTRL_D),)),
        ("eof-version", ((INSTALL, DOWN + ENTER), (ACTIVE + b"Version", CTRL_D))),
        ("cancel-path", ((INSTALL, DOWN + ENTER), (ACTIVE + b"Version", b"\n"),
                         (ACTIVE + b"Add Mesh to your shell PATH?", ESCAPE))),
    ]:
        home = root / name
        output = success(run_terminal(environment(home, url), dialogue=dialogue))
        assert b"Installation cancelled. No changes made." in output, output
        assert b"Downloading" not in output
        unchanged(home)

    home = root / "interrupt"
    status, output = run_terminal(environment(home, url), dialogue=((INSTALL, CTRL_C),))
    assert status == 130 and b"Installation cancelled. No changes made." in output, output
    unchanged(home)

    home = root / "uninstall-guided"
    env = environment(home, url)
    success(run_pipe(env, "--yes"))
    remove = ACTIVE + b"Remove Mesh from this computer?"
    output = success(run_terminal(env, ("--uninstall",), ((remove, ENTER),)))
    assert b"Uninstall cancelled. No changes made." in output
    installed(home)
    output = success(run_terminal(env, ("--uninstall",), ((remove, UP + ENTER),)))
    assert b"Mesh has been uninstalled." in output
    assert not (home / ".mesh").exists()
    assert "# Mesh compiler" not in (home / ".zshenv").read_text()

    home = root / "uninstall-cancel"
    env = environment(home, url)
    success(run_pipe(env, "--yes"))
    success(run_pipe(env, "--uninstall", "--agent"), agent=True)
    assert not (home / ".mesh").exists()
    assert "# Mesh compiler" not in (home / ".zshenv").read_text()

    # Profiles from earlier installers keep their .zshrc line. Sourcing the env
    # file from both .zshrc and .zshenv must add the directory to PATH once.
    home = root / "legacy-zshrc"
    env = environment(home, url)
    (home / ".zshrc").write_text('# original profile\n\n# Mesh compiler\n. "%s/.mesh/env"\n' % home)
    success(run_pipe(env, "--yes"))
    assert "# Mesh compiler" in (home / ".zshenv").read_text()
    path = subprocess.run(["sh", "-c", '. "$HOME/.mesh/env"; . "$HOME/.mesh/env"; printf %s "$PATH"'],
                          env=env, capture_output=True, text=True, check=True).stdout
    assert path.split(":").count(str(home / ".mesh/bin")) == 1, path
    success(run_pipe(env, "--uninstall", "--agent"), agent=True)
    assert (home / ".zshrc").read_text() == "# original profile\n\n"
    assert "# Mesh compiler" not in (home / ".zshenv").read_text()

    # A ~/.zshenv that exports ZDOTDIR is still what new terminals read first.
    # Without one, ZDOTDIR came from elsewhere and its .zshenv is the one read.
    for name, own_zshenv in (("zdotdir-from-zshenv", True), ("zdotdir-global", False)):
        home = root / name
        env = environment(home, url, ZDOTDIR=str(home / ".config/zsh"))
        (home / ".config/zsh").mkdir(parents=True)
        if own_zshenv:
            (home / ".zshenv").write_text('export ZDOTDIR="$HOME/.config/zsh"\n')
        success(run_pipe(env, "--yes"))
        written = home / ".zshenv" if own_zshenv else home / ".config/zsh/.zshenv"
        assert "# Mesh compiler" in written.read_text(), name
        assert own_zshenv or not (home / ".zshenv").exists(), name

    # zsh reads .zshenv in every shell, so a hand-deleted ~/.mesh stays quiet.
    home = root / "deleted-by-hand"
    env = environment(home, url)
    success(run_pipe(env, "--yes"))
    shutil.rmtree(home / ".mesh")
    quiet = subprocess.run(["sh", "-c", '. "$HOME/.zshenv"'], env=env, capture_output=True, text=True)
    assert quiet.returncode == 0 and quiet.stdout == quiet.stderr == "", quiet

    # Ctrl-C during a download stops it and still restores the terminal output.
    home = root / "interrupt-download"
    status, output = run_terminal(environment(home, url, MESH_INSTALL_RELEASE_BASE_URL=url + "/slow"),
                                  dialogue=((INSTALL, ENTER), (b"Downloading meshc", CTRL_C, 0.5)))
    assert status == 130 and b"Installation cancelled. No changes made." in output, output
    unchanged(home)

    home = root / "guided-download-failure"
    status, output = run_terminal(environment(home, url), ("--version", "1.2.3"),
                                  ((ACTIVE + b"Install Mesh v1.2.3?", ENTER),))
    assert status != 0, output
    assert b"Failed to download meshc v1.2.3." in output, output
    assert b"Installation failed. No changes made." in output, output
    unchanged(home)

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
