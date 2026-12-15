# Open Agentic Web Challenge

What is left to enter Altera News in the [Open Agentic Web Challenge](https://cognizant-agenticweb.devpost.com/),
and what is ready for it in this repository. Submissions close **Jan 12, 2027 at 1:00 Tokyo time**
(Jan 11, 8:00 Pacific). Judging runs until **Jan 19, 2027 at 10:00 Tokyo time**, and the site must stay
free and fully usable until then.

| File | What it is |
| --- | --- |
| [description.md](description.md) | A draft of the Devpost text description, in English. |
| [testing.md](testing.md) | Instructions for the judges, with a guest pass. |
| [video.md](video.md) | A script for the video, under two minutes, and the screenshots to take. |

## Ready in this repository

- **Run it locally as the owner** (`deploy/local/`): PostgreSQL in a container, the app from cargo or a
  container, and the models from the k3s server's llm-gateway on the LAN. No billing is needed: the
  owner key signs you in as admin and member, and the house key pays. See the main README.
- **Guest passes** for judges and testers: `altera-news pass new DAYS LABEL` prints a code that signs
  in as a member until it expires, paid by the house key within the members' allowance. It works on
  the live site too, next to billing. `pass list` and `pass revoke LABEL` manage them.
- **A daily limit for the free assistant:** `AGENT_FREE_DAILY_CAP` bounds the house key's spending
  when `AGENT_FREE_CALLS` lets visitors without an account use the assistant.

## Steps on your side, in order

1. **Check you can enter**, then register on Devpost. Accepting its terms is yours to do.
2. **Review and merge this branch**, then point `services/news/ALTERA_REF` in homelab-gitops at the
   merge commit. The new migration (guest passes) runs by itself when the pod starts.
3. **Check the live agent files** from outside the homelab:
   ```sh
   for p in /agent/agent-manifest.json /agent/altera_news.network.json /.well-known/nsdeploy.json; do
     curl -sI "https://news.packetwraith.site$p" | grep -iE '^(HTTP|access-control-allow-origin|content-type)'
   done
   ```
   Each should answer 200 with `access-control-allow-origin: *`.
4. **Run the conformance checks** (`node tools/agentify/scripts/build_network.mjs static/agent/altera_news.hocon
   --manifest static/agent/agent-manifest.json --check`, then upstream's latest checker scripts and the
   official validation script when it is published), and walk through the spec's browser checks.
5. **Make judging free, from Jan 11 to Jan 19.** Two ways, best together:
   - Make a guest pass for the judges and put its code in [testing.md](testing.md) before you submit:
     `kubectl -n news exec deploy/news -- /usr/local/bin/altera-news pass new 10 judges`.
   - Let visitors without an account try the assistant: in `apps/news/configmap.yaml`, set
     `AGENT_FREE_CALLS: "20"` and `AGENT_FREE_DAILY_CAP: "400"` (or numbers you are comfortable paying
     for), and fund the house key for the week.
6. **Decide on Otari**, since the default router in the manifest is hosted Otari. If you count as using
   it, the form asks for your Otari email and a short note on a problem you hit.
7. **Note what changed after Nov 12, 2026**, if Altera News ran earlier: the rules ask for it.
8. **Finish the description** from [description.md](description.md), take the screenshots and record the
   video from [video.md](video.md) in your own voice, then upload it publicly to YouTube.
9. **Submit a few days early** (about Jan 8); you can edit until the deadline.
10. **Optional, public:** list the site on the agentic-web repository's list of agentic websites and in the
    NANDA Index.
11. **After Jan 19:** `altera-news pass revoke judges`, and put `AGENT_FREE_CALLS` back to `"0"`.
