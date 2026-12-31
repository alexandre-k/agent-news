set -e
mkdir -p /tmp/out && chmod 777 /tmp/out
docker run -d --name loki --network host grafana/loki:3.5.0 >/dev/null
docker run -d --name col --network host -v $PWD/e2e/col.yaml:/c.yaml -v /tmp/out:/out otel/opentelemetry-collector-contrib:0.130.0 --config /c.yaml >/dev/null
docker run -d --name prom --network host -v $PWD/e2e/prom.yml:/p.yml prom/prometheus:v3.5.0 --config.file=/p.yml --web.listen-address=:9099 >/dev/null
docker run -d --name graf --network host -e GF_AUTH_ANONYMOUS_ENABLED=true -e GF_AUTH_ANONYMOUS_ORG_ROLE=Admin -v $PWD/e2e/graf/ds:/etc/grafana/provisioning/datasources -v $PWD/e2e/graf/dash:/etc/grafana/provisioning/dashboards -v $PWD/deploy/monitoring:/dash grafana/grafana:12.1.0 >/dev/null
node e2e/llm.mjs > /tmp/llm.log 2>&1 &
export DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/news LISTEN_ADDR=127.0.0.1:8080 PUBLIC_URL=http://localhost:8080 LLM_URL=http://127.0.0.1:4000 NEWS_HOUSE_KEY=house-key-for-test MODEL_FAST=fast MODEL_ANALYSIS=smart MODEL_TRANSLATE=smart LLM_TIMEOUT_SECS=5
export SESSION_KEY=$(openssl rand -hex 32)
export BOT_GATE=off
export EDITION_ENABLED=false INDEX_ENABLED=false TRENDS_ENABLED=false REPAIRS_PER_DAY=0 METRICS_ADDR=127.0.0.1:9090 LOG_FORMAT=json OWNER_KEY=owner-key-for-this-test-only-123456
export OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:4318 OTEL_SCOPE=agents OTEL_CAPTURE_PROMPTS=full GRAFANA_URL=http://localhost:3000
export NEWSROOM_AGENTS='[{"name":"skeptic","model":"good","role":"skeptic"},{"name":"fact-checker","model":"prose","role":"fact-checker"},{"name":"science-desk","model":"slow","role":"science desk"},{"name":"quiet","model":"quiet","role":"reader"}]'
nohup ./target/debug/agent-news > /tmp/server.log 2>&1 &
for i in $(seq 60); do curl -sf localhost:8080/readyz >/dev/null && break; sleep 1; done
node e2e/seed.mjs > /tmp/seed.sql
docker run --rm -i --network host -e PGPASSWORD=postgres postgres:19-alpine psql -q -v ON_ERROR_STOP=1 -h 127.0.0.1 -U postgres news < /tmp/seed.sql
curl -s -o /dev/null -w '%{http_code}\n' -A LEAKTEST-browser localhost:8080/api/stories/none
