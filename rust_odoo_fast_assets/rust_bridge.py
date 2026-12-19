import json
import logging
import os
import platform
import subprocess

_logger = logging.getLogger(__name__)

MODULE_ROOT = os.path.dirname(os.path.abspath(__file__))
BINARY_NAME = "rust_odoo_fast_assets"


class RustBuildError(Exception):
    """Программа на Rust не вернула пригодный результат."""


def current_arch():
    machine = platform.machine().lower()
    if machine in ("x86_64", "amd64"):
        return "x86_64"
    if machine in ("aarch64", "arm64"):
        return "aarch64"
    return machine


def binary_path():
    return os.path.join(MODULE_ROOT, "bin", current_arch(), BINARY_NAME)


def inspect_binary():
    path = binary_path()
    arch = current_arch()
    if not os.path.isfile(path):
        return {"ok": False, "reason": "missing", "path": path, "arch": arch}
    if not os.access(path, os.X_OK):
        return {"ok": False, "reason": "not_executable", "path": path, "arch": arch}
    try:
        completed = subprocess.run(
            [path, "--help"],
            check=False,
            capture_output=True,
            text=True,
            timeout=10,
        )
    except OSError:
        return {"ok": False, "reason": "cannot_run", "path": path, "arch": arch}
    if completed.returncode != 0:
        return {"ok": False, "reason": "cannot_run", "path": path, "arch": arch}
    return {"ok": True, "reason": "", "path": path, "arch": arch}


def run_rust(payload):
    status = inspect_binary()
    if not status["ok"]:
        raise FileNotFoundError(status["path"] if status["reason"] != "missing" else status["arch"])
    completed = subprocess.run(
        [status["path"]],
        input=json.dumps(payload),
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    if completed.stderr:
        for line in completed.stderr.splitlines():
            _logger.warning("rust_odoo_fast_assets: %s", line)
    if completed.returncode != 0:
        reason = (completed.stderr or completed.stdout or f"exit {completed.returncode}").strip()
        raise RustBuildError(reason)
    if not completed.stdout.strip():
        raise RustBuildError("empty response")
    try:
        return json.loads(completed.stdout)
    except json.JSONDecodeError as exc:
        raise RustBuildError(f"invalid JSON: {exc}") from exc
