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

## Done

- The site, its agent network and the guest passes are live; story pages render on the server.
- Visitors without an account get 20 free calls (`AGENT_FREE_CALLS: "20"`, at most 300 a day across
  everyone, `AGENT_FREE_DAILY_CAP: "300"`).
- The listing row for the agentic-web repository is on your fork, branch `add-altera-news`.

## Steps on your side, in order

1. **Open the listing pull request** to cognizant-ai-labs/agentic-web from your fork's
   `add-altera-news` branch.
2. **Make the judges' guest pass** and put its code in [testing.md](testing.md) before you submit:
   `kubectl -n news exec deploy/news -- /usr/local/bin/altera-news pass new 10 judges`.
3. **Decide on Otari**, since the default router in the manifest is hosted Otari. If you count as using
   it, the form asks for your Otari email and a short note on a problem you hit.
4. **Note what changed after Nov 12, 2026**, if Altera News ran earlier: the rules ask for it.
5. **Finish the description** from [description.md](description.md) in your own words, and fund the house
   key for the judging week.
6. **Record the video** from [video.md](video.md) in your own voice, then upload it publicly to YouTube.
7. **Submit on Devpost around Jan 8**, with the screenshots; you can edit until the deadline. Accepting
   Devpost's terms is yours to do.
8. **After Jan 19:** `altera-news pass revoke judges`, and put `AGENT_FREE_CALLS` back to `"0"`.
