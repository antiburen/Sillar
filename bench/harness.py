"""Starting engines, timing them, and cleaning up every process they leave behind."""
import ctypes
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time

import meter

HERE = os.path.dirname(os.path.abspath(__file__))
PR_SET_CHILD_SUBREAPER = 36


def become_subreaper():
    """Orphans of an engine are reparented here, so they are counted and reaped."""
    if ctypes.CDLL(None, use_errno=True).prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "prctl")


def privileged_sampler_available():
    if os.geteuid() == 0:
        return False
    try:
        return subprocess.run(["sudo", "-n", "true"], capture_output=True, timeout=10).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


class Sampler:
    """Peak PSS of every process below this one while the block runs."""

    elevate = ["sudo", "-n"]

    def __init__(self, interval, privileged):
        self.interval, self.privileged = interval, privileged
        self.result = None

    def __enter__(self):
        if self.privileged:
            self.helper = subprocess.Popen(
                self.elevate + [sys.executable, "-I", os.path.join(HERE, "meter.py"),
                 str(os.getpid()), str(self.interval)],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE)
            if self.helper.stdout.readline().strip() != b"ready":
                raise RuntimeError("the privileged sampler did not start")
            Running.helpers.add(self.helper.pid)
        else:
            self.peak = meter.Peak()
            self.stop = threading.Event()
            self.thread = threading.Thread(target=self._loop)
            self.thread.start()
        return self

    def _loop(self):
        while not self.stop.is_set():
            self.peak.sample(os.getpid(), Running.helpers)
            self.stop.wait(self.interval)

    def __exit__(self, *exc):
        if self.privileged:
            self.helper.stdin.close()
            line = self.helper.stdout.readline()
            self.helper.wait()
            self.helper.stdout.close()
            Running.helpers.discard(self.helper.pid)
            self.result = json.loads(line)
        else:
            self.stop.set()
            self.thread.join()
            self.result = self.peak.result()


class Running:
    """One engine launch with its own process accounting."""

    helpers = set()

    def __init__(self, argv, home, **popen):
        env = {"HOME": home, "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8", "TZ": "UTC",
               "XDG_RUNTIME_DIR": home}
        self.stderr = tempfile.TemporaryFile()
        popen.setdefault("stdin", subprocess.DEVNULL)
        popen.setdefault("stdout", subprocess.DEVNULL)
        self.started = time.monotonic()
        self.proc = subprocess.Popen(argv, env=env, cwd=home, stderr=self.stderr,
                                     start_new_session=True, **popen)
        self.cpu = 0.0
        self.returncode = None

    def _reap(self, pid, status, usage):
        self.cpu += usage.ru_utime + usage.ru_stime
        if pid == self.proc.pid:
            self.returncode = os.waitstatus_to_exitcode(status)
            self.proc.returncode = self.returncode

    def finish(self, timeout, complete=None):
        """Waits for the main process, then for its descendants; kills what is still there.

        `complete` says whether the output is already whole; the first time it does goes in `ready`.
        """
        self.ready = None
        deadline = time.monotonic() + timeout
        timed_out = False
        while self.returncode is None:
            if complete and self.ready is None and complete():
                self.ready = time.monotonic()
            pid, status, usage = os.wait4(self.proc.pid, os.WNOHANG)
            if pid:
                self.exited = time.monotonic()
                self._reap(pid, status, usage)
                break
            if time.monotonic() > deadline:
                timed_out = True
                self.exited = time.monotonic()
                break
            time.sleep(0.0005)
        self.killed = self._collect(0.0 if timed_out else 2.0)
        self.stderr.seek(0)
        self.errors = self.stderr.read()[-2000:].decode("utf-8", "replace")
        self.stderr.close()
        if timed_out:
            raise TimeoutError("still running after %s s: %s" % (timeout, self.errors[-300:]))
        return self.exited - self.started

    def _collect(self, grace):
        killed = 0
        deadline = time.monotonic() + grace
        while True:
            left = meter.descendants(os.getpid(), meter.process_table(), self.helpers)
            if not left:
                return killed
            for pid in left:
                try:
                    done, status, usage = os.wait4(pid, os.WNOHANG)
                except ChildProcessError:
                    continue
                if done:
                    self._reap(done, status, usage)
            if time.monotonic() > deadline:
                for pid in left:
                    try:
                        os.kill(pid, signal.SIGKILL)
                        killed += 1
                    except ProcessLookupError:
                        pass
                deadline = time.monotonic() + 1.0
            time.sleep(0.002)


class Homes:
    """A persistent home per engine (warm profile and caches), removed at the end."""

    def __init__(self):
        self.root = tempfile.mkdtemp(prefix="bench-")

    def get(self, name):
        path = os.path.join(self.root, "".join(c if c.isalnum() else "_" for c in name))
        os.makedirs(path, mode=0o700, exist_ok=True)
        return path

    def close(self):
        shutil.rmtree(self.root, ignore_errors=True)
