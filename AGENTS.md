# Working on Agent News (for coding agents)

Read ARCHITECTURE.md for how the parts fit and STATUS.md for what is done and what is open.

## Rules

- Do not commit, push, deploy, reconcile Flux or touch secrets unless the owner asks for that change.
  A push to `master` that passes CI deploys the live site (`deploy` job in `.github/workflows/ci.yaml`).
- Keys are secrets: send them only in headers to their own service, mask them in logs, never print them.
  `key.txt` holds a gateway key: never print or commit it.
- No automatic fact-checking. Every analysis follows the one method in `src/editorial/rhetoric.rs` (evidence weight,
  sentiment, rhetoric); readers refine it, the code enforces it.
- Sources are shown as published, in their own language. Translation is optional and done on the reader's
  side (their model or the browser); a translation someone published is kept once per language.
- User-facing text is plain English, then translated into all 8 languages in `static/i18n/`.
- Migrations: append to `MIGRATIONS` in `src/storage/migrations.rs`, never insert in the middle; make them safe to rerun
  where you can (`IF NOT EXISTS`). The owner runs them (`cargo run -- migrate`, or at server start).
- Identity & payments: never identify users or bind payment claims by IP address. Use the signed-in subject (`user:{sub}`),
  the local agent's WebCrypto ECDSA P-256 keypair (`X-Agent-Key` / `X-Agent-Proof`), or the signed `an_agent` cookie fallback
  on plain HTTP. Keep `cashu_callbacks` in PostgreSQL, bind status/claims to `caller_id` + `X-Cashu-Status-Token`, and keep
  raw backend errors out of HTTP responses.

## Build and test

```sh
# Rust (this machine needs the bfd linker and no wrapper)
# Run clippy both without --tests (catches unused imports in non-test builds) and with --all-targets (checks tests too)
RUSTC_WRAPPER= RUSTFLAGS="-C link-arg=-fuse-ld=bfd" CARGO_INCREMENTAL=0 cargo clippy --workspace -- -D warnings
RUSTC_WRAPPER= RUSTFLAGS="-C link-arg=-fuse-ld=bfd" CARGO_INCREMENTAL=0 cargo clippy --workspace --all-targets -- -D warnings
RUSTC_WRAPPER= RUSTFLAGS="-C link-arg=-fuse-ld=bfd" CARGO_INCREMENTAL=0 cargo test --workspace
# JavaScript: syntax check and tests (bun is at ~/.bun/bin/bun)
~/.bun/bin/bun build --no-bundle static/app.js > /dev/null
~/.bun/bin/bun build --no-bundle static/agent/runtime/ui.js > /dev/null
~/.bun/bin/bun test tests/
# The agent network, after editing static/agent/agent_news.hocon or agent-manifest.json
# (node runs in the toolbox "toolbox-network"); the manifest's sample_queries must match the HOCON's
toolbox run -c toolbox-network node tools/agentify/scripts/build_network.mjs static/agent/agent_news.hocon \
  --manifest static/agent/agent-manifest.json --check
```

Check that every i18n key used exists in all languages with the same placeholders:

```sh
python3 - <<'EOF'
import json, re
R = 'static/i18n/'; base = json.load(open(R + 'en.json'))
txt = open('static/app.js').read() + open('static/index.html').read()
used = set(re.findall(r't\("([a-z]+\.[\w.]+)"', txt)) | set(re.findall(r'data-t="([\w.]+)"', txt))
print('missing:', sorted(k for k in used if k not in base and not k.endswith('.')))
for l in ['de', 'es', 'fr', 'ja', 'pt', 'ru', 'zh']:
    d = json.load(open(R + l + '.json'))
    print(l, [k for k in base if k not in d or set(re.findall(r'\{\w+\}', base[k])) != set(re.findall(r'\{\w+\}', d[k]))][:5])
EOF
```

## Running it

- The ⚙ Assistant settings panel is the npm package `connect-llm-provider`
  (https://github.com/alexandre-k/connect-llm-provider), installed from the root `package.json`
  and served as `/agent/connect-llm-provider/*.js` (`build.rs` embeds it). Run `npm ci` once before
  `cargo build` or `cargo test`; the Docker build, CI and `deploy/local/run.sh` run it themselves.
  To move to a new version: `npm install connect-llm-provider@0.2.0 --save-exact`.

- The owner runs the server with `./run.sh` (inside the toolbox `toolbox-network`) at
  `http://192.168.8.176:8080`: plain http, so `navigator.clipboard` and other secure-context APIs fail there
  (`copy()` in app.js falls back).
- The database is a port-forward to 15432 (`forward.sh`). Locally without the cluster: `deploy/local/run.sh`.
- Models come from a LiteLLM gateway; the free reasoning model (`openrouter/free`) thinks aloud in its answer
  and replies are capped near 4096 tokens unless more is asked for.

## Checking the page without the real server

Serve `static/` with a small Bun mock of the API (fake stories under `/api/stories/{id}`, the strict CSP
header) and drive headless Chrome over CDP
(`~/.cache/ms-playwright/chromium_headless_shell-*/chrome-headless-shell`): navigate, evaluate, take
screenshots at desktop and phone widths, in dark and light. Use `--lang=en-US`, or the page renders in
another language without its fonts.

## Conventions

- Rust: module doc (`//!`) says what a file does; functions say why in one line. Errors to the page are
  `err(StatusCode, "code", "plain message")`; the page explains codes in `err.*` i18n keys.
- Long work runs in `tokio::spawn` with a job (`jobs` table, `GET /api/jobs/{id}`); story builds also have a
  `builds` record. Label work with `polite::why("job {id} · …")` so logs and the activity view name it.
- JS: build DOM with `el(tag, attrs, ...kids)`, never `innerHTML` with data; buttons carry `data-icon`.
