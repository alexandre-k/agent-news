import { spawn } from "node:child_process";
import { readFileSync, mkdtempSync } from "node:fs";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const get = (p, h = {}) => fetch("http://localhost:8080" + p, { headers: h }).then((r) => r.json());
const owner = { authorization: "Bearer owner-key-for-this-test-only-123456" };
let ok = true; const check = (what, is, more = "") => { if (!is) ok = false; console.log(is ? "PASS" : "FAIL", what, more); };
let runs = [];
for (let i = 0; i < 14; i++) { runs = (await get("/api/agent-runs")).runs || []; if (runs.filter((r) => r.result !== "working").length >= 5) break; await sleep(5000); }
for (const r of runs) console.log("RUN", new Date(r.at).toISOString(), r.agent, r.result, r.reason, r.ms, r.why, r.title);
const by = (a) => runs.find((r) => r.agent === a) || {};
check("note", by("newsroom:skeptic").result === "note"); check("reviewer", by("reviewer").result === "declined", by("reviewer").why);
check("no JSON", by("newsroom:fact-checker").reason === "nojson"); check("timeout", by("newsroom:science-desk").reason === "timeout", JSON.stringify(by("newsroom:science-desk"))); check("skip", by("newsroom:quiet").reason === "skip");
const sk = by("newsroom:skeptic").id;
const pub = await get("/api/agent-runs/" + sk), adm = await get("/api/agent-runs/" + sk, owner), list = await get("/api/agent-runs?steps=1", owner);
console.log("STEPS", JSON.stringify(pub.steps)); console.log("ADMIN", JSON.stringify(adm).slice(0, 1500));
check("a reader gets no prompt", !JSON.stringify(await get("/api/agent-runs?steps=1")).match(/prompt|SECRET-ARTICLE|"system"|127\.0\.0\.1/));
check("an administrator does", adm.steps.some((s) => s.prompt && s.answer.includes("41 million")) && list.admin && list.grafana.includes("localhost:3000"), adm.trace);
check("now", JSON.stringify(await get("/api/agents/now")).includes("nojson"));
await sleep(12000);
const dash = JSON.parse(readFileSync("deploy/monitoring/agent-news-agents.json"));
const q = async (p, run = "") => { const t = p.targets.map((x) => ({ ...x, expr: x.expr.replaceAll("$agent", ".*").replaceAll("$result", ".*").replaceAll("$run", run), maxLines: 500, intervalMs: 15000, maxDataPoints: 500 }));
  const r = await fetch("http://localhost:3000/api/ds/query", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ from: String(Date.now() - 3600000), to: String(Date.now()), queries: t }) }); return [r.status, await r.json()]; };
for (const p of dash.panels.filter((p) => p.targets)) {
  const [st, d] = await q(p); const res = Object.values(d.results || {}); const err = res.map((x) => x.error).filter(Boolean);
  check("panel " + p.title, st === 200 && !err.length, err.join() || res.flatMap((x) => x.frames.map((f) => f.data.values[0]?.length || 0)).join(","));
  if (p.type === "logs") { const f = res[0]?.frames[0]; const i = f?.schema.fields.findIndex((x) => /line|body/i.test(x.name)); for (const l of (f?.data.values[i] || []).slice(0, 8)) console.log("   ", String(l).slice(0, 260)); }
}
const steps = dash.panels.find((p) => p.title.startsWith("Every step")); const one = await q(steps, sk); const n = one[1].results.A.frames[0].data.values[0].length; check("one run alone", n > 3 && n < 15, n);
const raw = await fetch("http://localhost:3100/loki/api/v1/query_range?limit=1000&query=" + encodeURIComponent('{service_name="agent-news"}')).then((r) => r.text());
check("no reader's request in the logs", !raw.includes("LEAKTEST") && raw.includes("agent_run")); 
const old = await fetch("http://localhost:3000/api/ds/query", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ from: "now-1h", to: "now", queries: [{ refId: "A", datasource: { uid: "prometheus" }, expr: '{service_name="agent-news"} | json | agent_name!=""' }] }) }).then((r) => r.text()); console.log("OLD QUERY AT PROMETHEUS:", old.slice(0, 200));
let tr = ""; try { tr = readFileSync("/tmp/out/traces.json", "utf8"); } catch (e) { console.log(String(e)); }
const names = [...new Set([...tr.matchAll(/"name":"([a-z._]+)","kind"/g)].map((m) => m[1]))]; check("only agents' spans", names.includes("newsroom.turn") && !names.includes("http"), names.join());
// pictures
const chrome = spawn("google-chrome", ["--headless=new", "--no-sandbox", "--remote-debugging-port=9333", "--user-data-dir=" + mkdtempSync("/tmp/c-"), "about:blank"], { stdio: "ignore" });
let l; for (let i = 0; i < 60 && !l; i++) { await sleep(500); l = await fetch("http://localhost:9333/json").then((r) => r.json()).catch(() => null); }
const ws = new WebSocket(l.find((t) => t.type === "page").webSocketDebuggerUrl); await new Promise((r) => ws.onopen = r);
let k = 0; const wait = new Map(); ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { wait.get(d.id)(d.result); wait.delete(d.id); } else if (d.method === "Runtime.exceptionThrown") console.log("PAGE ERROR", d.params.exceptionDetails.exception?.description); };
const cdp = (method, params = {}) => new Promise((r) => { const id = ++k; wait.set(id, r); ws.send(JSON.stringify({ id, method, params })); });
const js = async (e) => { const r = await cdp("Runtime.evaluate", { expression: `(async()=>{${e}})()`, awaitPromise: true, returnByValue: true }); if (r?.exceptionDetails) console.log("EVAL", r.exceptionDetails.exception?.description); return r?.result?.value; };
const shot = async (name) => { const r = await cdp("Page.captureScreenshot", { format: "webp", quality: 55 }); for (const x of r.data.match(/.{1,20000}/g)) console.log("IMG " + name + " " + x); };
const size = (w, h) => cdp("Emulation.setDeviceMetricsOverride", { width: w, height: h, deviceScaleFactor: 1, mobile: w < 600 });
const open = async (u, ms = 3500) => { await cdp("Page.navigate", { url: "about:blank" }); await cdp("Page.navigate", { url: u }); await sleep(ms); };
await cdp("Page.enable"); await cdp("Runtime.enable"); await cdp("Network.enable");
for (const [w, h, s] of [[1440, 950, "wide"], [390, 844, "phone"]]) {
  await size(w, h); await cdp("Network.setExtraHTTPHeaders", { headers: {} });
  await open("http://localhost:8080/agent-log#" + by("newsroom:fact-checker").id); console.log(s, "text:", (await js(`return document.getElementById("everyRun").innerText`))?.replace(/\n+/g, " | ").slice(0, 2500)); await shot(s + "-1-reader");
  check(s + " fits", await js("return document.documentElement.scrollWidth<=innerWidth+1"));
  await js(`document.querySelector(".agent-pill-btn").click()`); await sleep(400); console.log("bar:", (await js(`return document.getElementById("agentPillPop").innerText`))?.replace(/\n+/g, " | ")); await shot(s + "-2-bar"); 
  await cdp("Network.setExtraHTTPHeaders", { headers: owner }); await open("http://localhost:8080/agent-log#" + sk); await js(`for (const d of document.querySelectorAll(".run-raw")) d.open = true`); await sleep(300); await shot(s + "-3-admin");
}
await cdp("Network.setExtraHTTPHeaders", { headers: {} }); await size(1500, 1700); await open("http://localhost:3000/d/agent-news-agents/agent-news?from=now-15m&to=now&kiosk", 12000); await shot("grafana");
chrome.kill(); console.log(ok ? "ALL PASS" : "SOME FAIL"); process.exit(ok ? 0 : 1);
