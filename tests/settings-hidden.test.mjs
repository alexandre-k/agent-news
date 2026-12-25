// Settings are for agents now (my_account, set_auto_renew and become_member over
// /mcp/member). No menu leads people to /settings or /admin; /admin is a page for
// the administrator alone, with its own sign-in; /settings keeps, by its address,
// only the connected apps and Disconnect.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const ROOT = new URL("..", import.meta.url).pathname;
const js = readFileSync(ROOT + "static/app.js", "utf8");
const html = readFileSync(ROOT + "static/index.html", "utf8");
const pick = (re) => js.match(re)[0];

test("no link in the site's menus or notes leads to /settings or /admin", () => {
  assert.doesNotMatch(html, /href="\/settings"/, "the footer has no Settings link");
  assert.doesNotMatch(js, /nav\("\/settings"/, "nothing in the page links to /settings");
  const acct = pick(/function renderAccount\(\) \{[\s\S]*?\n\}/);
  assert.doesNotMatch(acct, /nav\(/, "the handle in the top bar is not a link");
  // The one nav("/admin") left is in adminBox, which only an admin sees, on /admin.
  assert.equal(js.match(/nav\("\/admin"/g).length, 1);
});

test("/settings shows only the connected apps, or the sign-in to see them", () => {
  const page = pick(/async function settingsPage\(\) \{[\s\S]*?\n\}/);
  assert.match(page, /connectedApps\(\)/);
  for (const gone of ["modelCard", "prefsCard", "profileCard", "memberLeft", "memberRight", "versionLine", "set.site"]) {
    assert.ok(!page.includes(gone), `settings no longer show ${gone}`);
    if (/^[a-z]+Card$|^member/.test(gone)) assert.ok(!js.includes(`function ${gone}(`), `${gone} is gone`);
  }
});

// A tiny DOM for the admin page's first screen.
function el(tag, attrs = {}, ...kids) {
  const n = { tag, attrs: attrs || {}, kids: [], value: "", textContent: attrs && attrs.text || "" };
  for (const k of kids.flat(Infinity)) if (k != null) n.kids.push(k);
  if (attrs && typeof attrs.onclick === "function") n.onclick = attrs.onclick;
  if (attrs && typeof attrs.onsubmit === "function") n.onsubmit = attrs.onsubmit;
  return n;
}
const walk = (n, out = []) => { if (n && typeof n === "object") { out.push(n); n.kids.forEach((k) => walk(k, out)); } return out; };
const words = (n) => walk(n).map((x) => x.textContent).concat(walk(n).flatMap((x) => x.kids.filter((k) => typeof k === "string"))).join(" ");

test("/admin: a person without a session sees only the sign-in; signing in redraws the page", async () => {
  const fns = [/async function adminPage\(\) \{[\s\S]*?\n\}/, /function signIn\(status, after, intro\) \{[\s\S]*?\n\}/,
    /async function login\(cred, status, after\) \{[\s\S]*?\n\}/, /async function signOut\(after\) \{[\s\S]*?\n\}/].map(pick).join("\n");
  const calls = [];
  let state = { admin: false, signedIn: false };
  let shown = null;
  const api = async (method, path, body) => {
    calls.push([method, path, body]);
    if (path === "/api/admin") return { ...state };
    if (path === "/api/login") { state = { admin: false, signedIn: true }; return {}; }
    if (path === "/api/logout") { state = { admin: false, signedIn: false }; return {}; }
    throw new Error("unexpected " + path);
  };
  const S = { cfg: { billing: { enabled: false } }, me: {} };
  const env = {
    S, api, el, t: (k) => k, why: (e) => String(e), renderTopics() {}, loadMe: async () => {}, renderAccount() {},
    setMain: (...xs) => { shown = el("main", {}, ...xs); }, adminBox: () => el("section", { text: "adm.code-box" }),
    connect() {}, nav: () => { throw new Error("no links on this screen"); },
  };
  const make = new Function(...Object.keys(env), fns + "\nreturn { adminPage };");
  const { adminPage } = make(...Object.values(env));

  await adminPage();
  const text = words(shown);
  assert.match(text, /adm\.signin/, "it says the page is for administrators");
  assert.ok(!/adm\.code-box|adm\.notAdmin/.test(text), "nothing else before signing in");
  const form = walk(shown).find((n) => n.tag === "form");
  const input = walk(form).find((n) => n.tag === "input");
  assert.equal(input.attrs.type, "password");
  input.value = " the-key ";
  await form.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls.find((c) => c[1] === "/api/login"), ["POST", "/api/login", { credential: "the-key" }]);
  assert.equal(input.value, "", "the key is cleared from the field");
  assert.match(words(shown), /adm\.notAdmin/, "redrawn after signing in: this account is not an administrator");
  assert.match(words(shown), /adm\.code-box/, "with the box for a code an administrator gave");

  const out = walk(shown).find((n) => n.tag === "button" && n.textContent === "set.signout");
  await out.onclick();
  assert.ok(calls.some((c) => c[1] === "/api/logout"));
  assert.match(words(shown), /adm\.signin/, "signed out: back to the sign-in");
});
