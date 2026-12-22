# Agent Customs (vendored)

The guard that checks each partner site before Altera News' assistant contacts it:
its fixed rules read the partner's public files, and its runtime locks keep card
numbers, keys and passwords out of requests, block unsafe replies and plant a canary.

- Source: https://github.com/montbaga/agent-customs, `site/customs/` at v1.5.0
  (commit c3f747cbf43caebf5e123f0e4c555dd5cc090008), unchanged.
- License: Apache License 2.0, copyright 2026 Monty Bagati (`LICENSE.md`).
- `SHA256SUMS` pins every file; `tests/customs.test.mjs` fails if one changes.
- Served from this site only (no CDN). `guard.js` installs it with the signed recall
  list off (it would read the author's server) and the AI double-check off (it would
  spend the visitor's tokens). If the guard can't load, partner calls are refused.

To update: copy the release's `site/customs/*.js` and `LICENSE.md` here, run
`sha256sum *.js > SHA256SUMS` in this folder, and read the diff for new network calls.
