import http from "node:http";
http.createServer(async (q, r) => {
  let b = ""; for await (const c of q) b += c;
  if (!q.url.includes("completions")) { r.writeHead(200, { "content-type": "application/json" }); return r.end('{"data":[]}'); }
  const x = JSON.parse(b), sys = x.messages[0].content;
  console.log(new Date().toISOString(), x.model, sys.slice(0, 80));
  const say = (t) => { r.writeHead(200, { "content-type": "application/json" }); r.end(JSON.stringify({ choices: [{ message: { content: t }, finish_reason: "stop" }], usage: { prompt_tokens: 812, completion_tokens: 96 } })); };
  await new Promise((d) => setTimeout(d, 700));
  if (x.model === "slow") return setTimeout(() => say("{}"), 60000);
  if (x.model === "prose") return say("I looked at the story and it seems fine to me overall.");
  if (x.model === "quiet") return say('{"skip": true, "why": "The other notes already say it."}');
  if (x.model === "good") return say(JSON.stringify({ skip: false, kind: "analysis", anchor: "confirmed.0", title: "One source for the cost", body: "The 41 million comes from one outlet only, which does not say who gave it the figure. A second source would settle it.", distilled: "The cost rests on one outlet.", links: [] }));
  say(JSON.stringify({ merge: false, reason: "The story already says that one outlet gave the figure." }));
}).listen(4000);
