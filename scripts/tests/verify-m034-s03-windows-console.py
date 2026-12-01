"""Run the Windows installer proof with a real pseudoconsole."""

import re
import select
import time

from winpty import Backend, PtyProcess

UP, DOWN, ENTER = "\x1b[A", "\x1b[B", "\r"


def compact(text):
    # The pseudoconsole may redraw runs of spaces as cursor movement.
    return re.sub(r"\s+", "", text)


def active(title):
    """Match a guided prompt while it waits for keys, not its answered copy."""
    return tuple(compact(mark + title) for mark in ("*", "◆"))


def main():
    answers = iter([
        # cancel: the menu wraps from its first option to Cancel.
        (active("Install Mesh v"), UP + ENTER),
        # decline: install with the defaults.
        (active("Install Mesh v"), ENTER),
        # accept: latest version, no PATH change, then the skill setup prompts.
        (active("Install Mesh v"), DOWN + ENTER),
        (active("Version"), "latest" + ENTER),
        (active("Add Mesh to your user PATH?"), DOWN + ENTER),
        (active("Set up the Mesh skill"), DOWN + ENTER),
        (active("Install Mesh v"), ENTER),
        ((compact("Tools (Enter to cancel):"),), "1" + ENTER),
        ((compact("Scope (Enter to cancel):"),), "1" + ENTER),
        ((compact("Install the Mesh skill? [y/N]"),), "y" + ENTER),
    ])
    terminal = PtyProcess.spawn(
        ["pwsh", "-NoLogo", "-NoProfile", "-File", "scripts/verify-m034-s03.ps1", "-InteractiveSkills"],
        dimensions=(40, 240),
        backend=Backend.ConPTY,
    )
    escape = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
    deadline = time.monotonic() + 600
    pending = next(answers, None)
    buffer = ""
    try:
        while time.monotonic() < deadline:
            ready, _, _ = select.select([terminal], [], [], 0.25)
            if not ready:
                if not terminal.isalive():
                    break
                continue
            try:
                chunk = terminal.read(4096)
            except EOFError:
                break
            print(chunk, end="", flush=True)
            if pending is None:
                continue
            buffer = compact(escape.sub("", buffer + chunk))[-4096:]
            prompts, keys = pending
            found = [prompt for prompt in prompts if prompt in buffer]
            if found:
                terminal.write(keys)
                buffer = buffer.split(found[0], 1)[1]
                pending = next(answers, None)
        else:
            raise TimeoutError(f"Windows installer proof timed out waiting for {pending!r}")

        if pending is not None:
            raise RuntimeError(f"Windows installer proof ended before prompt {pending[0]!r}")
        while terminal.isalive() and time.monotonic() < deadline:
            time.sleep(0.05)
        if terminal.isalive() or terminal.exitstatus != 0:
            raise RuntimeError(f"Windows installer proof exit status: {terminal.exitstatus}")
    finally:
        terminal.close(force=True)


if __name__ == "__main__":
    main()
