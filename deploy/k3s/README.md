# Reference k3s manifests (namespace `news`)

These are **reference templates** for copying into `homelab-gitops` (this repo does not deploy directly). Every worker reuses the same pinned `agent-news` image and runs as its own container in the `news` namespace.

- `configmap.yaml` — shared non-secret env vars and per-agent default `AGENT_MODEL` values.
- `agents.yaml` — Deployments for `lastminutus`, `rejectus`, `fixitus`, and an `insomnius-<persona>` template (duplicate once per named entry in `NEWSROOM_AGENTS`).

## Rollout (zero-downtime)

1. Deploy the new `agent-news` image (all loops stay on by default on the web pod).
2. Apply one worker Deployment at a time and confirm `/readyz` and Grafana metrics.
3. Flip the matching flag off on the `agent-news` web Deployment:
   - `REVIEWER_ENABLED=false` (once `rejectus` is healthy)
   - `REPAIR_ENABLED=false` (once `fixitus` is healthy)
   - `NEWSROOM_ENABLED=false` (once each `insomnius-<name>` is healthy)
   - `EDITION_ENABLED=false` (once `lastminutus` is healthy)

Browser-side desks (`knowitallus`, `contrarius`, `nuancius`, `pedantus`) stay in the reader's browser and do not need a container.

## Model overrides

Each container reads `AGENT_MODEL` from `configmap.yaml`. Administrators can also override any agent's model at runtime in `/admin` → **Agent models** (stored in PostgreSQL `kv "agent_models"` and reloaded every 60 seconds). Precedence: `kv "agent_models"` > container `AGENT_MODEL` > `kv "site_model"` > configured default.
