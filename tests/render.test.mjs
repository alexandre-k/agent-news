import { test } from "node:test";
import assert from "node:assert/strict";

// A small DOM: enough for the Markdown renderer, which builds nodes and never parses HTML.
class Node {
  constructor(tag) { this.tagName = tag.toUpperCase(); this.children = []; this.attrs = {}; this.classList = { add: (c) => { this.cls = c; } }; }
  append(...xs) { for (const x of xs) this.children.push(typeof x === "string" ? new Text(x) : x); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
  set textContent(t) { this.children = [new Text(t)]; }
  get textContent() { return this.children.map((c) => c.textContent).join(""); }
  all(tag) { return this.children.flatMap((c) => (c instanceof Node ? [...(c.tagName === tag ? [c] : []), ...c.all(tag)] : [])); }
}
class Text { constructor(t) { this.textContent = String(t); } }
globalThis.document = { createElement: (t) => new Node(t), createTextNode: (t) => new Text(t) };

const { renderMarkdown, linkLabel } = await import("../node_modules/page-side-agent/src/runtime/cruse-render.js");

const render = (md) => { const box = new Node("div"); renderMarkdown(box, md); return box; };

test("headings, lists, bold and rules are drawn, not shown as symbols", () => {
  const box = render("### Core facts\r\n- Senator **Elissa Slotkin** introduced the bill.\r\n- It sets *18-year* limits.\r\n\r\n---\r\n**Bottom line:** proposal.");
  assert.equal(box.all("H4").length, 1);
  assert.equal(box.all("LI").length, 2);
  assert.equal(box.all("STRONG")[0].textContent, "Elissa Slotkin");
  assert.equal(box.all("EM")[0].textContent, "18-year");
  assert.equal(box.all("HR").length, 1);
  assert.ok(!box.textContent.includes("**") && !box.textContent.includes("###"));
});

test("a bare address becomes a short link that opens in a new tab", () => {
  const url = "https://news.google.com/rss/articles/CBMisAFBVV95cUxNd2tzcW15VnZpckpuaXJnbzl5RmY2ZjBwdEEyQzBRdXdpaXlzMnFoUmxyUmNyZWQ0d0xlWDdWMDlRVEZJelg5?oc=5";
  const box = render(`CBS News (ref 5) ${url}.`);
  const [a] = box.all("A");
  assert.equal(a.textContent, "news.google.com");
  assert.equal(a.href, url);
  assert.equal(a.target, "_blank");
  assert.equal(a.rel, "noopener noreferrer");
  assert.equal(a.title, url);
  assert.ok(box.textContent.endsWith("news.google.com."), "the full stop stays outside the link");
});

test("named links keep their words, and a link named by its address is shortened", () => {
  const box = render("[CBS News](https://www.cbsnews.com/detroit/news/slotkin) and [https://www.reuters.com/world/x](https://www.reuters.com/world/x) and <https://apnews.com/a>");
  assert.deepEqual(box.all("A").map((a) => a.textContent), ["CBS News", "reuters.com", "apnews.com"]);
  assert.equal(linkLabel("https://www.bbc.co.uk/news", ""), "bbc.co.uk");
});

test("a table formats inline Markdown and links in its cells while keeping raw HTML and unsafe links inert", () => {
  const box = render("| What | Source |\n|------|--------|\n| **18-year** limits | CBS News (ref 5) <br>https://news.google.com/rss/articles/abc |\n\n<script>alert(1)</script> [x](javascript:alert(1))");
  assert.equal(box.all("TABLE").length, 1);
  const td = box.all("TD")[1];
  assert.equal(td.all("BR").length, 0);
  assert.ok(td.textContent.includes("<br>"), "HTML tags in cells stay literal text");
  assert.equal(td.all("A")[0].textContent, "news.google.com");
  assert.equal(box.all("SCRIPT").length, 0);
  assert.ok(box.textContent.includes("<script>alert(1)</script>"), "raw HTML is shown as text");
  assert.equal(box.all("A").filter((a) => String(a.href || "").startsWith("javascript")).length, 0);
});
