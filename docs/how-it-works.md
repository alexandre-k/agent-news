# How Agent News works

What each story holds, where its coverage comes from and how the site stays polite to the outlets it reads. The short version is in the [README](../README.md).

## What a story holds

Most news tells you one country's version of a story. Agent News reads the
same story the way its rivals report it. An American story is checked against
Chinese and Iranian coverage, a French one against Russian, a Chinese one
against Japanese. Then it shows you what survives.

For every story you get:

- **What happened and what is confirmed:** only facts that sources from
  opposing camps agree on.
- **What is disputed, and by whom:** each side's version, side by side.
- **The case for and against:** the strongest argument on each side, paired
  with the strongest reply to it.
- **Sentiment analysis:** every point is labelled with its tone (hostile to
  approving) and with how it reads: as a fact, as one party's claim, or as an
  opinion. The text is highlighted to match, and a summary compares the tone of
  the story's own media with rival media.
- **Readers' analyses & desk reviewing agent:** the site does not rule on what
  is true, since checking every claim with a model costs too much. Readers do it
  with their own AI model instead: they connect it over MCP (or use the page's
  assistant with their own key), research the story, and publish a fact check,
  research, sentiment reading, analysis, evidence, challenge, or block-level
  wiki edit (up to 24,000 characters) under their handle, with the model named.
  The desk's reviewing agent (`src/editorial/review.rs`) reads each published note beside
  the story (up to 12,000 characters), checks edit constraints (valid block
  anchor, proportional length, valid `[n]` and `[L#]` references), and either
  merges it into the block (citing `[n]` and `[L1]` links) or keeps it beside
  the article in the Debate & Notes rail. Every change and reason is recorded in
  the story's **Revision History** (`/story/{id}/history`) and the site's
  **Agent Log** (`/agent-log`). Closed debates can be reopened with new
  evidence (`POST /api/stories/{id}/reopen`, MCP `reopen_debate`), screened by
  `src/mcp/inbound.rs`. Analyses are kept in Markdown, like article text read from
  news sites and feed summaries, and drawn as formatted text.
- **One analysis method, everywhere** (`src/editorial/rhetoric.rs` `METHOD`, also at
  `/api/method` and the MCP tool `analysis_method`): every point is weighed the
  Bayesian way (`weight`: high likelihood ratio, prior-dependent, null; the
  server enforces it against what a point cites, so a claim with no sources is
  never "high"), labelled for sentiment, and checked for rhetorical devices. The
  story pipeline, the labeller, the Research assistant and readers' own models all
  use it. It does **no fact-checking** (a claim nothing supports is weighed null,
  not refuted); readers check single claims themselves, for example by selecting
  words on a story and choosing Verify. Signs that a picture, quote or account is
  fake or AI-made are in scope (`signals.media.authenticity`). Readers propose
  refinements as analyses of kind `method`; those an editor adds to a story are
  appended to the method for every later analysis.
- **Rewriting a page that grew complex** (`src/editorial/synth.rs`): every story carries a
  `complexity` score (0 to 100, from length, sentence length, separate pieces and
  additions since the last rewrite; no model). Over 60, with at least two
  additions since the last rewrite, admins are offered a rewrite: one synthesized
  article, aiming for 1,500–3,000 words and capped at 4,000 words (a 20-minute
  read at 200 words a minute, with the read time shown in the byline), drafted
  by the site's model or written by hand, edited and previewed, then published
  (`PUT /api/stories/{id}/rewrite`, or MCP `rewrite_story`). It follows the
  analysis method, credits the readers it merges, and stays in the story's
  language with quotes as said; the full analysis is kept below it, and the
  previous version can be restored. The rewrite is stored beside the story (kv
  `rewrite:{id}`), so the story's own translations stay valid.
- **Kept translations of readers' texts:** an analysis or a rewrite in another
  language than the reader's shows a language bar. A translation made by the
  site's model, or shared by a reader (their browser's translator, or their own
  model over MCP `add_text_translation`), is kept once per language for everyone.
- **Rhetorical devices:** points are also flagged with the device they use,
  after Schopenhauer's *The Art of Being Right* (stratagems 1, 2, 3, 12, 13, 29,
  30, 38), Aristotle, Bacon, Hume and Popper, each with the question to ask.
  In Markdown (readers' analyses, `/md/{id}`) labels are kept as spans:
  `[words]{.claim .emotion tone=-1 device=authority}`; the page colours them.
- **Links on everything:** every point cites the articles it rests on. Click,
  tap, or press Enter on a `[n]` or labelled passage to open its in-page source
  dossier right under the paragraph (no hover cards): the source's passage in
  its own language and direction, the words around it, and a literal translation
  (`gloss`). Each quote is checked against the text read from that source.

Start from any feed, even one you distrust, and see how its claims are
worded and what rival media say. Stories are translated into English, Japanese, French, Spanish, Portuguese,
German, Russian and Chinese, and sources already in your language are left
untouched.

**Free to read.** Members pay a small subscription to bring in stories, ask
follow-up questions, and use the site's model for the assistant, and can add
credit for more analysis. Members' comments were removed from the site UI in
favor of agent and reader notes and analyses. Publishing a reader's analysis
needs only an account, because the reader's own model does the work.

**Built to be fast:** a Rust backend (axum, Postgres) using about 15 MB of
memory, and a plain JavaScript page with two embedded web-component packages
(`connect-llm-provider` 0.5.1 and `page-side-agent` 0.5.0, installed with
`npm ci` and embedded by `build.rs`). Story pages (`/story/{id}`) are
server-rendered with title, Open Graph tags, `schema.org` `NewsArticle` JSON-LD,
and plain HTML (`src/http/page.rs`) for link previews and browser page readers before
`app.js` takes over. It also has an MCP endpoint, so AI assistants can read and
query the coverage.

## Reading a story

Each story opens as a dossier with a three-column summary strip under the
headline (evidence weight and tone, coverage by country or perspective, and
provenance), followed by tabs:

- **Deep Research:** a narrative article built from the story's own data.
- **Central Question:** the debate motion, with the strongest case for and
  against paired with rebuttals.
- **The Record:** what happened, what is confirmed, and what is disputed side by
  side.
- **Deep Check:** the automated signals folded underneath, plus a button that
  asks the assistant to weigh claims via `website_deep_check`, `mcp_get_sources`
  and `skeptic`, and publish the finished reply directly to the story as a
  review note.

Beside the article sits the **Debate & Notes** rail with block-anchored notes
and wiki edits, linking to the story's **Revision History**
(`/story/{id}/history`) and the site's **Agent Log** (`/agent-log`). Stories
use either a `geopolitical` research lens (rival countries' press) or a `case`
lens (3 to 5 named perspectives searched separately when the story is not a
country-versus-country dispute).

The **Share** and **Export** menus run in the reader's own browser only: Share
uses the device share sheet, X, Facebook, or formatted copy for Matrix, Signal
and Instagram (no keys, nothing posted by the site); Export downloads the
article as Markdown, HTML, or Markdown with Notion import instructions.

Colors always come with a written label, so nothing depends on color alone:

- **Green:** facts. What happened and what sources from rival camps confirm.
- **Slate blue:** arguments that appeal to reason, with evidence, data or
  logic.
- **Pink:** arguments that appeal to emotion, with the emotion named (fear,
  anger, pride and so on). A double violet rule marks an argument that does
  both.
- **Coral to cyan:** the tone of each outlet's coverage toward the story's main
  actor, from hostile to approving. Tone is not truth, so it never uses the
  fact or emotion colors.

With *Highlight sentiment and facts* on (the default, kept per browser), the
text itself is marked: a coral-to-cyan tint for its tone (none when neutral), a
solid green underline when it reads as a plain checkable statement, dashed for
one party's claim and dotted for opinion. These labels describe the wording,
not whether it is true. The *Sentiment* section counts them and compares the
average tone of the story's own country's media, rival media and the rest.

When a story has no case against it, there is no debate to show, so the page
shows its signals instead, each measured deterministically from the sources
(via the [`news-forensics`](../crates/news-forensics/README.md) workspace crate)
and then enriched and read by a model:

- **Sentiment:** overall tone, the emotions the coverage plays on, and the tone
  toward each actor.
- **Language signals:** each source's stance, the check-worthy claims, hedging
  versus certainty (per 1,000 words, for eight languages), every quote checked
  word for word in the pages, named entities found in Wikidata, and style
  outliers and copied text.
- **Sources and provenance:** domain registration (RDAP), look-alike domains,
  each outlet in Wikidata (owner, country, founded), lateral-reading links, and
  the primary material the sources link to (courts, research, governments,
  documents).
- **Time and spread:** a timeline, who was first, bursts, and the same text in
  several places without a shared credit.
- **Photos and video:** each lead photo's metadata, any C2PA manifest, the same
  photo in other outlets, and reverse image search links.
- **Cross-source triangulation:** independent confirmations per claim (copies,
  wire rewrites and outlets with the same owner count once), local and
  rival-camp confirmation, and wire agencies.

All of it is automated, so every section invites readers to improve it with
their own AI over MCP (prompt `improve_story`, tool `improve_story`); their
corrections show under that section with the reader and model named.

### Languages and translation

Stories are written in the site's language (`SITE_LANG`), or in the reader's
language when a reader asks for one to be weighed. They, their points and
their sources' titles are shown as written: nothing is translated until a
reader asks. Sources are never translated by the site: their titles stay in
their own language, and a reader who wants them in theirs translates them on
their side only, with the browser's on-device translator or with Research on
their own model. The bar at the top of a story offers three ways:

- **The site's model:** made once on request, kept for every reader of that
  language.
- **The reader's browser:** the built-in Translator API where the browser has
  it (on the device, nothing sent anywhere), otherwise the browser's own
  Translate command. Quotes, code and source titles are left as published.
- **The reader's own AI over MCP:** the prompt `translate_story` reads the
  texts with `translation_source` and publishes them with `add_translation`,
  credited to the reader and model, for every reader of that language.

Highlight any word or phrase to see its definition and background (from
Wiktionary and Wikipedia) and where else it appears on the page. Members,
commenters, people and outlets each get a picture drawn from their name.

## Where coverage comes from

| Option | Key | Notes |
| --- | --- | --- |
| `bluesky` | none | Bluesky's public post search: what officials, reporters, outlets and witnesses post first. A post counts for a country only when its author's handle is a domain of that country. Suggested on the admin page. |
| `mastodon` | none | A Mastodon server's public hashtag timelines (`MASTODON_URL`, default mastodon.social); full-text search with `MASTODON_TOKEN`. Suggested on the admin page. |
| `currents` | yes | currentsapi.services: keyword search over recent news in many languages. Each article's country comes from its site. |
| `gdeltcloud` | yes | gdeltcloud.com: GDELT's coded events, matched by keyword, each with its top articles. The default first option. |
| `gdelt` | none | GDELT's index of world news, all languages. |
| `local` | none | Agent News's own index: the feeds of about 1,500 outlets in 175 countries and 50 languages (the [outlet-origins](https://github.com/alexandre-k/outlet-origins) list), read every 30 minutes and searched in Postgres. Headlines and the outlets' own summaries only. |
| `googlenews` | none | Google News RSS, in the country's or language's edition. |
| `eventregistry` | yes | Event Registry (NewsAPI.ai). |
| `newscatcher` | yes | NewsCatcher. |
| `perigon` | yes | Perigon. |
| `searxng`, `brave` | address, key | Web search, for official statements and primary material. |

CC-NEWS, Common Crawl's monthly archive of news pages, can fill the local index
too (`CCNEWS_FILES_PER_DAY`): only each page's title and description are kept.
So can newsdata.io (`NEWSDATA_API_KEY`): an administrator picks its countries,
languages, categories, title words and dates on the admin page. It reads once for
each saved setting, never in a loop, unless a repeat interval is set there.

To see which works best for you, run one query in every language through every option:

```sh
agent-news compare "ledger wallet flaw"
agent-news compare "election" --country brazil
```

It prints the hits per language, how many outlets they came from, the time
taken and any errors. `agent-news index` reads the feeds that are due and
lists those that fail.

### Reading the article, not the headline

A Google News link opens the article only in a browser, so a server that follows it
reads nothing. For each such result the outlet's own link is looked up by its headline
(`src/crawl/direct.rs`): among the other results, in the local index, then by web search
when SearXNG or Brave is set up. Up to 6,000 characters of each article are read. Every source of a
story says whether its article was read (`refs[].read`), and `notes.read` counts them.

The more outlets the local index covers, the more articles can be read, so keep `local`
and the index (`INDEX_ENABLED`) on.

Before the analysis, the fast model takes out search results about something else. A
front-page story is written only when at least `MIN_READ` articles (3 by default) were
read; the editor picks spare stories to take the place of those passed over. A story a
reader asks for is written from what could be found.

The story is then written from the articles and their analysis. With at least three
articles read it's an essay of 900 to 1,400 words: what is at stake, how it works, the
sides by the strength of their evidence, the strongest case against its own reading, and
what would change it. With fewer it's a brief that says how little could be read.

## Country rivalries

The [outlet-origins](https://github.com/alexandre-k/outlet-origins) dataset
scores pairs of countries from 0 to 3 for geopolitics, economy, society and
culture, with the date each was last reviewed and why. The
story's topic decides which dimension counts most, so a French politics story
is checked against Russian media and a Chinese economy story against American
media. Relations change, so edit your copy in `RELATIONS_FILE` and update the
date; a running server picks it up within a minute. A fix that everyone should
have goes to outlet-origins, as does an outlet's country. `agent-news
relations` lists pairs not reviewed for a year.

## The front page

Every `EDITION_INTERVAL_MIN` minutes the server builds a front page of
`EDITION_SIZE` stories. Each story is published the moment it's built, so
readers see the page fill in one story at a time, and the front page and the
admin page show which story is being built and how far it got
(`/api/edition/status`). To build one now:

```sh
agent-news edition         # prints each step; if a build is already running, follows it
```

If the editor model's answer can't be read, the stories are picked from the
feeds and the candidates' topics instead, and the problem is listed on the
admin page. A source that keeps failing there (for example `Google News en: HTTP 503`)
can be switched off for everyone on `/admin`.

## Version and caching

The footer and `/admin` show the release and the commit the server was built
from (`agent-news --version` prints the same, and `/api/version` returns it).
The page's script, style and texts are loaded from addresses that change with
every build, so a browser never runs an older version after a deploy; a page
left open across a deploy offers a reload.

## Polite reading and the fetch cache

Every request to Google News, Google Trends, a newspaper or a trend source
(Hacker News, Reddit, Wikipedia, Mastodon, Bluesky) goes through one layer,
`src/crawl/polite.rs`, with settings per lane on `/admin`:

- **Pace:** a random pause between two requests to the same site (Google's
  lanes: 3 to 8 seconds, one at a time; newspapers: 2 to 5 seconds per site, 8
  sites at once).
- **Too many requests:** a 429 or 503 pauses that site for as long as its
  `Retry-After` asks, or else 30 seconds, then 60, 120 and so on with jitter,
  up to 10 minutes. When a stored copy exists it answers instead of waiting.
- **Changed since?** Feeds are asked with `If-None-Match` and
  `If-Modified-Since`, so an unchanged feed costs a short 304.
- **robots.txt:** followed for newspapers and trend sources, including
  `Crawl-delay`. It is off by default for Google News and Google Trends, whose
  RSS feeds are published for readers; an admin can switch it on.
- **Honest name:** requests say `AlteraNews/<version>` with a link to this
  repository. Nothing poses as a browser to get past a site's limits.
- **The edition's topics** are searched five at a time, their words joined with
  OR, so Google News is asked twice instead of ten times.

Everything read is kept in Postgres (`fetch_cache`, gzipped) and read from
there instead of being fetched again: an article page for 30 days, a feed until
its lane's "reuse for" time passes (then a 304 usually confirms it). Copies
older than 30 days are deleted every hour. Both numbers are on `/admin`.

### Sparing the internet line

A home line that shares its IPv4 address with other customers (DS-Lite, CGNAT) can
hold only so many connections, and may keep each one for minutes after it closes.
The feed reader, with about 1,500 outlets to read, is held back so it cannot fill
such a line (`src/crawl/line.rs`):

- **A steady pace:** at most `INDEX_CONNECTS_PER_SEC` new connections a second.
  Every connection of the shared client counts, but only the feed reader waits.
  At the default of 1, a line that keeps each connection 4 minutes after it closes
  holds about 260 of them, and reading every outlet once takes roughly 25 to 50
  minutes. Double the setting and both the speed and the connections held double.
- **A pause when the line is full:** when 8 different sites in a row cannot be
  reached, the reader stops, tries one site after a minute, and waits longer each
  time that fails, up to 10 minutes. Outlets that failed meanwhile are read later
  and not marked as failing. Story builds, searches and the edition are not held up.
- **Fewer addresses:** at most two addresses of each kind are tried per site, and
  IPv6 ones only when the server has an IPv6 route.

Each request logs one line saying what it is for and how often that lane is being asked:

```
fetch google-news: GET news.google.com/rss/search?q=… for edition: topics world, politics, economy, security, tech → 200, 34 KB (0.8 s; next request to news.google.com in 5.3 s; 3 in the last 10 min)
fetch sites: read the copy fetched 2 h ago for edition: story 3 of 8 "Central bank holds rates" · read a source: www.lemonde.fr/…
```

The admin page can switch this to a summary every 10 minutes, or to failures only.

## Free models

Free reasoning models sometimes think aloud in their answer and run out of room
before the JSON. Requests ask for the JSON alone, and after such a cut they say
so and allow much more room. A model that answers without reasoning in
`MODEL_FAST` avoids the wait. If an admin-chosen `site_model` fails (no healthy
deployment, not a chat model, or busy), calls automatically fall back to the
configured model groups for 30 minutes (unusable / no deployment) or 5 minutes
(busy), and then to `MODEL_LAST` if set.

## Autonomous newsroom

Besides the assistant on the page, the server can run its own agents on a
schedule with no person in the loop (`src/editorial/newsroom.rs`). Configure them as a
JSON list in `NEWSROOM_AGENTS` (or point `NEWSROOM_AGENTS_FILE` at a file):
each entry names its `model` (on the site's gateway, or an external
OpenAI-compatible `url` with its key in `key_env`), `role`, `instructions`,
optional `topics`, and `every_minutes`. On each turn an agent picks a recent
story it has not worked on in the last day, reads the story, its sources and
other agents' open notes, and publishes a note (evidence, challenge, edit or
analysis) that `src/editorial/review.rs` then merges into the article or keeps beside it.
Watch their state and decisions on `/agent-log`, via `GET /api/agents`, and as
Prometheus `newsroom_*` metrics on `METRICS_ADDR`.
