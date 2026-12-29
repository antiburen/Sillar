#!/usr/bin/env python3
"""Runs the comparison and writes raw.jsonl and results.md. Standard library only; see README.md."""
import argparse
import base64
import json
import os
import platform
import shlex
import signal
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import drivers
import features
import harness
import pages
import report
from server import Server

TESTS = ("size", "start_picture", "start_html", "session", "heavy", "js", "features")


def busy_fraction(seconds=0.5):
    def read():
        with open("/proc/stat") as f:
            v = [int(x) for x in f.readline().split()[1:9]]
        return sum(v), v[3] + v[4]

    total0, idle0 = read()
    time.sleep(seconds)
    total1, idle1 = read()
    return 1 - (idle1 - idle0) / max(1, total1 - total0)


def rotated(items, turn):
    """Every engine takes every position, and the direction alternates."""
    if not items:
        return []
    k = turn % len(items)
    order = items[k:] + items[:k]
    return order if (turn // len(items)) % 2 == 0 else order[::-1]


def installed_bytes(paths):
    total = 0
    for path in paths:
        if os.path.isfile(path):
            total += os.path.getsize(path)
            continue
        if not os.path.isdir(path):
            raise FileNotFoundError(path)
        for folder, _, files in os.walk(path):
            total += sum(os.path.getsize(os.path.join(folder, f)) for f in files
                         if not os.path.islink(os.path.join(folder, f)))
    return total


class Bench:
    def __init__(self, args, engines):
        self.args, self.engines = args, engines
        self.server = Server()
        self.homes = harness.Homes()
        self.records = []
        self.unavailable = {}
        self.commands = {}
        self.busy = []
        self.privileged = not args.no_sudo and harness.privileged_sampler_available()
        os.makedirs(args.out, exist_ok=True)
        self.raw = open(os.path.join(args.out, "raw.jsonl"), "w")

    def record(self, **fields):
        self.records.append(fields)
        self.raw.write(json.dumps(fields) + "\n")
        self.raw.flush()

    def wait_idle(self):
        for _ in range(self.args.idle_tries):
            busy = busy_fraction()
            if busy <= self.args.max_busy:
                break
        self.busy.append(busy)
        return busy

    def one_shot(self, engine, kind, path, gate, sample=False, extra=()):
        """One launch of the engine's command line. Returns timings; raises if the output is wrong."""
        home = self.homes.get(engine["name"])
        with tempfile.TemporaryDirectory() as tmp:
            out = os.path.join(tmp, "out.pdf" if kind == "pdf" else "out.png")
            text = os.path.join(tmp, "stdout")
            argv = drivers.expand(engine[kind], bin=engine["bin"], url=self.server.base + path, out=out,
                                  home=home, width=drivers.WIDTH, height=drivers.HEIGHT)
            argv[1:1] = list(extra)
            self.commands.setdefault((engine["name"], kind),
                                     shlex.join(argv).replace(tmp, "$TMP").replace(home, "$HOME_DIR"))
            target, marker = (text, b"</html>") if kind == "dump" else (out, b"IEND\xaeB`\x82")

            def complete():
                try:
                    with open(target, "rb") as f:
                        f.seek(max(0, os.fstat(f.fileno()).st_size - 64))
                        return marker in f.read()
                except OSError:
                    return False

            sampler = harness.Sampler(0.01, self.privileged) if sample else None
            if sampler:
                sampler.__enter__()
            try:
                with open(text, "wb") as stdout:
                    run = harness.Running(argv, home, stdout=stdout)
                    wall = run.finish(self.args.timeout, complete)
            finally:
                if sampler:
                    sampler.__exit__(None, None, None)
            if run.returncode != 0:
                why = ("killed by %s" % signal.Signals(-run.returncode).name if run.returncode < 0
                       else "exit status %d" % run.returncode)
                raise RuntimeError("%s: %s" % (why, run.errors.strip()[-300:]))
            with open(text if kind == "dump" else out, "rb") as f:
                extra_fields = gate(f.read()) or {}
        fields = {"wall_ms": wall * 1000, "cpu_ms": run.cpu * 1000, "left_behind": run.killed}
        if run.ready is not None:
            fields["output_ms"] = (run.ready - run.started) * 1000
        if sampler:
            fields.update(memory(sampler))
        fields.update(extra_fields)
        return fields

    def session(self, engine, sample=False):
        home = self.homes.get(engine["name"])
        spec = dict(engine, session=drivers.expand(engine["session"], bin=engine["bin"]))
        self.commands.setdefault((engine["name"], "session"),
                                 shlex.join(drivers.expand(spec["session"], home="$HOME_DIR")))
        sampler = harness.Sampler(0.05, self.privileged) if sample else None
        if sampler:
            sampler.__enter__()
        try:
            session = drivers.open_session(spec, home, self.args.timeout)
            try:
                first = time.monotonic()
                for i in range(pages.PAGES_IN_SESSION):
                    session.goto("%s/session/%d" % (self.server.base, i))
                    wanted = pages.session_page(i)[1]
                    got = poll(session, "String(window.ready)", lambda v: v == wanted, 5)
                    if got != wanted:
                        raise ValueError("page %d reported %r, wanted %r" % (i, got, wanted))
                loop = time.monotonic() - first
            finally:
                wall = session.close()
        finally:
            if sampler:
                sampler.__exit__(None, None, None)
        fields = {"wall_ms": wall * 1000, "cpu_ms": session.run.cpu * 1000, "pages_ms": loop * 1000,
                  "left_behind": session.run.killed}
        if sampler:
            fields.update(memory(sampler))
        return fields

    def cell_rounds(self, test, engines, run_one, reps, memory_reps):
        """A discarded warm-up, then timed rounds, then separate rounds with the memory sampler."""
        plan = ([("warmup", 0)] + [("time", r) for r in range(reps)]
                + [("memory", r) for r in range(memory_reps)])
        broken = set()
        for turn, (phase, rep) in enumerate(plan):
            busy = self.wait_idle()
            for engine in rotated(engines, turn):
                if engine["name"] in broken:
                    continue
                try:
                    fields = run_one(engine, phase == "memory")
                    self.record(test=test, engine=engine["name"], phase=phase, rep=rep, busy=busy, ok=True,
                                **fields)
                except Exception as error:  # A failed repetition is a result, not a smaller sample.
                    self.record(test=test, engine=engine["name"], phase=phase, rep=rep, busy=busy, ok=False,
                                error="%s: %s" % (type(error).__name__, str(error)[:400]))
                    if phase == "warmup":
                        broken.add(engine["name"])
            print("  %s: %s %d/%d" % (test, phase, rep + 1, len(plan)), file=sys.stderr, flush=True)

    def using(self, test):
        return [e for e in self.engines if e["name"] not in self.unavailable and test in e.get("tests", TESTS)]

    def probe(self):
        for engine in self.engines:
            kind, path, gate = "dump", "/scripted", lambda data: pages.scripted_ok(data.decode("utf-8", "replace"))
            try:
                if not os.path.exists(engine["bin"]):
                    raise FileNotFoundError(engine["bin"])
                if engine.get(kind):
                    self.one_shot(engine, kind, path, gate)
                else:
                    spec = dict(engine, session=drivers.expand(engine["session"], bin=engine["bin"]))
                    drivers.open_session(spec, self.homes.get(engine["name"]), 30).close()
            except Exception as error:
                self.unavailable[engine["name"]] = "%s: %s" % (type(error).__name__, str(error)[:400])
                print("UNAVAILABLE %s: %s" % (engine["name"], self.unavailable[engine["name"]]), file=sys.stderr)

    def run_size(self):
        for engine in self.engines:
            try:
                fields = {"installed": installed_bytes(engine["installed"])}
                if engine.get("download"):
                    fields["download"] = installed_bytes(engine["download"])
                self.record(test="size", engine=engine["name"], phase="once", ok=True, **fields)
            except Exception as error:
                if engine.get("installed"):
                    self.record(test="size", engine=engine["name"], phase="once", ok=False, error=str(error))

    def run_one_shot(self, test, kind, path, gate):
        self.cell_rounds(test, self.using(test.split(":")[0]),
                         lambda engine, sample: self.one_shot(engine, kind, path, gate, sample),
                         self.args.reps, self.args.memory_reps)

    def run_session(self):
        engines = [e for e in self.using("session") if e.get("session")]
        self.cell_rounds("session", engines, self.session, self.args.reps, self.args.memory_reps)

    def run_js(self):
        for index, (name, _, reference) in enumerate(pages.JS_CASES):
            expected = reference()

            def gate(data, expected=expected):
                text = data.decode("utf-8", "replace")
                start = text.find(">result=")
                if start < 0:
                    raise ValueError("no result in the page")
                words = dict(w.split("=") for w in text[start + 1:text.find(" end<", start)].split())
                if words["result"] != str(expected):
                    raise ValueError("result %s, wanted %s" % (words["result"], expected))
                return {"script_ms": float(words["ms"])}

            self.cell_rounds("js:" + name, self.using("js"),
                             lambda engine, sample: self.one_shot(engine, "dump", "/js/%d" % index, gate),
                             self.args.reps, 0)

    def record_clip(self):
        for engine in self.engines:
            if engine["name"] in self.unavailable or engine.get("protocol") != "devtools":
                continue
            try:
                spec = dict(engine, session=drivers.expand(engine["session"], bin=engine["bin"]))
                session = drivers.open_session(spec, self.homes.get(engine["name"]), self.args.timeout)
                try:
                    session.goto(self.server.base + "/small")
                    clip = base64.b64decode(session.evaluate(features.RECORD))
                finally:
                    session.close()
                if clip:
                    self.server.routes["/clip.webm"] = ("video/webm", clip)
                    return engine["name"]
            except Exception as error:
                print("cannot record the clip with %s: %s" % (engine["name"], error), file=sys.stderr)
        return None

    def feature(self, engine, key, extra=()):
        if key == "pdf_open":
            self.one_shot(engine, "screenshot", "/doc.pdf",
                          lambda data: pages.check_png(data, features.PDF_PIXELS, (1280, 720)), extra=extra)
        elif key == "pdf_export":
            def gate(data):
                if not data.startswith(b"%PDF-"):
                    raise ValueError("not a PDF")

            self.one_shot(engine, "pdf", "/small", gate, extra=extra)
        else:
            spec = dict(engine, session=drivers.expand(engine["session"], bin=engine["bin"]))
            spec["session"][1:1] = list(extra)
            session = drivers.open_session(spec, self.homes.get(engine["name"]), 30)
            try:
                session.goto(self.server.base + "/feature/" + key)
                verdict = poll(session, "String(window.verdict)", lambda v: v not in (None, "undefined"), 20)
            finally:
                session.close()
            if verdict != "yes":
                raise ValueError(str(verdict).removeprefix("no: "))

    def pdf_in_session(self, engine):
        """For a viewer that paints after the load event: capture until the page shows, up to 10 s."""
        spec = dict(engine, session=drivers.expand(engine["session"], bin=engine["bin"]))
        session = drivers.open_session(spec, self.homes.get(engine["name"]), 30)
        try:
            session.goto(self.server.base + "/doc.pdf")
            deadline = time.monotonic() + 10
            while True:
                try:
                    pages.check_png(session.screenshot(), features.PDF_PIXELS, (1280, 720))
                    return
                except ValueError:
                    if time.monotonic() > deadline:
                        raise
                    time.sleep(0.25)
        finally:
            session.close()

    def run_features(self):
        clip = self.record_clip()
        rows = [(key, label) for key, label, _ in features.FEATURES]
        rows += [("pdf_open", "PDF: opens and paints a document"), ("pdf_export", "PDF: exports a page")]
        for key, label in rows:
            for engine in self.using("features"):
                need = {"pdf_open": "screenshot", "pdf_export": "pdf"}.get(key, "session")
                if not engine.get(need):
                    verdict = "not measured (no %s command)" % need
                elif key == "video" and not clip:
                    verdict = "not measured (no engine here could record the clip)"
                else:
                    try:
                        self.feature(engine, key)
                        verdict = "yes"
                    except Exception as error:
                        verdict = "no: " + str(error).replace("\n", " ")[:160]
                        if engine.get("feature_retry"):
                            try:
                                self.feature(engine, key, engine["feature_retry"])
                                verdict = "yes, only with " + " ".join(engine["feature_retry"])
                            except Exception:
                                pass
                        if key == "pdf_open" and engine.get("protocol") == "devtools":
                            try:
                                self.pdf_in_session(engine)
                                verdict = "yes, in a running session (the one-shot screenshot is too early)"
                            except Exception as late:
                                verdict = "no: in a session, " + str(late).replace("\n", " ")[:120]
                self.record(test="features", engine=engine["name"], phase="once", ok=True, key=key,
                            label=label, verdict=verdict)
            print("  features: %s" % key, file=sys.stderr, flush=True)

    def run(self):
        tests = self.args.tests.split(",")
        if "size" in tests:
            self.run_size()
        self.probe()
        if "start_picture" in tests:
            self.run_one_shot("start_picture", "screenshot", "/small",
                              lambda data: pages.check_png(data, pages.SMALL_PIXELS, (1280, 720)))
        if "start_html" in tests:
            self.run_one_shot("start_html", "dump", "/scripted",
                              lambda data: pages.scripted_ok(data.decode("utf-8", "replace")))
        if "session" in tests:
            self.run_session()
        if "heavy" in tests:
            probes = pages.heavy_page()[1]
            self.run_one_shot("heavy", "screenshot", "/heavy",
                              lambda data: pages.check_png(data, probes, (1280, 720)))
        if "js" in tests:
            self.run_js()
        if "features" in tests:
            self.run_features()

    def finish(self):
        self.raw.close()
        meta = {"host": host(), "reps": self.args.reps, "memory_reps": self.args.memory_reps,
                "sampler": "privileged" if self.privileged else "same user",
                "max_busy_seen": max(self.busy, default=0), "busy_limit": self.args.max_busy,
                "unavailable": self.unavailable,
                "engines": {e["name"]: e.get("version", "") for e in self.engines},
                "commands": ["%s (%s): %s" % (name, kind, line)
                             for (name, kind), line in sorted(self.commands.items())]}
        names = [e["name"] for e in self.engines]
        with open(os.path.join(self.args.out, "results.md"), "w") as f:
            f.write(report.render(meta, names, self.records))
        with open(os.path.join(self.args.out, "meta.json"), "w") as f:
            json.dump(meta, f, indent=1)
        self.server.close()
        self.homes.close()


def poll(session, expression, done, seconds):
    deadline = time.monotonic() + seconds
    while True:
        value = session.evaluate(expression)
        if done(value) or time.monotonic() > deadline:
            return value
        time.sleep(0.01)


def memory(sampler):
    result = sampler.result
    if result["unreadable"]:
        raise PermissionError("%d memory maps could not be read; run with passwordless sudo"
                              % result["unreadable"])
    return {"pss_mib": result["peak_kib"] / 1024, "processes": result["processes"],
            "samples": result["samples"]}


def host():
    def first(path, key):
        try:
            with open(path) as f:
                return next((l.split(":", 1)[1].strip() for l in f if l.startswith(key)), "?")
        except OSError:
            return "?"

    flags = first("/proc/cpuinfo", "flags").split()
    return {"cpu": first("/proc/cpuinfo", "model name"), "cpus": os.cpu_count(),
            "avx2": "avx2" in flags, "memory": first("/proc/meminfo", "MemTotal"),
            "kernel": platform.release(), "python": platform.python_version()}


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--engines", required=True, help="JSON file describing the engines")
    p.add_argument("--out", required=True)
    p.add_argument("--tests", default=",".join(TESTS))
    p.add_argument("--reps", type=int, default=15)
    p.add_argument("--memory-reps", type=int, default=10)
    p.add_argument("--timeout", type=float, default=120)
    p.add_argument("--max-busy", type=float, default=0.05)
    p.add_argument("--idle-tries", type=int, default=600)
    p.add_argument("--no-sudo", action="store_true", help="never start the memory sampler with sudo")
    args = p.parse_args()
    args.out = os.path.abspath(args.out)
    with open(args.engines) as f:
        engines = json.load(f)["engines"]
    harness.become_subreaper()
    bench = Bench(args, engines)
    try:
        bench.run()
    finally:
        bench.finish()


if __name__ == "__main__":
    main()
