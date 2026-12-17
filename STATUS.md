# Status (2026-12-16)

## Done recently

- One analysis method everywhere (evidence weight, sentiment, Schopenhauer's stratagems), enforced, refined
  by readers; no fact-checking; signs of fake or AI-made media are in scope.
- Story page after `design/article_body/` and `design/color_code/`: highlights, the inspect card, numbered
  source references, a sticky side summary, tables for the record and for where coverage diverges.
- Selecting text: Verify, Refine, "Fake?" in the Research assistant; offer to publish what is worth it.
- Admins: page complexity score and rewrite (drafted live by the site's model, streamed), refresh a story's
  sources, fetch today's news for a section, the site's one model (`PUT /api/admin/model`, optionally
  following the assistant's model), the Activity panel (`GET /api/admin/activity`).
- Research assistant: streamed replies, Escape closes it, copy for debugging (a setting), queued guidance
  can be cancelled, the chat and the site's long jobs survive a reload.
  A question asked before a model is set up, or cut off by a reload ("Save and start" reloads), is kept and
  shown as "Not answered yet" with Continue; what is typed or prefilled in the box is kept too.
- Translations: optional, kept once per language when published; sources never translated by the site.
- Story builds in saved stages (articles, rival articles, plan, more sources, then weigh, debate, signals),
  saved every few pages, each country's search noted and the failed ones retried alone; shown stage by
  stage with what each is doing, resumable from the progress card, the Research panel or the Activity panel.
- Merged origin/master (#13: owner key, guest passes, `deploy/local`).

- Multilanguage analysis: quotes keep their source's language, a literal translation (`gloss`) and the words
  around them; every cited sentence opens them (hover, or tap on a phone). Translations can be partial and
  are finished later with only what is missing. The Research assistant uses the site's MCP tools by default.
- Story page after `design/overall_analysis`: summary strip, centred column, in-page source dossiers (no
  hover cards), the high-likelihood summary (made with the reader's own model; admins refresh it).
- Settings after `design/settings`: title row, admin card (admins only; the admin-code form is on /admin),
  two-column membership card, site and coverage; no MCP section (the Research panel lists the tools).
  The top bar's language picker shows a drawn flag.
- The top bar's Research button is "Explore & discuss"; "Discuss a story" (find and weigh a story) is a
  form in that panel, opened from its suggestions, a trend or a feed. No separate button.
- Logs use levels (see `src/telemetry.rs`): failures are ERROR, polled requests TRACE, so `LOG_LEVEL=debug`
  shows the steps without the admin console's polling.
- Assistant settings after `design/assistant_settings`: two cards (the built-in helper, "For members" to
  others; or your own AI endpoint with saved profiles, endpoint, model, key, nickname and Test & save, which
  tries the endpoint's /models before saving), then Advanced & developer tools (instructions, clear chats,
  Developer, the MCP example). The runtime renders it bare in `[data-ns-slot=settings][data-ns-bare]`.
- High-likelihood summary: one per story and language (`likely:{id}:{lang}`), written in the language chosen at the top, kept
  LIKELY_KEEP_DAYS (30); older ones under `likely:{id}` count for the story's language until replaced.
- Research lens: the plan now runs at stage 2 and picks `lens` geopolitical (rival countries' press, as before) or case
  (3 to 5 perspectives the model names for this case, each with its own news and web search; no rival countries, no
  language sweep). Stories keep `lens`, `angles` and each ref's `angle`; the strip shows sentiment by perspective.
- Admin console after `design/admin_settings`: live switch, four status cards (model slots, jobs, edition,
  article store), four tabs kept in the address (#sources, #reading, #team), source registry with switches.

## Open

- Nothing started is left half done. Ideas: show the live model call (from the activity view) inside a
  reader's own progress card; let an admin cancel a running job.

## To know

- Migrations: 11 is `builds`, 12 is `passes`, 13 lets translations be `partial`. A database made only from upstream's code before this merge
  recorded `passes` as migration 6, where this code has `analyses`: such a database would skip creating
  `analyses`. Build a fresh one, or create `analyses` by hand from migrations 6–10 before migrating.
- The server must be restarted for Rust changes; static files only need a reload.
- `LLM_TIMEOUT_SECS` (300) per call and `LLM_CONCURRENCY` (3) slots; the editor model gets 90 s before
  stories are picked without it.
