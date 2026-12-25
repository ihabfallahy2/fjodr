const assert = require("assert");
const fs = require("fs");
const path = require("path");
const vm = require("vm");

// Load QML `.pragma library` JS file in a sandbox, stripping the QML pragma line.
function loadQmlJs(filePath) {
  const src = fs.readFileSync(filePath, "utf8").replace(/^\s*\.pragma\s+library\s*\n/, "");
  const mod = { exports: {} };
  const fn = vm.runInThisContext("(function(module, exports) {\n" + src + "\n})", { filename: filePath });
  fn(mod, mod.exports);
  return mod.exports;
}

const L = loadQmlJs(path.join(__dirname, "..", "FjodrLogic.js"));

// 1. sanitizePlainText: strips NUL & bidi overrides, bounds length
assert.strictEqual(L.sanitizePlainText("hello\u0000\u202Egpj.exe", 50), "hellogpj.exe");
assert.strictEqual(L.sanitizePlainText("abcdef", 3), "abc");
assert.strictEqual(L.sanitizePlainText(null, 10), "");
assert.strictEqual(L.sanitizePlainText({ bad: 1 }, 10), "");

// 2. parseServerEvent: hello, results, ai.confirm, hostile/invalid
{
  const ev = L.parseServerEvent(JSON.stringify({
    ev: "hello",
    v: 1,
    version: "0.1.0",
    agents: ["claude", "evil_agent", "codex"],
    agent: "claude"
  }));
  assert.deepStrictEqual(ev, {
    ev: "hello",
    v: 1,
    version: "0.1.0",
    agents: ["claude", "codex"],
    agent: "claude",
    integrations: []
  });
}

{
  const ev = L.parseServerEvent(JSON.stringify({
    ev: "results",
    id: 7,
    micros: 420,
    indexing: true,
    items: [
      {
        id: "1.2",
        kind: "file",
        title: "<b>evil</b>\u202E.txt",
        subtitle: "~/docs",
        matches: [[0, 3], [2, 5], [100, 5]],
        actions: ["open", "reveal", "rm-rf"],
        modified: 1700000000,
        drive: "Backup"
      }
    ]
  }));
  assert.strictEqual(ev.ev, "results");
  assert.strictEqual(ev.id, 7);
  assert.strictEqual(ev.indexing, true);
  assert.strictEqual(ev.items.length, 1);
  assert.strictEqual(ev.items[0].title, "<b>evil</b>.txt");
  assert.deepStrictEqual(ev.items[0].actions, ["open", "reveal"]);
}

assert.strictEqual(L.parseServerEvent("not json"), null);
assert.strictEqual(L.parseServerEvent(JSON.stringify({ ev: "unknown" })), null);

// 3. splitMatchRuns & formatHighlightedTitle
{
  const runs = L.splitMatchRuns("readme.md", [[0, 4], [2, 4]]);
  assert.deepStrictEqual(runs, [
    { text: "readme", matched: true },
    { text: ".md", matched: false }
  ]);

  const html = L.formatHighlightedTitle("<script>x</script>", [[1, 6]], "#7aa2f7");
  assert(!html.includes("<script>"));
  assert(html.includes("&lt;<b><font color=\"#7aa2f7\">script</font></b>&gt;x&lt;/script&gt;"));
}

// 4. sanitizeMarkdown: no tag or image survives, wherever it hides; safe links and code stay
{
  const out = L.sanitizeMarkdown([
    "Hello ![tracker](https://evil.invalid/px.png) world",
    "<script>alert(1)</script>",
    "[ok](https://example.com) and [bad](javascript:alert)",
    "<https://example.org/docs>",
    "`a < b`"
  ].join("\n"));
  assert(out.includes("[ok](https://example.com)"));
  assert(!out.includes("javascript:"));
  assert(out.includes("[https://example.org/docs](https://example.org/docs)"));
  assert(out.includes("`a < b`"));

  for (const hostile of [
    "![a](https://evil.invalid/x)", "![a][r]\n\n[r]: https://evil.invalid/x", "![r]\n\n[r]: https://evil.invalid/x",
    "![a[b]](https://evil.invalid/x)", "\\`<img src=\"https://evil.invalid/x\">\\`", "\\`![a](https://evil.invalid/x)\\`",
    "`<img\nsrc=https://evil.invalid/x>`", "<IMG SRC=https://evil.invalid/x", "```\n<img src=x>", "[<img src=x>](https://example.com)",
    "\u0001<img src=x>\u0002", "<\u200bimg src=x>", "!\u200b[a](https://evil.invalid/x)"
  ]) {
    for (const color of [undefined, "#7aa2f7", "red\"><img src=x>"]) {
      const safe = L.sanitizeMarkdown(hostile, color).replace(/<font color="#7aa2f7">|<\/font>/g, "");
      assert(!/<[a-z\/!?]/i.test(safe) && !/!\[/.test(safe), JSON.stringify([hostile, color, safe]));
    }
  }
  assert.strictEqual(L.sanitizeMarkdown("[ok](https://example.com)", "#7aa2f7"),
    "[<font color=\"#7aa2f7\">ok</font>](https://example.com)");
}

// 5. glyphForItem & nextBackoffMs
assert.strictEqual(L.glyphForItem("folder", "docs"), "\u{F024B}");
assert.strictEqual(L.glyphForItem("app", "Firefox"), "\u{F003B}");
assert.strictEqual(L.glyphForItem("file", "main.rs"), "\u{F0174}");
assert.strictEqual(L.glyphForItem("file", "photo.png"), "\u{F021F}");
assert.strictEqual(L.glyphForItem("file", "unknown.xyz"), "\u{F0214}");

assert.strictEqual(L.nextBackoffMs(0), 300);
assert.strictEqual(L.nextBackoffMs(1), 600);
assert.strictEqual(L.nextBackoffMs(10), 10000);

// 6. escapeControlCharsVisibly & validateConfirm (ai.confirm + ai.snapshot.pending)
assert.strictEqual(
  L.escapeControlCharsVisibly("line1\n\tline2\u0000\u202E\u200B\x1b"),
  "line1\n\tline2\\u{0000}\\u{202E}\\u{200B}\\u{001B}"
);

{
  const okConfirm = L.parseServerEvent(JSON.stringify({
    ev: "ai.confirm",
    request: "r1",
    kind: "command",
    detail: "rm \u202Efile\n\techo ok",
    reason: "Clean\u200B up",
    danger: true
  }));
  assert.strictEqual(okConfirm.detailUnshowable, false);
  assert.strictEqual(okConfirm.detail, "rm \\u{202E}file\n\techo ok");
  assert.strictEqual(okConfirm.reason, "Clean\\u{200B} up");
  assert.strictEqual(okConfirm.reasonTruncated, false);

  const tooLong = L.parseServerEvent(JSON.stringify({
    ev: "ai.confirm",
    request: "r2",
    kind: "command",
    detail: "a".repeat(L.MAX_DETAIL_LEN + 1),
    reason: "x".repeat(L.MAX_REASON_LEN + 10),
    danger: false
  }));
  assert.strictEqual(tooLong.detailUnshowable, true);
  assert.strictEqual(tooLong.detail, "");
  assert.strictEqual(tooLong.reasonTruncated, true);
  assert.strictEqual(tooLong.reason.length, L.MAX_REASON_LEN);

  const badTypeSnap = L.parseServerEvent(JSON.stringify({
    ev: "ai.snapshot",
    agent: "claude",
    state: "waiting",
    entries: [],
    pending: [{ request: "r3", kind: "edit", detail: 12345, danger: false }]
  }));
  assert.strictEqual(badTypeSnap.pending[0].detailUnshowable, true);
  assert.strictEqual(badTypeSnap.pending[0].detail, "");
}

// 7. relativeDateInfo
{
  const base = new Date(2026, 11, 25, 14, 0, 0).getTime(); // Dec 25, 2026 14:00
  const sec = (d) => Math.floor((base - d * 86400 * 1000) / 1000);
  assert.deepStrictEqual(L.relativeDateInfo(sec(0), base), { kind: "today", days: 0 });
  assert.deepStrictEqual(L.relativeDateInfo(sec(1), base), { kind: "yesterday", days: 1 });
  assert.deepStrictEqual(L.relativeDateInfo(sec(3), base), { kind: "days", days: 3 });
  assert.deepStrictEqual(L.relativeDateInfo(sec(10), base), { kind: "absolute", days: 10 });
}

// 8. conversationIsOld
{
  const min = 60 * 1000;
  assert.strictEqual(L.conversationIsOld(4, false, 0, 11 * min), true);
  assert.strictEqual(L.conversationIsOld(4, false, 5 * min, 11 * min), false);
  assert.strictEqual(L.conversationIsOld(4, true, 0, 11 * min), false);
  assert.strictEqual(L.conversationIsOld(0, false, 0, 11 * min), false);
}

// 9. routing snapshot, notices, project question, old snapshots stay valid
{
  const oldSnap = L.parseServerEvent(JSON.stringify({
    ev: "ai.snapshot",
    agent: "claude",
    state: "ready",
    entries: [],
    pending: []
  }));
  assert.strictEqual(oldSnap.model, "");
  assert.strictEqual(oldSnap.project, null);

  const snap = L.parseServerEvent(JSON.stringify({
    ev: "ai.snapshot",
    agent: "claude",
    state: "ready",
    entries: [{ type: "notice", code: "quota.switch", values: ["Claude", "Codex"] }],
    pending: [],
    model: "Haiku",
    tier: "light",
    choice: "auto",
    project: { request: "r1", text: "Create a new project" }
  }));
  assert.strictEqual(snap.model, "Haiku");
  assert.strictEqual(snap.choice, "auto");
  assert.deepStrictEqual(snap.project, { request: "r1", text: "Create a new project" });
  assert.strictEqual(snap.entries[0].type, "notice");
  assert.deepStrictEqual(snap.entries[0].values, ["Claude", "Codex"]);

  const notice = L.parseServerEvent(JSON.stringify({
    ev: "ai.notice",
    code: "model.default",
    values: ["no-such-model"]
  }));
  assert.strictEqual(notice.code, "model.default");

  const project = L.parseServerEvent(JSON.stringify({
    ev: "ai.project",
    request: "r2",
    text: "build a website"
  }));
  assert.strictEqual(project.text, "build a website");
  assert.strictEqual(project.request, "r2");
  assert.strictEqual(L.parseServerEvent(JSON.stringify({ ev: "ai.project", text: "no request" })), null);
  assert.strictEqual(L.stepLine("Bash\ncommand: ls -l\ndescription: List"), "ls -l · description: List");
  assert.strictEqual(L.stepLine("rg -n x"), "rg -n x");
  assert.strictEqual(L.stepLine("Write\ncontent:\n  hi\nfile_path: /a/b.txt"), "/a/b.txt");
  assert.ok(L.stepLine("Write\nfile_path: /a\ncontent: " + "x\n".repeat(5000)).length <= 300);

  assert.strictEqual(L.nextChoice("auto"), "light");
  assert.strictEqual(L.nextChoice("strong"), "auto");
}

{
  const hello = L.parseServerEvent(JSON.stringify({ ev: "hello", integrations: [
    { command: "t3", name: "T3 Code" },
    { command: "future-ide", name: "Future IDE" },
    { command: "invalid prefix", name: "Invalid" }
  ] }));
  assert.strictEqual(hello.integrations.length, 2);
  assert.deepStrictEqual(L.ideCommand("  T3  ", hello.integrations), {
    command: "t3", name: "T3 Code", task: ""
  });
  assert.strictEqual(L.ideCommand("t3 arregla esto", hello.integrations).task, "arregla esto");
  assert.strictEqual(L.ideCommand("future-ide run", hello.integrations).name, "Future IDE");
  assert.strictEqual(L.ideCommand("t3code", hello.integrations), null);
  assert.strictEqual(L.ideCommand("¿Qué es t3?", hello.integrations), null);
  assert.strictEqual(L.ideCommand("t3 tarea", []), null);

  const sessions = L.parseServerEvent(JSON.stringify({ ev: "ide.results", id: 8, state: "ready", sessions: [
    { title: "Unknown", state: "unknown" },
    { title: "Awaiting", project: "Other project", state: "needs_input", target: "ignored" },
    { title: "Working", state: "active" }
  ] }));
  assert.deepStrictEqual(sessions.sessions, [
    { item: 1, title: "Awaiting", project: "Other project", state: "needs_input" },
    { item: 2, title: "Working", project: "", state: "active" }
  ]);
}

console.log("All FjodrLogic tests passed.");
