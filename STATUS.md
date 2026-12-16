# Status (2026-12-16)

## Done recently

- One analysis method everywhere (evidence weight, sentiment, Schopenhauer's stratagems), enforced, refined
  by readers; no fact-checking; signs of fake or AI-made media are in scope.
- Story page after `design/article_body/` and `design/color_code/`: highlights, the inspect card, numbered
  source references, a sticky side summary, tables for the record and for where coverage diverges.
- Selecting text: Verify, Refine, "Fake?" in the Research assistant; offer to publish what is worth it.
- Admins: page complexity score and rewrite (drafted live by the site's model, streamed), refresh a story's
  sources, fetch today's news for a section, the site's one model (`PUT /api/admin/model`), activity view
  data (`GET /api/admin/activity`).
- Research assistant: streamed replies, Escape closes it, copy for debugging (a setting), queued guidance
  can be cancelled, the chat and the site's long jobs survive a reload.
- Translations: optional, kept once per language when published; sources never translated by the site.
- Story builds in saved stages (articles, rival articles, then plan, weigh, debate, signals), resumable.
- Merged origin/master (#13: owner key, guest passes, `deploy/local`).

## Open

- Page side of staged builds: show the six stages, `doing`, and a Resume button in the progress cards
  (`GET /api/jobs/{id}` returns `build`), and list unfinished builds (`GET /api/builds`) in Research.
- An Activity panel on the admin page reading `GET /api/admin/activity`.
- README sections for staged builds, the activity view and the site's one model.
- `master` is ahead of origin: not pushed. The 13 remote branches of merged pull requests are not deleted.

## To know

- Migrations: 11 is `builds`, 12 is `passes`. A database made only from upstream's code before this merge
  recorded `passes` as migration 6, where this code has `analyses`: such a database would skip creating
  `analyses`. Build a fresh one, or create `analyses` by hand from migrations 6–10 before migrating.
- The server must be restarted for Rust changes; static files only need a reload.
- `LLM_TIMEOUT_SECS` (300) per call and `LLM_CONCURRENCY` (3) slots; the editor model gets 90 s before
  stories are picked without it.
