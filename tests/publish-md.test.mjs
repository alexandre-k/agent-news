// A reply published from the assistant keeps its Markdown (tables, bold, lists,
// headings, links): domToMd reads it back from the chat bubble, not its plain text.
// Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const src = await readFile(new URL("../static/app.js", import.meta.url), "utf8");
const skip = /^const MD_SKIP = .*$/m.exec(src)[0];
const fn = /^function domToMd\([^]*?^}/m.exec(src)[0];
const domToMd = new Function(`${skip}\n${fn}\nreturn domToMd;`)();

// Just enough of the DOM for domToMd: elements with tagName, attributes, children
// and a few selectors (tag names, classes and [aria-hidden=true]).
function E(tag, attrs, ...kids) {
  const node = {
    nodeType: 1, tagName: tag.toUpperCase(), attrs: attrs || {},
    childNodes: kids.map((k) => (typeof k === "string" ? { nodeType: 3, nodeValue: k, get textContent() { return k; } } : k)),
    getAttribute(n) { return this.attrs[n] ?? null; },
    get children() { return this.childNodes.filter((c) => c.nodeType === 1); },
    get textContent() { return this.childNodes.map((c) => c.textContent).join(""); },
    matches(sel) {
      return sel.split(",").map((x) => x.trim()).some((x) =>
        x.startsWith(".") ? (this.attrs.class || "").split(" ").includes(x.slice(1))
        : x === "[aria-hidden=true]" ? this.attrs["aria-hidden"] === "true"
        : x.toUpperCase() === this.tagName);
    },
    querySelectorAll(sel) {
      const out = [];
      const walk = (n) => { for (const c of n.children) { if (c.matches(sel)) out.push(c); walk(c); } };
      walk(this);
      return out;
    },
  };
  return node;
}

test("a reply keeps its table, bold, headings, lists and links", () => {
  const bubble = E("div", { class: "ns-msg bot" },
    E("h3", {}, "What the claims are"),
    E("p", {}, "The ", E("strong", {}, "core"), " of it, see ", E("a", { href: "https://example.org/a" }, "the post"), "."),
    E("table", {},
      E("thead", {}, E("tr", {}, E("th", {}, "Claim"), E("th", {}, "Evidence"))),
      E("tbody", {}, E("tr", {}, E("td", {}, "Selective quoting"), E("td", {}, "Out of ", E("em", {}, "context"))))),
    E("ol", {}, E("li", {}, "Check the source"), E("li", {}, "Replicate", E("ul", {}, E("li", {}, "with the raw data")))),
    E("div", { class: "ns-msg-meta" }, E("time", {}, "Dec 23, 04:06 PM"), E("button", {}, "Copy")),
    E("div", { class: "ns-provenance" }, "How this answer was made"));
  const md = domToMd(bubble);
  assert.equal(md, [
    "### What the claims are",
    "The **core** of it, see [the post](https://example.org/a).",
    "| Claim | Evidence |\n| --- | --- |\n| Selective quoting | Out of *context* |",
    "1. Check the source\n2. Replicate\n  - with the raw data",
  ].join("\n\n"));
  assert.doesNotMatch(md, /How this answer|04:06|Copy/);
});

test("a pipe inside a table cell stays in its cell", () => {
  const t = E("div", {}, E("table", {}, E("tr", {}, E("th", {}, "a|b"), E("th", {}, "c")), E("tr", {}, E("td", {}, "1"), E("td", {}, "2"))));
  assert.equal(domToMd(t), "| a\\|b | c |\n| --- | --- |\n| 1 | 2 |");
});
