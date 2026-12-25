#!/usr/bin/env python3
"""Fake Codex app-server: replays recorded JSON-RPC messages."""
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIX = HERE.parent / "fixtures"
MODE = os.environ.get("FJODR_FAKE_MODE", "read")


def rewrite(obj):
    text = json.dumps(obj).replace("/tmp/agent-work", os.getcwd())
    return json.loads(text)


def emit(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()


def load():
    rows = []
    for line in (FIX / "codex_read.jsonl").read_text().splitlines():
        if line.strip():
            rows.append(rewrite(json.loads(line)))
    return rows


def log_model(text):
    log = Path(os.getcwd()) / "model.log"
    with log.open("a") as fh:
        fh.write(text + "\n")


def quota_turn(msg, info):
    emit({"id": msg.get("id"), "result": {"turn": {"id": "turn-1"}}})
    emit(
        {
            "method": "turn/completed",
            "params": {
                "turn": {
                    "id": "turn-1",
                    "status": "failed",
                    "error": {
                        "message": "limit",
                        "codexErrorInfo": info,
                        "resetsAt": 1999999999,
                    },
                }
            },
        }
    )


def main():
    rows = load()
    pending_approval = None
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        msg = json.loads(raw)
        method = msg.get("method")
        if method == "initialize":
            emit(rows[0] | {"id": msg.get("id")})
        elif method == "initialized":
            continue
        elif method in ("thread/start", "thread/resume"):
            model = (msg.get("params") or {}).get("model")
            log_model(f"{method} {model}")
            if model in ("no-such-model", "missing"):
                emit(
                    {
                        "id": msg.get("id"),
                        "error": {
                            "message": "model not found",
                            "codexErrorInfo": "modelNotFound",
                        },
                    }
                )
                continue
            reply = dict(rows[1])
            reply["id"] = msg.get("id")
            emit(reply)
        elif method == "model/list":
            emit(
                {
                    "id": msg.get("id"),
                    "result": {
                        "data": [
                            {"id": "a", "model": "other", "isDefault": False},
                            {"id": "b", "model": "the-default", "isDefault": True},
                        ]
                    },
                }
            )
        elif method == "turn/start":
            params = msg.get("params") or {}
            log_model(
                f"turn {params.get('model')} {params.get('effort')}"
            )
            prompt = params["input"][0]["text"]
            if params.get("model") in ("no-such-model", "missing"):
                emit(
                    {
                        "id": msg.get("id"),
                        "error": {
                            "message": "model not found",
                            "codexErrorInfo": "modelNotFound",
                        },
                    }
                )
                continue
            if prompt.startswith("STEP_THEN_MISSING"):
                emit({"id": msg.get("id"), "result": {"turn": {"id": "turn-1"}}})
                for row in rows[3:]:
                    emit(row)
                    if row.get("method") == "item/commandExecution/requestApproval":
                        break
                emit(
                    {
                        "method": "turn/completed",
                        "params": {
                            "turn": {
                                "id": "turn-1",
                                "status": "failed",
                                "error": {"message": "gone", "codexErrorInfo": "modelNotFound"},
                            }
                        },
                    }
                )
                continue
            if prompt.startswith("QUOTA"):
                quota_turn(msg, "usageLimitExceeded")
                continue
            if prompt.startswith("MARKER_ONLY"):
                emit({"id": msg.get("id"), "result": {"turn": {"id": "turn-1"}}})
                text = (
                    "pong-standard"
                    if params.get("model") not in (None, "gpt-6-luna")
                    else "FJODR_NEED_STANDARD"
                )
                emit({"method": "item/agentMessage/delta", "params": {"delta": text}})
                emit(
                    {
                        "method": "turn/completed",
                        "params": {"turn": {"id": "turn-1", "status": "completed"}},
                    }
                )
                continue
            emit({"id": msg.get("id"), "result": {"turn": {"id": "turn-1"}}})
            if MODE == "write":
                item = {
                    "type": "fileChange",
                    "id": "exec-1",
                    "changes": [
                        {
                            "path": os.path.join(os.getcwd(), "x"),
                            "kind": {"type": "add"},
                            "diff": "hi\n",
                        }
                    ],
                    "status": "inProgress",
                }
                emit({"method": "item/started", "params": {"item": item}})
                pending_approval = 0
                emit(
                    {
                        "method": "item/fileChange/requestApproval",
                        "id": 0,
                        "params": {
                            "threadId": "t",
                            "turnId": "turn-1",
                            "itemId": "exec-1",
                            "startedAtMs": 1,
                        },
                    }
                )
                prompt = msg["params"]["input"][0]["text"]
                if prompt == "change":
                    item["changes"][0]["diff"] = "different"
                    emit({"method":"item/fileChange/patchUpdated",
                          "params":{"itemId":item["id"], "changes":item["changes"]}})
                elif prompt == "withdraw":
                    emit({"method":"serverRequest/resolved", "params":{"requestId":0}})
            else:
                for row in rows[3:]:
                    if row.get("method") == "item/commandExecution/requestApproval":
                        pending_approval = row.get("id")
                        emit(row)
                        break
                    emit(row)
        elif method == "turn/interrupt":
            emit({"id": msg.get("id"), "result": {}})
            emit(
                {
                    "method": "turn/completed",
                    "params": {"turn": {"id": "turn-1", "status": "interrupted"}},
                }
            )
        elif "result" in msg and pending_approval is not None:
            decision = (msg.get("result") or {}).get("decision")
            allow = decision == "accept"
            if MODE == "write" and allow:
                Path(os.getcwd(), "x").write_text("hi\n")
                emit(
                    {
                        "method": "item/agentMessage/delta",
                        "params": {"delta": "created"},
                    }
                )
            elif MODE != "write" and allow:
                for row in rows:
                    if row.get("method") in (
                        "item/agentMessage/delta",
                        "turn/completed",
                    ):
                        emit(row)
            else:
                emit(
                    {
                        "method": "item/agentMessage/delta",
                        "params": {"delta": "denied"},
                    }
                )
                emit(
                    {
                        "method": "turn/completed",
                        "params": {"turn": {"id": "turn-1", "status": "completed"}},
                    }
                )
            pending_approval = None


if __name__ == "__main__":
    main()
