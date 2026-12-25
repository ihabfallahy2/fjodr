#!/usr/bin/env python3
"""Fake Claude CLI: replays recorded stream-json messages."""
import json
import os
import sys
import time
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


def log_model(text):
    log = Path(os.getcwd()) / "model.log"
    with log.open("a") as fh:
        fh.write(text + "\n")


def current_model():
    log = Path(os.getcwd()) / "model.log"
    if not log.exists():
        return ""
    last = ""
    for line in log.read_text().splitlines():
        if line.startswith("start ") or line.startswith("set "):
            last = line.split(" ", 1)[1]
    return last


def route_reply(prompt):
    """Special prompts used by routing tests. Returns True if handled."""
    log_model("prompt " + prompt.split("\n", 1)[0])
    model = current_model()
    if prompt.startswith("MARKER_") and model not in ("", "haiku"):
        emit(
            {
                "type": "stream_event",
                "event": {
                    "type": "content_block_delta",
                    "delta": {"type": "text_delta", "text": "pong-standard"},
                },
            }
        )
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "pong-standard"})
        return True
    if prompt.startswith("MARKER_ONLY"):
        emit(
            {
                "type": "stream_event",
                "event": {
                    "type": "content_block_delta",
                    "delta": {"type": "text_delta", "text": "FJODR_NEED_STANDARD"},
                },
            }
        )
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "FJODR_NEED_STANDARD"})
        return True
    if prompt.startswith("MARKER_SPLIT"):
        for part in ("FJODR_NEED_", "STANDARD"):
            emit(
                {
                    "type": "stream_event",
                    "event": {
                        "type": "content_block_delta",
                        "delta": {"type": "text_delta", "text": part},
                    },
                }
            )
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "FJODR_NEED_STANDARD"})
        return True
    if prompt.startswith("MARKER_MID"):
        emit(
            {
                "type": "stream_event",
                "event": {
                    "type": "content_block_delta",
                    "delta": {"type": "text_delta", "text": "hello FJODR_NEED_STANDARD there"},
                },
            }
        )
        emit({"type": "result", "subtype": "success", "is_error": False, "result": "ok"})
        return True
    if prompt.startswith("UNTIL_STOPPED"):
        return "stop"
    if prompt.startswith("TEXT_QUOTA"):
        emit({"type": "result", "subtype": "error", "is_error": True, "result": "rate limit exceeded"})
        return True
    if prompt.startswith("QUOTA_LATER"):
        time.sleep(0.6)
    if prompt.startswith("QUOTA"):
        emit(
            {
                "type": "rate_limit_event",
                "rate_limit_info": {
                    "status": "rejected",
                    "resetsAt": 1999999999,
                    "utilization": 1,
                },
            }
        )
        emit(
            {
                "type": "result",
                "subtype": "error",
                "is_error": True,
                "result": "rate limit exceeded",
            }
        )
        return True
    if prompt.startswith("STEP_THEN_QUOTA"):
        emit(
            {
                "type": "control_request",
                "request_id": "tool-1",
                "request": {
                    "subtype": "can_use_tool",
                    "tool_name": "Read",
                    "input": {"file_path": os.path.join(os.getcwd(), "note.txt")},
                },
            }
        )
        return "quota"
    if prompt.startswith("STEP_THEN_MARKER"):
        emit(
            {
                "type": "control_request",
                "request_id": "tool-1",
                "request": {
                    "subtype": "can_use_tool",
                    "tool_name": "Read",
                    "input": {"file_path": os.path.join(os.getcwd(), "note.txt")},
                },
            }
        )
        return "wait"
    return False


def main():
    fixture = "claude_write.jsonl" if MODE == "write" else "claude_plain.jsonl"
    rows = load(fixture)
    log_model("boot")
    if "--model" in sys.argv:
        log_model("start " + sys.argv[sys.argv.index("--model") + 1])
    # init first, as a started process would
    for row in rows:
        if row.get("type") == "system" and row.get("subtype") == "init":
            emit(row)
            break
    pending_marker_after_step = False
    pending_quota_after_step = False
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        msg = json.loads(raw)
        if msg.get("type") == "control_response":
            if pending_quota_after_step:
                pending_quota_after_step = False
                emit(
                    {
                        "type": "rate_limit_event",
                        "rate_limit_info": {
                            "status": "rejected",
                            "resetsAt": 1999999999,
                            "utilization": 1,
                        },
                    }
                )
                emit(
                    {
                        "type": "result",
                        "subtype": "error",
                        "is_error": True,
                        "result": "rate limit exceeded",
                    }
                )
                continue
            if pending_marker_after_step:
                pending_marker_after_step = False
                emit(
                    {
                        "type": "stream_event",
                        "event": {
                            "type": "content_block_delta",
                            "delta": {"type": "text_delta", "text": "FJODR_NEED_STANDARD"},
                        },
                    }
                )
                emit(
                    {
                        "type": "result",
                        "subtype": "success",
                        "is_error": False,
                        "result": "FJODR_NEED_STANDARD",
                    }
                )
                continue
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
            req = msg.get("request") or {}
            if req.get("subtype") == "interrupt":
                log_model("interrupt")
                # The end of the stopped turn comes late, and as a limit.
                time.sleep(0.4)
                route_reply("QUOTA")
            if req.get("subtype") == "set_model":
                model = req.get("model") or ""
                log = Path(os.getcwd()) / "model.log"
                with log.open("a") as fh:
                    fh.write(f"set {model}\n")
                if model in ("no-such-model", "missing"):
                    emit(
                        {
                            "type": "control_response",
                            "response": {
                                "subtype": "error",
                                "request_id": msg.get("request_id"),
                                "error": "model does not exist",
                            },
                        }
                    )
                else:
                    emit(
                        {
                            "type": "control_response",
                            "response": {
                                "subtype": "success",
                                "request_id": msg.get("request_id"),
                                "response": {"model": f"claude-{model}"},
                            },
                        }
                    )
            continue
        if msg.get("type") != "user":
            continue
        prompt = ((msg.get("message") or {}).get("content")) or ""
        handled = route_reply(prompt)
        if handled == "wait":
            pending_marker_after_step = True
            continue
        if handled == "stop":
            continue
        if handled == "quota":
            pending_quota_after_step = True
            continue
        if handled:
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
