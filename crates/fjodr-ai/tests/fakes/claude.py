#!/usr/bin/env python3
"""Fake Claude CLI: replays recorded stream-json messages."""
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIX = HERE.parent / "fixtures"
MODE = os.environ.get("FJODR_FAKE_MODE", "plain")


def rewrite(line: str) -> str:
    return line.replace("/tmp/agent-work", os.getcwd())


def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def load(name):
    rows = []
    for line in (FIX / name).read_text().splitlines():
        if line.strip():
            rows.append(json.loads(rewrite(line)))
    return rows


def main():
    fixture = "claude_write.jsonl" if MODE == "write" else "claude_plain.jsonl"
    rows = load(fixture)
    # init first, as a started process would
    for row in rows:
        if row.get("type") == "system" and row.get("subtype") == "init":
            emit(row)
            break
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        msg = json.loads(raw)
        if msg.get("type") == "control_response":
            # continue the write turn after the decision
            allow = (
                ((msg.get("response") or {}).get("response") or {}).get("behavior")
                == "allow"
            )
            if allow:
                target = Path(os.getcwd()) / "x"
                target.write_text("hi")
                emit(
                    {
                        "type": "stream_event",
                        "event": {
                            "type": "content_block_delta",
                            "delta": {"type": "text_delta", "text": "created"},
                        },
                    }
                )
                emit(
                    {
                        "type": "result",
                        "subtype": "success",
                        "is_error": False,
                        "result": "created",
                    }
                )
            else:
                for row in rows:
                    if row.get("type") in ("stream_event", "assistant", "result"):
                        emit(row)
            continue
        if msg.get("type") == "control_request":
            continue
        if msg.get("type") != "user":
            continue
        for row in rows:
            if row.get("type") == "system":
                continue
            emit(row)
            if row.get("type") == "control_request":
                if msg["message"]["content"] == "withdraw":
                    emit({"type":"control_cancel_request","request_id":row["request_id"]})
                break
            if row.get("type") == "result":
                break


if __name__ == "__main__":
    main()
