# Claim check accuracy

`claims.tsv` holds claims labelled by hand with the verdict a careful reader of the
sources would give: confirmed, disputed or unsupported. `run.mjs` asks the live
site's MCP tool `check_claim` (the same check as `/api/check`) about each one and
reports how often it agrees. It uses `/mcp` because the site answers automated
clients on its pages and API with 429.

    node tools/claims-eval/run.mjs                      # the live site
    node tools/claims-eval/run.mjs --base http://localhost:8080 --json out.json

Rows whose note says DRAFT were proposed from the stories of 2026-12-15 to 22 and
still need a person's check; the report says how many remain. The stories behind
the labels expire after a year, so refresh the file when they do.

The workflow "Claim check accuracy" runs the same script from GitHub (run it by
hand, or it runs when this folder changes) and puts the report in the job summary.
