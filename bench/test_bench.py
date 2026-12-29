"""Tests of the benchmark itself: its gates must reject wrong output and its accounting must add up."""
import html.parser
import os
import subprocess
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import drivers
import harness
import meter
import pages
import report
import run


class Count(html.parser.HTMLParser):
    elements = 0

    def handle_starttag(self, tag, attrs):
        self.elements += 1


class Gates(unittest.TestCase):
    def test_picture_must_match_size_and_colors(self):
        red = pages.png(8, 4, pages.RED)
        pages.check_png(red, {(3, 3): pages.RED}, (8, 4))
        for wanted, size in (({(3, 3): pages.GREEN}, (8, 4)), ({(3, 3): pages.RED}, (9, 4)),
                             ({(9, 9): pages.RED}, (8, 4))):
            with self.assertRaises(ValueError):
                pages.check_png(red, wanted, size)
        with self.assertRaises(ValueError):
            pages.check_png(b"", {}, (8, 4))

    def test_source_without_scripts_run_is_rejected(self):
        with self.assertRaises(ValueError):
            pages.scripted_ok(pages.SCRIPTED)

    def test_heavy_page_has_the_stated_elements(self):
        count = Count()
        count.feed(pages.heavy_page()[0])
        self.assertEqual(count.elements, pages.HEAVY_ELEMENTS)

    def test_session_pages_differ(self):
        self.assertEqual(len({pages.session_page(i)[0] for i in range(pages.PAGES_IN_SESSION)}),
                         pages.PAGES_IN_SESSION)

    def test_a_failed_repetition_hides_the_number(self):
        records = [{"phase": "time", "ok": True, "wall_ms": 5}, {"phase": "time", "ok": False}]
        self.assertEqual(report.cell(records, "time", "wall_ms"), "**failed 1/2**")
        self.assertIn("**5.0**", report.cell(records[:1], "time", "wall_ms"))

    def test_order_gives_every_position_to_every_engine(self):
        orders = [run.rotated([1, 2, 3], turn) for turn in range(6)]
        for position in range(3):
            self.assertEqual({o[position] for o in orders}, {1, 2, 3})
        self.assertIn([3, 2, 1], orders)


# A minimal MCP server over stdio: it sends a notification before each answer, as servers may.
FAKE_MCP = r"""
import json, sys
url = ""
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    if m["method"] == "tools/list":
        result = {"tools": [{"name": "navigate", "inputSchema": {"properties": {"url": {}}}},
                            {"name": "eval", "inputSchema": {"properties": {"script": {}}}}]}
    elif m["method"] == "tools/call":
        a = m["params"]["arguments"]
        url = a.get("url", url)
        text = json.dumps(url) if "script" in a else "done"
        result = {"content": [{"type": "text", "text": text}], "isError": url.endswith("/bad")}
    else:
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "method": "notifications/message", "params": {}}))
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": result}), flush=True)
"""


class Protocol(unittest.TestCase):
    def test_mcp_finds_the_tools_navigates_and_reports_errors(self):
        harness.become_subreaper()
        homes = harness.Homes()
        try:
            spec = {"protocol": "mcp", "session": [sys.executable, "-I", "-c", FAKE_MCP]}
            session = drivers.open_session(spec, homes.get("m"))
            session.goto("http://127.0.0.1/a")
            self.assertEqual(session.evaluate("x"), "http://127.0.0.1/a")
            with self.assertRaises(drivers.ProtocolError):
                session.goto("http://127.0.0.1/bad")
            session.close()
            self.assertEqual(session.run.returncode, 0)
        finally:
            homes.close()


class Accounting(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        harness.become_subreaper()

    def test_memory_of_descendants_is_summed(self):
        child = subprocess.Popen(
            [sys.executable, "-I", "-c",
             "import sys\nx=bytearray(b'a')*(64<<20)\nprint(1,flush=True)\nsys.stdin.read()"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        try:
            child.stdout.readline()
            peak = meter.Peak()
            peak.sample(os.getpid())
            self.assertGreater(peak.peak_kib, 60 << 10)
        finally:
            child.stdin.close()
            child.stdout.close()
            child.wait()

    def test_separate_sampler_reports_the_same_tree(self):
        sampler = harness.Sampler(0.01, True)
        sampler.elevate = []  # The same helper process, without the privilege.
        with sampler:
            child = subprocess.Popen(
                [sys.executable, "-I", "-c",
                 "import time\nx=bytearray(b'a')*(64<<20)\nprint(1,flush=True)\ntime.sleep(2)"],
                stdout=subprocess.PIPE)
            child.stdout.readline()
            child.wait()
            child.stdout.close()
        self.assertGreater(sampler.result["peak_kib"], 60 << 10)
        self.assertEqual(sampler.result["processes"], 1, "the sampler must not count itself")
        self.assertEqual(harness.Running.helpers, set())

    def test_cpu_of_an_orphan_is_counted_and_it_does_not_survive(self):
        orphan = "import time\nt=time.process_time()\nwhile time.process_time()-t<0.3: pass\ntime.sleep(600)"
        parent = ("import subprocess,sys,time\n"
                  "subprocess.Popen([sys.executable,'-I','-c',%r])\ntime.sleep(1.5)" % orphan)
        homes = harness.Homes()
        try:
            launch = harness.Running([sys.executable, "-I", "-c", parent], homes.get("t"))
            launch.finish(60)
            # On a loaded machine the orphan may not get its 0.3 s before it is killed.
            self.assertEqual(launch.killed, 1)
            self.assertGreater(launch.cpu, 0.05)
            self.assertEqual(meter.descendants(os.getpid(), meter.process_table()), [])
        finally:
            homes.close()

    def test_a_hung_engine_is_killed(self):
        homes = harness.Homes()
        try:
            launch = harness.Running([sys.executable, "-I", "-c", "import time;time.sleep(600)"],
                                     homes.get("t"))
            started = time.monotonic()
            with self.assertRaises(TimeoutError):
                launch.finish(0.2)
            self.assertLess(time.monotonic() - started, 120)
        finally:
            homes.close()


if __name__ == "__main__":
    unittest.main()
