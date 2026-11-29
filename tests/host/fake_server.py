#!/usr/bin/env python3
"""A stand-in for turts_server in the launcher tests. It reads the same server.ron lines that the
launcher writes, answers /advertisement.json, listens on the WebSocket port, and records its
command line. It writes no session file: a test writes that file to say who is connected."""
import json
import os
import re
import socket
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

config = open(sys.argv[1]).read()
http = re.search(r'http_listen: "([^"]+)"', config).group(1)
ws = re.search(r'ws_listen: "([^"]+)"', config).group(1)
marker = os.path.join(os.path.dirname(os.getcwd()), "fail_once")
if os.path.exists(marker):
    os.remove(marker)
    print("turts_server: cannot bind the HTTP listener on " + http)
    sys.exit(1)
with open("record.json", "w") as handle:
    json.dump({"argv": sys.argv[1:], "config": config, "cwd": os.getcwd(),
               "env": sorted(os.environ)}, handle)


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps({"lockfile_hash": "fake"}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


host, port = http.rsplit(":", 1)
listener = socket.socket()
listener.bind(tuple([ws.rsplit(":", 1)[0], int(ws.rsplit(":", 1)[1])]))
listener.listen()
ThreadingHTTPServer((host, int(port)), Handler).serve_forever()
