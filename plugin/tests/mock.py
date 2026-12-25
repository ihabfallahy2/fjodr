#!/usr/bin/env python3
"""Standard-library mock fjodr service over a Unix domain socket."""

import json
import os
import signal
import socket
import sys
import threading
import time

NOW_TS = int(time.time())

INVENTED_ITEMS = [
    {
        "id": "1.1",
        "kind": "file",
        "title": "quarterly-notes.md",
        "subtitle": "~/Documents/Planning/2026/Q4",
        "matches": [[0, 9]],
        "actions": ["open", "reveal", "copy-path", "copy-file", "terminal"],
        "size": 4820,
        "modified": NOW_TS - 3600,
    },
    {
        "id": "1.2",
        "kind": "folder",
        "title": "meadow-sprites",
        "subtitle": "~/Projects/games/meadow-sprites/assets/tiles",
        "matches": [[0, 6]],
        "actions": ["open", "reveal", "copy-path", "terminal"],
        "modified": NOW_TS - 86400,
    },
    {
        "id": "1.3",
        "kind": "file",
        "title": "harbor-sketch.png",
        "subtitle": "~/Pictures/Drawings",
        "matches": [[7, 6]],
        "actions": ["open", "reveal", "copy-path", "copy-file"],
        "size": 184320,
        "modified": NOW_TS - 3 * 86400,
        "drive": "Archive",
    },
    {
        "id": "1.4",
        "kind": "app",
        "title": "Text Editor",
        "subtitle": "Edit plain text and code files",
        "icon": "accessories-text-editor",
        "matches": [[0, 4]],
        "actions": ["open"],
    },
    {
        "id": "1.5",
        "kind": "file",
        "title": "budget-2026.csv",
        "subtitle": "~/Documents/Finance/Annual/Sheets",
        "matches": [[0, 6]],
        "actions": ["open", "reveal", "copy-path", "copy-file"],
        "modified": NOW_TS - 14 * 86400,
        "drive": "Backup",
    },
    {
        "id": "1.6",
        "kind": "file",
        "title": "atlas-builder.rs",
        "subtitle": "~/Projects/games/meadow-sprites/src",
        "matches": [[0, 5]],
        "actions": ["open", "reveal", "copy-path", "terminal"],
        "modified": NOW_TS - 2 * 86400,
    },
    {
        "id": "1.7",
        "kind": "file",
        "title": "field-recording.ogg",
        "subtitle": "~/Music/Samples/Nature",
        "matches": [[0, 5]],
        "actions": ["open", "reveal", "copy-path"],
        "modified": NOW_TS - 30 * 86400,
        "drive": "Studio",
    },
    {
        "id": "err",
        "kind": "file",
        "title": "locked-draft.txt",
        "subtitle": "~/Documents/Archive",
        "matches": [[0, 6]],
        "actions": ["open", "reveal", "copy-path"],
        "modified": NOW_TS - 5 * 86400,
    },
]

HOSTILE_ITEMS = [
    {
        "id": "h.1",
        "kind": "file",
        "title": '<img src="https://example.invalid/tracker">invoice\u202egpj.pdf',
        "subtitle": "~/Downloads/<script>alert(1)</script>/very/deep/nested/invented/folder/path/that/should/elide",
        "matches": [[0, 5], [40, 7]],
        "actions": ["open", "reveal", "copy-path"],
        "modified": 1766000000,
    },
    {
        "id": "h.2",
        "kind": "file",
        "title": ("very-long-invented-filename-" * 14) + ".txt",
        "subtitle": "~/Documents/LongNames",
        "matches": [[0, 9]],
        "actions": ["open"],
        "modified": 1765900000,
        "drive": "ExternalDisk",
    },
]


def send_event(conn, lock, obj):
    line = json.dumps(obj, ensure_ascii=False) + "\n"
    with lock:
        conn.sendall(line.encode("utf-8"))


def handle_client(conn):
    lock = threading.Lock()
    current_agent = "claude"
    buf = b""
    try:
        while True:
            chunk = conn.recv(4096)
            if not chunk:
                break
            buf += chunk
            while b"\n" in buf:
                raw_line, buf = buf.split(b"\n", 1)
                line = raw_line.decode("utf-8", errors="replace").strip()
                if not line:
                    continue
                try:
                    req = json.loads(line)
                except json.JSONDecodeError:
                    send_event(conn, lock, {"ev": "error", "message": "Invalid JSON"})
                    continue

                op = req.get("op")
                if op == "hello":
                    send_event(
                        conn,
                        lock,
                        {
                            "ev": "hello",
                            "v": 1,
                            "version": "0.1.0-mock",
                            "agents": ["claude", "codex"],
                            "agent": current_agent,
                        },
                    )
                elif op == "query":
                    qid = req.get("id", 0)
                    q = str(req.get("q", ""))
                    ql = q.lower().strip()
                    indexing = ql == "indexing"
                    if ql in ("empty", "zzzz", "nomatch"):
                        items = []
                    elif ql == "hostile":
                        items = HOSTILE_ITEMS
                    elif ql == "longlist":
                        items = INVENTED_ITEMS
                    elif ql == "":
                        items = INVENTED_ITEMS[:4]
                    else:
                        items = [
                            it
                            for it in INVENTED_ITEMS
                            if ql in it["title"].lower() or ql in it["subtitle"].lower()
                        ]
                        if not items and ql == "indexing":
                            items = INVENTED_ITEMS[:2]
                    send_event(
                        conn,
                        lock,
                        {
                            "ev": "results",
                            "id": qid,
                            "items": items[: req.get("limit", 12)],
                            "micros": 320,
                            "indexing": indexing,
                        },
                    )
                elif op == "act":
                    aid = req.get("id", 0)
                    item = req.get("item", "")
                    if item == "err":
                        send_event(
                            conn,
                            lock,
                            {
                                "ev": "acted",
                                "id": aid,
                                "ok": False,
                                "error": "Cannot open locked-draft.txt (mock error)",
                            },
                        )
                    else:
                        send_event(conn, lock, {"ev": "acted", "id": aid, "ok": True})
                elif op == "status":
                    send_event(
                        conn,
                        lock,
                        {
                            "ev": "status",
                            "drives": [
                                {
                                    "root": "/home/demo",
                                    "label": "Home",
                                    "external": False,
                                    "state": "ready",
                                    "files": 1240,
                                    "scanned": 1766500000,
                                }
                            ],
                            "memory": 18 * 1024 * 1024,
                        },
                    )
                elif op == "ai.open":
                    if req.get("agent") in ("claude", "codex"):
                        current_agent = req["agent"]
                    send_event(
                        conn,
                        lock,
                        {"ev": "ai.state", "state": "ready", "agent": current_agent},
                    )
                elif op == "ai.send":
                    text = str(req.get("text", ""))
                    send_event(
                        conn,
                        lock,
                        {"ev": "ai.state", "state": "working", "agent": current_agent},
                    )
                    send_event(
                        conn,
                        lock,
                        {
                            "ev": "ai.step",
                            "id": "s1",
                            "kind": "search",
                            "detail": "rg -n 'meadow' ~/Projects/games/meadow-sprites",
                            "status": "running",
                        },
                    )
                    time.sleep(0.05)
                    send_event(
                        conn,
                        lock,
                        {
                            "ev": "ai.step",
                            "id": "s1",
                            "kind": "search",
                            "detail": "rg -n 'meadow' ~/Projects/games/meadow-sprites",
                            "status": "done",
                        },
                    )
                    if "confirm" in text.lower() or "danger" in text.lower():
                        long_detail = "\n".join(
                            [
                                f"rm -rf ~/Projects/games/meadow-sprites/build/chunk_{i:02d}"
                                for i in range(1, 28)
                            ]
                        )
                        send_event(
                            conn,
                            lock,
                            {"ev": "ai.state", "state": "waiting", "agent": current_agent},
                        )
                        send_event(
                            conn,
                            lock,
                            {
                                "ev": "ai.confirm",
                                "request": "req-1",
                                "kind": "command",
                                "detail": long_detail,
                                "reason": "Remove stale build chunks before regenerating sprite atlas.",
                                "danger": True,
                            },
                        )
                    elif "stream20k" in text.lower():
                        # Send a 200-entry snapshot followed by a 20 KB streamed answer
                        entries = []
                        for i in range(100):
                            entries.append({"type": "user", "text": f"Question {i + 1}"})
                            entries.append({"type": "assistant", "text": f"Answer {i + 1} summary."})
                        send_event(
                            conn,
                            lock,
                            {
                                "ev": "ai.snapshot",
                                "agent": current_agent,
                                "state": "working",
                                "entries": entries,
                                "pending": [],
                            },
                        )
                        chunk = "Streamed line of invented notes for throughput testing.\n"
                        for _ in range(380):
                            send_event(conn, lock, {"ev": "ai.text", "delta": chunk})
                        send_event(conn, lock, {"ev": "ai.done", "stopped": False})
                    else:
                        chunks = [
                            "Found **3 matching files** in `meadow-sprites`:\n\n",
                            "- `assets/tiles/grass.png`\n- `src/atlas.rs`\n\n",
                            "See [docs](https://example.com/docs) ",
                            "![tracker](https://example.invalid/pixel.png) ",
                            "<script>alert(1)</script>",
                        ]
                        for ch in chunks:
                            send_event(conn, lock, {"ev": "ai.text", "delta": ch})
                            time.sleep(0.02)
                        send_event(conn, lock, {"ev": "ai.done", "stopped": False})
                elif op == "ai.decide":
                    req_id = str(req.get("request", ""))
                    allow = bool(req.get("allow", False))
                    send_event(
                        conn,
                        lock,
                        {"ev": "ai.resolved", "request": req_id, "allow": allow},
                    )
                    msg = "Action approved and completed." if allow else "Action was denied."
                    send_event(conn, lock, {"ev": "ai.text", "delta": msg})
                    send_event(conn, lock, {"ev": "ai.done", "stopped": False})
                elif op == "ai.stop":
                    send_event(conn, lock, {"ev": "ai.done", "stopped": True})
                elif op == "ai.new":
                    send_event(
                        conn,
                        lock,
                        {"ev": "ai.state", "state": "ready", "agent": current_agent},
                    )
    except OSError:
        pass
    finally:
        conn.close()


def main():
    if len(sys.argv) < 2:
        print("Usage: mock.py <socket_path>", file=sys.stderr)
        sys.exit(2)

    sock_path = sys.argv[1]
    if os.path.exists(sock_path):
        os.unlink(sock_path)

    srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    srv.bind(sock_path)
    os.chmod(sock_path, 0o600)
    srv.listen(8)

    running = True

    def stop_handler(_sig, _frame):
        nonlocal running
        running = False
        srv.close()

    signal.signal(signal.SIGINT, stop_handler)
    signal.signal(signal.SIGTERM, stop_handler)

    while running:
        try:
            conn, _ = srv.accept()
        except OSError:
            break
        t = threading.Thread(target=handle_client, args=(conn,), daemon=True)
        t.start()

    if os.path.exists(sock_path):
        os.unlink(sock_path)


if __name__ == "__main__":
    main()
