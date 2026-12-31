const now = Math.floor(Date.now() / 1000);
const p = (text, refs = [1]) => ({ text, refs });
const mk = (id, title, topic) => ({ id, title, dek: "The city says the bridge closes for eleven months.", topic, lang: "en", created: now, question: "Should the bridge close fully?", narrative: [p("The harbour bridge closes on 4 January for repairs, the city said.")],
  happened: [p("The council voted 9 to 4 for a full closure.")], confirmed: [p("The work costs 41 million.")], disputed: [], caseFor: [{ ...p("A full closure is shorter."), rebuttal: p("It is shorter only on paper.") }], caseAgainst: [], perspectives: [], unknowns: [],
  refs: [{ title: "Report", url: "https://example.org/1", domain: "example.org", outlet: "Outlet 1", country: "japan", excerpt: "SECRET-ARTICLE-TEXT the work costs 41 million." }], tone: 0 });
for (const s of [mk("harbour-bridge", "Harbour bridge to close for eleven months", "society")])
  console.log(`INSERT INTO stories (id,kind,topic,trend,skey,title,data,sig,created,kept_until) VALUES ('${s.id}','edition','${s.topic}','','${s.id}','${s.title}',$j$${JSON.stringify(s)}$j$,'x',${now},${now + 1e7});`);
