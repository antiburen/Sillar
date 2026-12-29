"""One-shot command lines and the two long-lived protocols (DevTools over a pipe, MCP over stdio).

An engine is described by data only; see engines.example.json.
"""
import base64
import json
import os
import select
import subprocess
import time

import harness

WIDTH, HEIGHT = 1280, 720


def expand(template, **values):
    out = []
    for word in template:
        for key, value in values.items():
            word = word.replace("{%s}" % key, str(value))
        out.append(word)
    return out


class ProtocolError(RuntimeError):
    pass


class Channel:
    """Delimited JSON messages over a pair of file descriptors."""

    def __init__(self, read_fd, write_fd, delimiter):
        self.read_fd, self.write_fd, self.delimiter = read_fd, write_fd, delimiter
        self.buffer = bytearray()

    def send(self, message):
        data = json.dumps(message).encode() + self.delimiter
        while data:
            data = data[os.write(self.write_fd, data):]

    def receive(self, deadline):
        while True:
            end = self.buffer.find(self.delimiter)
            if end >= 0:
                raw = bytes(self.buffer[:end])
                del self.buffer[:end + len(self.delimiter)]
                if not raw.strip():
                    continue
                return json.loads(raw)
            left = deadline - time.monotonic()
            if left <= 0 or not select.select([self.read_fd], [], [], left)[0]:
                raise ProtocolError("no answer in time")
            chunk = os.read(self.read_fd, 1 << 20)
            if not chunk:
                raise ProtocolError("the engine closed the channel")
            self.buffer += chunk


class DevTools:
    def __init__(self, spec, home, timeout=60):
        self.timeout = timeout
        to_engine_r, to_engine_w = os.pipe()
        from_engine_r, from_engine_w = os.pipe()

        def place():
            high_in = os.dup(to_engine_r)
            while high_in < 10:
                high_in = os.dup(high_in)
            high_out = os.dup(from_engine_w)
            while high_out < 10:
                high_out = os.dup(high_out)
            os.dup2(high_in, 3)
            os.dup2(high_out, 4)

        argv = expand(spec["session"], home=home, width=WIDTH, height=HEIGHT)
        self.run = harness.Running(argv, home, preexec_fn=place, pass_fds=(3, 4))
        os.close(to_engine_r)
        os.close(from_engine_w)
        self.fds = (to_engine_w, from_engine_r)
        self.channel = Channel(from_engine_r, to_engine_w, b"\0")
        self.next_id = 0
        self.events = []
        self.session = None
        try:
            target = self.call("Target.createTarget", {"url": "about:blank"})["targetId"]
            self.session = self.call("Target.attachToTarget",
                                     {"targetId": target, "flatten": True})["sessionId"]
            self.call("Page.enable")
            self.call("Emulation.setDeviceMetricsOverride",
                      {"width": WIDTH, "height": HEIGHT, "deviceScaleFactor": 1, "mobile": False})
        except Exception:
            self.close()
            raise

    def call(self, method, params=None):
        self.next_id += 1
        message = {"id": self.next_id, "method": method, "params": params or {}}
        if self.session:
            message["sessionId"] = self.session
        self.channel.send(message)
        deadline = time.monotonic() + self.timeout
        while True:
            answer = self.channel.receive(deadline)
            if answer.get("id") == self.next_id:
                if "error" in answer:
                    raise ProtocolError("%s: %s" % (method, answer["error"].get("message")))
                return answer.get("result", {})
            if "method" in answer:
                self.events.append(answer)

    def goto(self, url):
        self.events.clear()
        answer = self.call("Page.navigate", {"url": url})
        if answer.get("errorText"):
            raise ProtocolError(answer["errorText"])
        deadline = time.monotonic() + self.timeout
        while True:
            if any(e["method"] == "Page.loadEventFired" for e in self.events):
                return
            event = self.channel.receive(deadline)
            if "method" in event:
                self.events.append(event)

    def evaluate(self, expression):
        answer = self.call("Runtime.evaluate",
                           {"expression": expression, "returnByValue": True, "awaitPromise": True})
        if "exceptionDetails" in answer:
            raise ProtocolError("exception: %s" % answer["exceptionDetails"].get("text"))
        return answer["result"].get("value")

    def screenshot(self):
        return base64.b64decode(self.call("Page.captureScreenshot")["data"])

    def close(self):
        """Asks the engine to quit and returns the wall time of the whole launch."""
        try:
            self.session = None
            self.timeout = 10
            self.call("Browser.close")
        except (ProtocolError, OSError):
            pass
        for fd in self.fds:
            os.close(fd)
        return self.run.finish(15)


class Mcp:
    NAVIGATE = ("goto", "navigate", "browser_navigate", "open")
    EVALUATE = ("evaluate", "eval", "js", "browser_evaluate", "javascript")
    ARGUMENTS = ("expression", "script", "code", "function", "js")

    def __init__(self, spec, home, timeout=60):
        self.timeout = timeout
        argv = expand(spec["session"], home=home, width=WIDTH, height=HEIGHT)
        self.run = harness.Running(argv, home, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.channel = Channel(self.run.proc.stdout.fileno(), self.run.proc.stdin.fileno(), b"\n")
        self.next_id = 0
        try:
            self.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                        "clientInfo": {"name": "bench", "version": "1"}})
            self.channel.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
            tools = {t["name"]: t for t in self.request("tools/list", {})["tools"]}
            self.navigate_tool = self.pick(tools, self.NAVIGATE)
            self.evaluate_tool = self.pick(tools, self.EVALUATE)
            properties = tools[self.evaluate_tool].get("inputSchema", {}).get("properties", {})
            self.argument = self.pick(properties, self.ARGUMENTS)
        except Exception:
            self.close()
            raise

    @staticmethod
    def pick(available, wanted):
        for name in wanted:
            if name in available:
                return name
        raise ProtocolError("none of %s among %s" % (list(wanted), sorted(available)))

    def request(self, method, params):
        self.next_id += 1
        self.channel.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        deadline = time.monotonic() + self.timeout
        while True:
            answer = self.channel.receive(deadline)
            if answer.get("id") == self.next_id:
                if "error" in answer:
                    raise ProtocolError("%s: %s" % (method, answer["error"].get("message")))
                return answer["result"]

    def tool(self, name, arguments):
        result = self.request("tools/call", {"name": name, "arguments": arguments})
        text = "".join(c.get("text", "") for c in result.get("content", []))
        if result.get("isError"):
            raise ProtocolError("%s: %s" % (name, text[:300]))
        return text

    def goto(self, url):
        self.tool(self.navigate_tool, {"url": url})

    def evaluate(self, expression):
        text = self.tool(self.evaluate_tool, {self.argument: expression})
        try:
            return json.loads(text)
        except ValueError:
            return text

    def close(self):
        self.run.proc.stdin.close()
        try:
            return self.run.finish(15)
        finally:
            self.run.proc.stdout.close()


def open_session(spec, home, timeout=60):
    return {"devtools": DevTools, "mcp": Mcp}[spec["protocol"]](spec, home, timeout)
