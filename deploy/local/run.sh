#!/bin/sh
# Run Altera News on this computer as its owner, with the k3s server's models.
#
#   ./run.sh            first time: makes .env; then: starts the database and the app (cargo)
#   ./run.sh docker     the same, with the app in a container
#   ./run.sh check      asks the model gateway for one short answer
#   ./run.sh cli ...    any server command, e.g. ./run.sh cli pass new 7 judges
#   ./run.sh stop       stops the database (its data is kept)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"

if [ ! -f .env ]; then
  sed -e "s/^SESSION_KEY=.*/SESSION_KEY=$(openssl rand -hex 32)/" \
      -e "s/^OWNER_KEY=.*/OWNER_KEY=$(openssl rand -hex 24)/" env.example > .env
  chmod 600 .env
  echo "Made deploy/local/.env with a new SESSION_KEY and OWNER_KEY."
  echo "Put the model key in NEWS_HOUSE_KEY (see the comment above it), then run ./run.sh again."
  exit 0
fi

load() { set -a; . "$here/.env"; set +a; }
# The settings panel is an npm package (package.json); the build embeds it.
panel() { [ -f "$here/../../node_modules/connect-llm-provider/src/index.js" ] || (cd "$here/../.." && npm ci --ignore-scripts --no-audit --no-fund); }

case "${1:-cargo}" in
  cargo)
    docker compose up -d --wait db
    load
    echo "Altera News: $PUBLIC_URL  (sign in under Settings with OWNER_KEY from deploy/local/.env)"
    panel && cd ../.. && exec cargo run --release -- serve ;;
  docker)
    docker compose --profile docker up --build ;;
  check)
    load
    if [ -z "${NEWS_HOUSE_KEY:-}" ]; then echo "NEWS_HOUSE_KEY is empty in deploy/local/.env"; exit 1; fi
    curl -fsS -m 60 "$LLM_URL/v1/chat/completions" \
      -H "Authorization: Bearer $NEWS_HOUSE_KEY" -H 'Content-Type: application/json' \
      -d "{\"model\":\"$MODEL_FAST\",\"max_tokens\":8,\"messages\":[{\"role\":\"user\",\"content\":\"Say ok.\"}]}" \
      && echo && echo "The gateway answered with $MODEL_FAST."
    ;;
  cli)
    shift
    docker compose up -d --wait db
    load
    panel && cd ../.. && exec cargo run --release -- "$@" ;;
  stop)
    docker compose --profile docker down ;;
  *)
    sed -n '2,9p' "$0"; exit 1 ;;
esac
