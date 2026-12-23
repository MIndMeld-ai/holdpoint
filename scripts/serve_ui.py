#!/usr/bin/env python3
"""Tiny static server for the HoldPoint UI with cache disabled (dev only)."""
import functools
import http.server
import socketserver
import sys

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 1421
DIRECTORY = sys.argv[2] if len(sys.argv) > 2 else "ui"


class NoCacheHandler(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-store, no-cache, must-revalidate, max-age=0")
        self.send_header("Pragma", "no-cache")
        self.send_header("Expires", "0")
        super().end_headers()


if __name__ == "__main__":
    socketserver.TCPServer.allow_reuse_address = True
    handler = functools.partial(NoCacheHandler, directory=DIRECTORY)
    with socketserver.TCPServer(("", PORT), handler) as httpd:
        print(f"HoldPoint UI: http://localhost:{PORT} (dir: {DIRECTORY})")
        httpd.serve_forever()
