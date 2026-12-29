"""The only server of the benchmark: 127.0.0.1, everything preloaded, nothing cached."""
import http.server
import threading

import features
import pages


def build_routes():
    routes = {}

    def add(path, mime, body):
        routes[path] = (mime, body.encode() if isinstance(body, str) else body)

    html = "text/html; charset=utf-8"
    add("/small", html, pages.SMALL)
    add("/scripted", html, pages.SCRIPTED)
    add("/heavy", html, pages.heavy_page()[0])
    for i in range(pages.PAGES_IN_SESSION):
        add("/session/%d" % i, html, pages.session_page(i)[0])
        for k in range(3):
            add("/img/%d-%d.png" % (i, k), "image/png",
                pages.png(64, 48, ((i * 7) % 256, (k * 90) % 256, (i * 13) % 256)))
    for i in range(len(pages.JS_CASES)):
        add("/js/%d" % i, html, pages.js_page(i))
    for key, _, body in features.FEATURES:
        add("/feature/" + key, html, body)
    add("/worker.js", "text/javascript", features.WORKER)
    add("/tone.wav", "audio/wav", pages.tone_wav())
    add("/doc.pdf", "application/pdf", pages.small_pdf())
    add("/favicon.ico", "image/png", pages.png(16, 16, pages.GREY))
    return routes


class Server:
    def __init__(self):
        routes = self.routes = build_routes()

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            disable_nagle_algorithm = True

            def do_GET(self):
                found = routes.get(self.path.split("?")[0])
                mime, body = found or ("text/plain", b"not found")
                self.send_response(200 if found else 404)
                self.send_header("Content-Type", mime)
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Cache-Control", "no-store")
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        class Quiet(http.server.ThreadingHTTPServer):
            daemon_threads = True

            def handle_error(self, request, client_address):
                pass  # An engine that exits drops its connections.

        self.httpd = Quiet(("127.0.0.1", 0), Handler)
        self.base = "http://127.0.0.1:%d" % self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.httpd.shutdown()
        self.httpd.server_close()
