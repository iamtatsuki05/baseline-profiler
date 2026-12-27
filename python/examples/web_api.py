"""Measure JSON serialization and loopback HTTP latency on a fixed workload."""

import argparse
import json
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread
from time import perf_counter_ns

from baseline_profiler import argument, metric, profile, span

ROWS = [{"id": i, "label": f"entry {i}"} for i in range(200)]
REQUESTS = 100


class Items(BaseHTTPRequestHandler):
    @profile
    def do_GET(self):
        if self.path != "/items":
            self.send_error(404)
            return
        with span("serialize"):
            separators = (",", ":") if self.server.compact else (", ", ": ")
            body = json.dumps(ROWS, separators=separators).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        pass


def exercise(address):
    durations = []
    for _ in range(REQUESTS):
        conn = HTTPConnection(*address, timeout=5)
        try:
            start = perf_counter_ns()
            conn.request("GET", "/items")
            response = conn.getresponse()
            body = response.read()
            durations.append((perf_counter_ns() - start) / 1e6)
            if response.status != 200 or json.loads(body) != ROWS:
                raise ValueError("unexpected response")
            metric("response_bytes", len(body), unit="bytes")
            metric("request_ms", durations[-1], unit="ms")
        finally:
            conn.close()
    metric("p95_ms", sorted(durations)[94], unit="ms")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--compact", action="store_true")
    options = parser.parse_args()
    argument("compact", options.compact)
    argument("requests", REQUESTS)
    with HTTPServer(("127.0.0.1", 0), Items) as server:
        server.compact = options.compact
        thread = Thread(target=server.serve_forever, args=(0.02,))
        thread.start()
        try:
            exercise(server.server_address)
        finally:
            server.shutdown()
            thread.join()
