# The public files, with the CORS header the spec needs
# Local runs are plain http; for the deployed site: SITE=https://your.domain ./test_specs.sh
export SITE=${SITE:-http://localhost:8080}
curl -sI ${SITE}/agent/agent-manifest.json | grep -i access-control
curl -s  ${SITE}/agent/agent-manifest.json | jq '.networks[0], .llm_router'
curl -s  ${SITE}/.well-known/nsdeploy.json | jq .

# The site's model route refuses other origins (expect 403 and a plain sentence)
curl -s -X POST ${SITE}/agent/llm/v1/chat/completions \
  -H 'content-type: application/json' -H 'origin: https://example.org' \
  -d '{"model":"x","messages":[{"role":"user","content":"hi"}]}'
echo

# How another site's browser sees Altera (from an agentic-web checkout, Node 22+)
node ./tools/agentify/scripts/check_partner.mjs ${SITE}/agent/altera_news
