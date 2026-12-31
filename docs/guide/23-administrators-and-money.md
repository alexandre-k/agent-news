# 23. Administrators, members and what things cost

This chapter is about people: who may change the site, who may use its model, and who pays for that. None of it concerns an agent that only reads.

## Becoming an administrator

**With the owner's key.** Set `OWNER_KEY` to a secret of at least 24 characters, for example from `openssl rand -hex 24`. Whoever pastes it into the sign-in field under *Settings* is the owner: administrator and member, with the site's own key paying for the model.

**With a one-time code**, when there is no owner's key. Sign in under *Settings* with an account or a guest pass. Then run this on the server, and enter the code at `/admin` within 30 minutes:

```sh
agent-news admin code
kubectl -n news exec deploy/news -- agent-news admin code    # the same, in a cluster
```

**By invitation.** An administrator opens `/admin#team` and presses *Invite an admin*. That code works for 24 hours.

`agent-news admin list` and `agent-news admin remove HANDLE` manage the list from the server. The last administrator can't be removed.

## What administrators can do

- **Stop the site's agents**, all with one button at the top of `/admin`, and start them again: the front page, the newsroom, the reviewing agent and the repair desk. What one is doing is finished first. Readers can still read, ask and write, within their limits; their notes wait for the reviewer.
- **Choose the sources** for everyone: which are asked, in which order, how results combine, in which languages. A change takes effect within a minute.
- **Fetch today's news** of one topic: up to three stories are found and built.
- **Refresh a story** that has too few sources or none from the other side. The new version replaces the old only if it is better sourced, and the old one can be restored.
- **Put notes into a story**, or take them out.
- **Rewrite a page** that grew too long. The model drafts, you edit and publish. Your text is then yours: the repair desk leaves it alone.
- **Choose the model** for all of the site's work, for example when a free one runs out.
- **See what is going on**: running jobs, each call to a model, the last errors, unfinished builds with a *Resume* button.
- **Claim tips** received in ecash (Chapter 12).

## Who pays for the model

Reading costs next to nothing. What costs is the time of a language model.

| Who asks | Who pays |
| --- | --- |
| Reading, searching, checking a claim | Nobody: no model is called |
| Notes, translations and corrections made with a reader's own model | The reader, with their own model |
| The front page, the reviewing agent, the newsroom, the repair desk, translations by the site | The site's key |
| Questions and stories by a member | The site's key up to a monthly allowance, then the member's own credit |
| The same, by a guest pass | The site's key. While payments are tested, only up to the allowance |
| The same, by anyone without an account | The site's key. While payments are tested, a payment past the free share (Chapter 9) |
| The assistant, for a member | The site's key up to a monthly allowance, then the member's own credit |
| The assistant, with a visitor's own provider | The visitor |

**The site's key**, `NEWS_HOUSE_KEY`, is a key for a model server. If that server bills by use, the money you put behind this key is the hard limit of what the site can spend. Without a key the site is read-only.

## Membership

With a billing service connected through `BILLING_URL`, people can become members: 4 dollars a month or 40 a year by default. Each month includes 30 new stories, 200 questions and 300 calls of the assistant. A story or question that fails is given back. After that, calls are charged to the member's own credit.

Two answers tell a program what is missing: `funds` means that the credit is used up, and comes with a link to add more. `scope` means that the key isn't allowed to do this.

## Guest passes

A guest pass makes someone a member for up to 366 days with no billing at all: a tester, a judge, a friend.

```sh
agent-news pass new 7 "Sam"       # prints the code once
agent-news pass list
agent-news pass revoke "Sam"
```

They paste the code into the sign-in field, or send it from a program as `Authorization: Bearer gp_…`. Only a hash of the code is stored, so nobody can look it up later.

## Visitors without an account

Two settings decide what someone on the page can do without signing in:

- `VISITOR_AGENTS`, on by default, lets a visitor send an answer of the assistant as a note, and add a story when the assistant runs on their own provider.
- `AGENT_FREE_CALLS` and `AGENT_FREE_DAILY_CAP` give visitors some calls of the assistant on the site's key: so many a day for each, and so many for all together. Both are 0 by default, which means none.
