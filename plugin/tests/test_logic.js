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
    agent: "claude"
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

// 4. sanitizeMarkdown: neutralizes remote images and raw HTML, keeps safe links and code
{
  const md = [
    "Hello ![tracker](https://evil.invalid/px.png) world",
    "<img src=\"https://evil.invalid/a.jpg\">",
    "<script>alert(1)</script>",
    "[ok](https://example.com) and [bad](javascript:alert(1))",
    "<https://example.org/docs>",
    "`<img src=\"https://code-literal.invalid\">`",
    "```html\n<img src=\"https://fenced.invalid\">\n```"
  ].join("\n");

  const out = L.sanitizeMarkdown(md);
  assert(!out.includes("![tracker]"));
  assert(!out.includes("<img src=\"https://evil.invalid"));
  assert(out.includes("&lt;img src=&quot;https://evil.invalid/a.jpg&quot;&gt;"));
  assert(out.includes("&lt;script&gt;alert(1)&lt;/script&gt;"));
  assert(out.includes("[ok](https://example.com)"));
  assert(!out.includes("javascript:alert"));
  assert(out.includes("[https://example.org/docs](https://example.org/docs)"));
  assert(out.includes("`<img src=\"https://code-literal.invalid\">`"));
  assert(out.includes("```html\n<img src=\"https://fenced.invalid\">\n```"));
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

console.log("All FjodrLogic tests passed.");
