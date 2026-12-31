import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync, mkdtempSync } from "node:fs";
import { serve, state, now, S1 } from "./site.mjs";
const PORT = 8123, base = "http://localhost:" + PORT; serve(PORT);
mkdirSync("shots", { recursive: true });
const chrome = spawn(process.env.CHROME || "google-chrome", ["--headless=new", "--no-sandbox", "--remote-debugging-port=9333", "--user-data-dir=" + mkdtempSync("/tmp/c-"), "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let list; for (let i = 0; i < 60 && !list; i++) { await sleep(500); list = await fetch("http://localhost:9333/json").then((r) => r.json()).catch(() => null); }
const ws = new WebSocket(list.find((t) => t.type === "page").webSocketDebuggerUrl); await new Promise((r) => ws.onopen = r);
let n = 0; const wait = new Map(), out = [];
const say = (...x) => { const s = x.map((y) => typeof y === "string" ? y : JSON.stringify(y)).join(" "); console.log(s); out.push(s); };
ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { wait.get(d.id)(d); wait.delete(d.id); }
  else if (d.method === "Runtime.exceptionThrown") say("PAGE ERROR", d.params.exceptionDetails.exception?.description || d.params.exceptionDetails.text);
  else if (d.method === "Runtime.consoleAPICalled" && d.params.type === "error") say("CONSOLE", d.params.args.map((a) => a.value || a.description).join(" ").slice(0, 300)); };
const cdp = (method, params = {}) => new Promise((r) => { const id = ++n; wait.set(id, (d) => { if (d.error) say("CDP", method, d.error); r(d.result); }); ws.send(JSON.stringify({ id, method, params })); });
const js = async (e) => { const r = await cdp("Runtime.evaluate", { expression: `(async()=>{${e}})()`, awaitPromise: true, returnByValue: true }); if (r?.exceptionDetails) say("EVAL", r.exceptionDetails.exception?.description); return r?.result?.value; };
const shot = async (name) => { const r = await cdp("Page.captureScreenshot", { format: "webp", quality: 55 }); for (const x of r.data.match(/.{1,20000}/g)) console.log("IMG " + name + " " + x); };
const size = (w, h) => cdp("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1, mobile: w < 600 });
const open = async (path) => { await cdp("Page.navigate", { url: base + path }); await until(`document.querySelector("#agentPill")`); await sleep(1500); };
const until = async (e, ms = 15000) => { for (const t = Date.now(); Date.now() - t < ms; await sleep(150)) if (await js("return !!(" + e + ")")) return true; say("TIMEOUT", e); return false; };
const text = (sel) => js(`return [...document.querySelectorAll(${JSON.stringify(sel)})].map(x=>x.innerText.replace(/\\s+/g," ").trim())`);
const pill = async (l) => say(l, "| bar:", await text("#agentPill .agent-pill-btn"), "in panel:", await js(`return document.getElementById("agentPill").classList.contains("in-panel")`), "visible:", await js(`const r=document.querySelector(".agent-pill-btn").getBoundingClientRect();const e=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2);return !!e&&!!e.closest("#agentPill")`), "faces:", await js(`return [...document.querySelectorAll("#agentPill .agent-pill-btn img")].map(i=>i.getAttribute("src").split("agent-")[1])`));
const ask = async (q) => { if (!await until(`document.getElementById("ns-send")`)) { say("missing:", state.log); process.exit(1); } await js(`const i=document.getElementById("ns-input");i.value=${JSON.stringify(q)};i.dispatchEvent(new Event("input",{bubbles:true}));document.getElementById("ns-send").click()`); };
const openPanel = async () => { await js(`document.getElementById("askBtn").click()`); await until(`document.body.classList.contains("an-assistant-open")`); await sleep(1200); };
await cdp("Page.enable"); await cdp("Runtime.enable");

for (const [w, h, k] of [[1440, 900, "own-wide"], [390, 844, "own-phone"]]) {
  await size(w, h); await cdp("Page.navigate", { url: base + "/settings" }); await sleep(1500); await js("localStorage.clear();sessionStorage.clear()");
  await open("/story/" + S1.id); await openPanel(); await ask("Is the case for a full closure weak?");
  await until(`document.querySelector("#ns-msgs .run-card .lbadge.ok") && !document.querySelector("#ns-msgs .run-card .ag-time[data-since]")`, 40000); await sleep(800);
  await js(`const c=document.querySelector("#ns-msgs .run-card");c.open=true;c.querySelector(".run-all").open=true;c.querySelector(".run-all").scrollIntoView()`); await sleep(300); say("chat:", await text("#ns-msgs .run-all")); await shot(k + "-chat");
  await open("/agent-log#calls"); await js(`const c=document.querySelector("#everyRun .run-card");c.open=true;c.querySelector(".run-all").open=true;document.getElementById("everyRun").scrollIntoView()`); await sleep(400); say("log:", await text("#everyRun")); await shot(k + "-log");
  say("fits", await js("return document.documentElement.scrollWidth<=innerWidth+1"));
}
await sleep(3000); chrome.kill(); process.exit(0);
