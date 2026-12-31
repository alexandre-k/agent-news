// A scripted model: the site's own agents (JSON) and the assistant in the browser (tools, streamed).
import http from "node:http";
import { appendFileSync } from "node:fs";
const S1 = "harbour-bridge", wait = (ms) => new Promise((r) => setTimeout(r, ms));
http.createServer(async (q, r) => {
  let b = ""; for await (const c of q) b += c;
  if (!q.url.includes("completions")) { r.writeHead(200, { "content-type": "application/json" }); return r.end('{"data":[]}'); }
  const x = JSON.parse(b), sys = x.messages[0].content, names = (x.tools || []).map((t) => t.function.name);
  const users = x.messages.filter((m) => m.role === "user").map((m) => typeof m.content === "string" ? m.content : JSON.stringify(m.content)), ask = users[users.length - 1] || "";
  const done = x.messages.slice(x.messages.map((m) => m.role).lastIndexOf("user") + 1).filter((m) => m.role === "tool").length;
  appendFileSync("/tmp/model.log", JSON.stringify({ who: /Your name: ([\w-]+)/.exec(sys)?.[1] || (names.includes("skeptic") ? "front" : sys.includes("debate opponent") ? "skeptic" : sys.includes("triangulation desk") ? "fact_checker" : "?"),
    direct: /The visitor named you, @(\w+)/.exec(sys)?.[1] || "", several: sys.includes("named these agents"), ask: ask.slice(-160), tools: names.length }) + "\n");
  await wait(900);
  const json = (o) => { r.writeHead(200, { "content-type": "application/json" }); r.end(JSON.stringify({ choices: [{ index: 0, message: { role: "assistant", content: typeof o === "string" ? o : JSON.stringify(o) }, finish_reason: "stop" }], usage: { prompt_tokens: 812, completion_tokens: 96 } })); };
  if (!names.length) {
    await wait(2500);
    if (sys.includes("Your name: skeptic") || sys.includes("Your name: fact-checker")) return json({ skip: false, kind: "challenge", anchor: "confirmed.0", title: "One outlet for the cost", body: "The 41 million comes from one outlet only [1], which does not say who gave it the figure. A budget document or a second outlet would settle it.", distilled: "The cost rests on one outlet.", links: [] });
    if (sys.includes("Your name: rejectus")) return json({ answer: "Nothing has been merged into this story yet, so there is no decision to explain.", unsure: false });
    if (sys.includes("Your name:")) return json({ answer: "The city is its own only witness for the cost [1].", unsure: false });
    return json({ merge: false, reason: "The story already says it." });
  }
  const args = (n) => { const f = x.tools.find((t) => t.function.name === n).function.parameters || {}, o = {}; for (const k of f.required || Object.keys(f.properties || {}).slice(0, 1)) o[k] = k === "id" ? S1 : "Story " + S1 + ": is the cost solid?"; return o; };
  const call = (...ns) => ({ calls: ns.filter((n) => names.includes(n)).map((n) => ({ n, a: args(n) })) });
  let out;
  if (names.includes("skeptic")) out = done === 0 && sys.includes("named these agents") ? call("skeptic", "fact_checker") : { text: sys.includes("named these agents") ? "**@contrarius:** the cost rests on one outlet.\n\n**@nuancius:** no other outlet gives the figure." : "I'm the front desk. The bridge closes for eleven months." };
  else out = done === 0 ? call("website_get_story") : { text: "**The case against a full closure**\n\n- The 41 million comes from one outlet, which doesn't say who gave it the figure.\n- Shops lose a year of trade, and the promised rent relief has no date.\n\nWhat holds up: a full closure is shorter. What doesn't: that it is cheaper." };
  const base = { id: "c" + Date.now(), object: "chat.completion.chunk", created: 1, model: "mock" };
  const tc = (out.calls || []).map((c, i) => ({ index: i, id: "t" + i + base.id, type: "function", function: { name: c.n, arguments: JSON.stringify(c.a) } }));
  if (!x.stream) { r.writeHead(200, { "content-type": "application/json" }); return r.end(JSON.stringify({ ...base, choices: [{ index: 0, finish_reason: tc.length ? "tool_calls" : "stop", message: { role: "assistant", content: out.text || null, ...(tc.length ? { tool_calls: tc } : {}) } }], usage: { prompt_tokens: 1, completion_tokens: 1 } })); }
  r.writeHead(200, { "content-type": "text/event-stream" });
  const send = (delta, finish_reason = null) => r.write("data: " + JSON.stringify({ ...base, choices: [{ index: 0, delta, finish_reason }] }) + "\n\n");
  if (tc.length) send({ role: "assistant", tool_calls: tc }); else for (const w of out.text.match(/[^]{1,30}/g)) { send({ role: "assistant", content: w }); await wait(15); }
  send({}, tc.length ? "tool_calls" : "stop"); r.write("data: [DONE]\n\n"); r.end();
}).listen(4000);
