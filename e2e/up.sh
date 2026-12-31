set -e
: "${PG:=postgres://postgres:postgres@127.0.0.1:5432/news}"
node e2e/llm.mjs > /tmp/llm.log 2>&1 &
export DATABASE_URL=$PG LISTEN_ADDR=127.0.0.1:8080 PUBLIC_URL=http://localhost:8080 LLM_URL=http://127.0.0.1:4000 NEWS_HOUSE_KEY=house-key-for-test MODEL_FAST=fast MODEL_ANALYSIS=smart MODEL_TRANSLATE=smart LLM_TIMEOUT_SECS=20
export SESSION_KEY=$(openssl rand -hex 32) BOT_GATE=off AGENT_FREE_CALLS=200 AGENT_FREE_DAILY_CAP=1000
export EDITION_ENABLED=false INDEX_ENABLED=false TRENDS_ENABLED=false REPAIRS_PER_DAY=0 METRICS_ADDR=127.0.0.1:9090 LOG_FORMAT=json OWNER_KEY=owner-key-for-this-test-only-123456
export NEWSROOM_AGENTS='[{"name":"skeptic","model":"good","role":"skeptic","every_minutes":600},{"name":"fact-checker","model":"good","role":"triangulation","every_minutes":600}]'
nohup ./target/debug/agent-news > /tmp/server.log 2>&1 &
for i in $(seq 40); do curl -sf localhost:8080/readyz >/dev/null && break; sleep 0.5; done
node e2e/seed.mjs > /tmp/seed.sql
psql -q -v ON_ERROR_STOP=1 "$PG" < /tmp/seed.sql
