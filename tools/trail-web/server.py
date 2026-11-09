"""A small local viewer for trail's code map and learnings.

    python tools/trail-web/server.py [--port 8765]

then open http://127.0.0.1:8765. It serves only on this computer
(127.0.0.1), reads `.trail/cache/.graph/wiring.json` and
`.trail/learnings/*.md` afresh on every request (run `trail build` and
refresh the page to see changes), and writes nothing.
"""

import argparse
import http.server
import json
import pathlib
import socketserver

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
GRAPH = ROOT / ".trail" / "cache" / ".graph" / "wiring.json"
LEARNINGS = ROOT / ".trail" / "learnings"


def graph():
    data = json.loads(GRAPH.read_text(encoding="utf-8"))
    keep = ("id", "name", "kind", "path", "span", "signature")
    return {
        "root": ROOT.as_posix(),
        "scopes": [s["prefix"] for s in data.get("meta", {}).get("scopes", [])],
        "nodes": [{k: n.get(k) for k in keep} for n in data["nodes"]],
        "edges": [[e["source"], e["target"], e["relation"]] for e in data["edges"]],
    }


def unquote(value):
    value = value.strip()
    if len(value) > 1 and value[0] == '"' and value[-1] == '"':
        try:
            return json.loads(value)
        except ValueError:
            return value[1:-1]
    if len(value) > 1 and value[0] == "'" and value[-1] == "'":
        return value[1:-1].replace("''", "'")
    return value


def learning(path):
    text = path.read_text(encoding="utf-8")
    meta, body = {}, text
    if text.startswith("---"):
        end = text.find("\n---", 3)
        if end != -1:
            body = text[end + 4 :].lstrip("\n")
            key = None
            for line in text[3:end].splitlines():
                if line.startswith("  - ") and key:
                    meta.setdefault(key, []).append(unquote(line[4:]))
                elif ":" in line and not line.startswith(" "):
                    key, value = line.split(":", 1)
                    key = key.strip()
                    if value.strip():
                        meta[key] = unquote(value)
    return {
        "file": path.name,
        "id": meta.get("id") or path.stem,
        "title": meta.get("title") or path.stem,
        "author": meta.get("author", ""),
        "date": str(meta.get("date", "")),
        "status": meta.get("status", "active"),
        "touches": meta.get("touches", []) if isinstance(meta.get("touches"), list) else [],
        "body": body,
    }


def learnings():
    if not LEARNINGS.is_dir():
        return []
    return [learning(p) for p in sorted(LEARNINGS.glob("*.md"), reverse=True)]


class Handler(http.server.BaseHTTPRequestHandler):
    routes = {
        "/": ("text/html; charset=utf-8", lambda: (HERE / "index.html").read_bytes()),
        "/api/graph": ("application/json", lambda: json.dumps(graph()).encode()),
        "/api/learnings": ("application/json", lambda: json.dumps(learnings()).encode()),
    }

    def do_GET(self):
        # Only answer pages asked for by this computer's own address, so a
        # web page elsewhere cannot read the map through DNS tricks.
        host = (self.headers.get("Host") or "").rsplit(":", 1)[0]
        if host not in ("127.0.0.1", "localhost"):
            self.send_error(403)
            return
        route = self.routes.get(self.path.split("?", 1)[0])
        if route is None:
            self.send_error(404)
            return
        try:
            body = route[1]()
        except (OSError, ValueError) as e:
            self.send_error(500, str(e))
            return
        self.send_response(200)
        self.send_header("Content-Type", route[0])
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--port", type=int, default=8765)
    args = parser.parse_args()
    if not GRAPH.exists():
        raise SystemExit(f"No code map at {GRAPH}. Run `trail build` in {ROOT} first.")
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    with socketserver.ThreadingTCPServer(("127.0.0.1", args.port), Handler) as httpd:
        print(f"trail map: http://127.0.0.1:{args.port}  (Ctrl+C to stop)", flush=True)
        httpd.serve_forever()


if __name__ == "__main__":
    main()
