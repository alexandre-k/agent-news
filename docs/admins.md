# Adding and managing administrators

There are three ways to grant administrator access in Agent News.

## Option 1: `OWNER_KEY` (simplest for local or single-owner setups)

Set `OWNER_KEY` to a secret of at least 24 characters:

```sh
export OWNER_KEY=$(openssl rand -hex 24)
```

If you use `deploy/local/run.sh`, it generates `OWNER_KEY` and writes it to `deploy/local/.env` on the first run.

1. Start Agent News with `OWNER_KEY` set. On startup, the server ensures the `owner` account is both an admin and a member (`src/auth/access.rs`).
2. Open `/settings` and paste `OWNER_KEY` into the sign-in box.
3. You are signed in immediately as an administrator and a member. Your model calls are paid by `NEWS_HOUSE_KEY` with no billing account required.

`OWNER_KEY` is never sent to the billing service or the model gateway.

## Option 2: First admin via one-time CLI code

When running without `OWNER_KEY` (for example, in production with billing accounts or guest passes), generate a one-time claim code on the server:

```sh
# Directly on the server
agent-news admin code

# Local Docker/cargo helper (deploy/local/)
./deploy/local/run.sh cli admin code

# Kubernetes cluster
kubectl -n news exec deploy/news -- agent-news admin code
```

This prints a single-use code (such as `ABCD-EFGH-JKMN`) valid for **30 minutes**. Only its SHA-256 hash is stored.

1. Sign in on `/settings` using a billing key, account number, or guest pass (`gp_...`).
2. Open `/admin`. When you are signed in as a non-admin, `/admin` renders the Administrator claim form.
3. Enter the code and submit (`POST /api/admin/claim`).

## Option 3: Invite another admin from `/admin`

Once you have at least one administrator:

1. Open `/admin#team`.
2. Click **Invite an admin** (`POST /api/admin/codes`). This generates a one-time code valid for **24 hours**.
3. Send the code to the person you want to promote. They sign in on `/settings`, open `/admin`, and enter the code.

## Listing and removing administrators

From the command line:

```sh
agent-news admin list
agent-news admin remove HANDLE
```

Or with the local helper:

```sh
./deploy/local/run.sh cli admin list
./deploy/local/run.sh cli admin remove HANDLE
```

From the web UI, open `/admin#team` and click **Remove** next to a handle (`DELETE /api/admin/admins/{handle}`).

The **last remaining administrator cannot be removed**.

## What administrators can do

- **Admin console (`/admin`)**: view live model slots, running jobs, unfinished story builds (with **Resume**), recent errors, and recent calls (`GET /api/admin/activity`); switch, reorder, or change the mode of news search backends and languages; configure polite reading and fetch-cache limits; run cross-backend/cross-language search comparisons; manage the admin team.
- **Override the site's model**: in the **Ask the Agent** settings panel, route all site model calls (analysis, planning, translation, rewrites) to one model, or follow whichever model is selected in the assistant (`PUT` / `DELETE /api/admin/model`).
- **Fetch today's news**: pull and build up to three fresh stories for any topic section (`POST /api/topics/{topic}/fetch`).
- **Refresh sources & retry failed countries**: re-search and re-weigh a story (`POST /api/stories/{id}/refresh`, with undo), or retry only countries whose search failed (`POST /api/stories/{id}/countries`).
- **Rewrite complex pages**: draft (streamed), edit, preview, publish, and restore synthesized rewrites (`PUT /api/stories/{id}/rewrite` or MCP `rewrite_story`).
- **Manage reader additions & summaries**: incorporate or remove reader analyses (`POST` / `DELETE /api/analyses/{id}/incorporate`) and replace existing high-likelihood summaries (`POST` / `DELETE /api/stories/{id}/likely`).
