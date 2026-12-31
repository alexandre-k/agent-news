import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
const base = "http://localhost:8080", ID = "harbour-bridge", only = process.argv[2];
const chrome = spawn(process.env.CHROME || "google-chrome", ["--headless=new", "--no-sandbox", "--lang=en-US", "--remote-debugging-port=9333", "--user-data-dir=" + mkdtempSync("/tmp/c-"), "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let list; for (let i = 0; i < 60 && !list; i++) { await sleep(500); list = await fetch("http://localhost:9333/json").then((r) => r.json()).catch(() => null); }
const ws = new WebSocket(list.find((t) => t.type === "page").webSocketDebuggerUrl); await new Promise((r) => ws.onopen = r);
let n = 0, bad = 0; const wait = new Map();
const say = (...x) => console.log(x.map((y) => typeof y === "string" ? y : JSON.stringify(y)).join(" "));
const ok = (name, is, more) => { if (!is) bad++; say(is ? "PASS" : "FAIL", name, is ? "" : more ?? ""); };
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { wait.get(d.id)(d); wait.delete(d.id); }
  else if (d.method === "Runtime.exceptionThrown") { bad++; say("PAGE ERROR", d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text); }
  else if (d.method === "Runtime.consoleAPICalled" && d.params.type === "error") say("CONSOLE", d.params.args.map((a) => a.value || a.description).join(" ").slice(0, 300)); };
const cdp = (method, params = {}) => new Promise((r) => { const id = ++n; wait.set(id, (d) => { if (d.error) say("CDP", method, d.error); r(d.result); }); ws.send(JSON.stringify({ id, method, params })); });
const js = async (e) => { const r = await cdp("Runtime.evaluate", { expression: `(async()=>{${e}})()`, awaitPromise: true, returnByValue: true }); if (r?.exceptionDetails) say("EVAL", r.exceptionDetails.exception?.description); return r?.result?.value; };
const shot = async (name) => { const r = await cdp("Page.captureScreenshot", { format: "webp", quality: 80 }); writeFileSync(`shots/${name}.webp`, Buffer.from(r.data, "base64")); };
const until = async (e, ms = 20000) => { for (const t = Date.now(); Date.now() - t < ms; await sleep(120)) if (await js("return !!(" + e + ")")) return true; say("TIMEOUT", e); return false; };
const text = (sel) => js(`return [...document.querySelectorAll(${JSON.stringify(sel)})].filter(x=>x.offsetParent).map(x=>x.innerText.replace(/\\s+/g," ").trim())`);
const type = async (s) => { for (const c of s) await cdp("Input.dispatchKeyEvent", { type: "char", text: c }); await sleep(150); };
const key = async (k, code) => { for (const t of ["rawKeyDown", "keyUp"]) await cdp("Input.dispatchKeyEvent", { type: t, key: k, code: k, windowsVirtualKeyCode: code, ...(k === "Enter" && t === "rawKeyDown" ? { type: "keyDown", text: "\r" } : {}) }); await sleep(150); };
const value = () => js(`return document.getElementById("ns-input").value`);
const clear = () => js(`const i=document.getElementById("ns-input");i.value="";i.dispatchEvent(new Event("input",{bubbles:true}));i.focus()`);
const menu = () => js(`const m=document.getElementById("ns-mention-menu");return m.hidden?[]:[...m.children].map(o=>o.dataset.handle+(o.getAttribute("aria-selected")==="true"?"*":""))`);
const idle = () => until(`!document.querySelector('.ns-inputbar[data-turn-active="true"]')`, 40000);
const last = async () => (await text("#ns-msgs .ns-msg.bot:not(.site-job)")).pop();
const send = async (s) => { await clear(); await type(s); if ((await menu()).length) await key("Escape", 27); await key("Enter", 13); await sleep(500); };
const card = () => js(`const c=[...document.querySelectorAll("#ns-msgs .run-card")].pop();return c?[...c.querySelectorAll(".run-agent")].map(a=>a.innerText.replace(/\\s+/g," ")):null`);
const open = async (path) => { await cdp("Page.navigate", { url: base + path }); await until(`document.querySelector("#agentPill")&&document.getElementById("askBtn")&&!document.getElementById("askBtn").hidden`); await sleep(1500);
  await js(`if(!document.body.classList.contains("an-assistant-open"))document.getElementById("askBtn").click()`); await until(`document.getElementById("ns-input")`); await sleep(1500); await js(`document.getElementById("ns-input").focus()`); };
await cdp("Page.enable"); await cdp("Runtime.enable");
for (const [w, h, k] of [[1440, 900, "computer"], [390, 844, "phone"]].filter((x) => !only || x[2] === only)) {
  say("=====", k);
  await cdp("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 2, mobile: w < 600 });
  await cdp("Page.navigate", { url: base + "/settings" }); await sleep(1200); await js("localStorage.clear();sessionStorage.clear()");
  await open("/story/" + ID);
  await type("@"); await until(`document.querySelectorAll("#ns-mention-menu .at-item").length>9`, 5000);
  say("menu:", await menu()); ok("one lit, the rest plain", await js(`const c=[...document.querySelectorAll("#ns-mention-menu .at-item")].map(x=>getComputedStyle(x).backgroundColor);return c[0]!==c[1]&&c[1]==="rgba(0, 0, 0, 0)"`)); await shot("menu-" + k);
  ok("fits", await js("return document.documentElement.scrollWidth<=innerWidth+1"));
  const m = await menu();
  ok("the seven, the newsroom, then the sites", m.slice(0, 9).join() === "delegatus*,contrarius,nuancius,pendatus,insomnius,rejectus,lastminutus,skeptic,fact-checker" && m.includes("lingo-bridge") && !m.includes("agent-news-assistant"), m);
  await key("ArrowDown", 40); ok("down", (await menu())[1] === "contrarius*", await menu());
  await key("Enter", 13); ok("chosen, not sent", await value() === "@contrarius " && !(await menu()).length && !(await text("#ns-msgs .ns-msg.user")).length, await value());
  await clear(); await type("ask @fa"); ok("follows what is typed", (await menu()).slice(0, 2).join() === "fact-checker*,factgate", await menu());
  await key("Escape", 27); ok("Escape shuts the menu alone", !(await menu()).length && await js(`return document.body.classList.contains("an-assistant-open")`));
  await clear(); await type("@ling"); await key("Tab", 9); ok("a partner site", await value() === "@lingo-bridge ", await value());
  await clear(); await type("mail me@exam"); ok("no menu in an address", !(await menu()).length, await menu());

  await send("@contrarius argue against the full closure"); await idle(); await sleep(600);
  let c = await card(); say("card:", c); say("answer:", await last());
  ok("contrarius alone, asked by the reader", c?.length === 1 && /^contrarius.*asked by you/.test(c[0]), c); ok("its answer", /case against a full closure/.test(await last())); await shot("contrarius-" + k);
  await send("What is new here?"); await idle(); await sleep(500); c = await card(); ok("no name: the front desk", c?.length === 1 && /^delegatus/.test(c[0]) && /front desk/.test(await last()), c);
  await send("@contrarius @nuancius is the cost solid?"); await idle(); await sleep(500); c = await card(); ok("two names: the desk asks both", c?.length === 3 && c.some((x) => /^contrarius.*asked by delegatus/.test(x)) && c.some((x) => /^nuancius/.test(x)), c);
  await send("@insomnius look into who gave the cost"); await sleep(1800); const bar = await js(`return [...document.querySelectorAll("#agentPill .agent-pill-btn img")].map(i=>i.src.split("agent-").pop())`); ok("one face while it works", bar.length === 1 && /insomnius/.test(bar[0]), bar);
  await idle(); await until(`document.querySelector(".at-note")`, 4000); say("answer:", await last()); say("under it:", await text(".at-note"));
  ok("a draft, with its source linked", /One outlet for the cost/.test(await last()) && await js(`return !![...document.querySelectorAll("#ns-msgs a")].find(a=>a.href==="https://example.org/1")`) && /nothing was published/.test((await text(".at-note")).pop())); await shot("insomnius-" + k);
  await send("@rejectus what was kept out?"); await idle(); await sleep(400); ok("rejectus", /no decision to explain/.test(await last()), await last());
  await send("@lastminutus weigh this"); await idle(); await sleep(400); ok("needs a link", /Give its link/.test(await last()), await last());
  await send("@pendatus"); await idle(); await sleep(400); ok("a name alone", /What should pendatus do/.test(await last()), await last());
  await js(`[...document.querySelectorAll(".at-note a")].pop().click()`); await until(`location.pathname==="/agent-log"&&/^#run-/.test(location.hash)`); await sleep(1500); const log = (await text("#everyRun")).join(" "); say("log:", log.slice(0, 700)); ok("in the run log", /Answered a reader/.test(log) && /A reader asked for this/.test(log) ); const pub = await fetch(base + "/api/agent-runs?steps=1").then((r) => r.text()); ok("the request stays out of the public log", /"asked"/.test(pub) && !/who gave the cost/.test(pub)); await shot("log-" + k);
  await open("/"); await send("@insomnius look into it"); await idle(); await sleep(400); ok("needs a story", /Open the story first/.test(await last()), await last());
}
say("MODEL"); say(readFileSync("/tmp/model.log", "utf8").slice(0, 6000));
say(bad ? "BAD " + bad : "ALL GOOD"); chrome.kill(); process.exit(bad ? 1 : 0);
