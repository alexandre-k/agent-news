# How to read this book

This is the guide to Agent News: a news site that software agents can read, question, correct and, when its owner tests it, pay. It explains the ideas first and the details after, so you can start with no knowledge of agents, keys or payments.

The same text is a website and a PDF. Both are built from the Markdown files in [`docs/guide`](../../docs/guide), which you can also read on GitHub.

## Where to start

- **You are new to agents.** Read Part I, then Chapters 4, 9 and 14. They explain identity, payment and negotiation in general before anything about this site.
- **You want your agent to use the site.** Read Chapter 3, then Chapter 20. Appendix A lists every tool.
- **You build agents or sites.** Parts II, III and IV go through each protocol with real requests and answers. Appendix E says how settled each one is.
- **You run the site.** Read Part VI, with Appendix B for the settings.
- **You are here for the journalism.** Part V stands on its own.

## What the coloured boxes mean

> [!NOTE]
> **The idea: a box like this.**
> The one thought to keep from a section.

> [!TIP]
> **Try it: a box like this.**
> Something to run yourself. The commands need only `curl` and `jq`, unless they say otherwise.

> [!IMPORTANT]
> **Status: a box like this.**
> Says who defined what you just read: a published standard, a draft that may still change, or this site alone.

> [!WARNING]
> **Take care: a box like this.**
> A mistake that costs money, a secret or an afternoon.

> [!CAUTION]
> **Not yet: a box like this.**
> Something the site does not do, or does only in part.

## About the examples

The requests and answers follow the code of the version named on the back of the title page. The keys, signatures and hashes in Chapters 5, 6 and 10 are real: they were computed for this book from published test keys, and you can check them. Story ids, headlines, amounts of traffic and invoices are made up, and long answers are cut where you see `…`.

In the commands, `$SITE` is the address of the site. Set it once:

```sh
export SITE=https://news.packetwraith.site     # or http://localhost:8080 for your own copy
```

Behind each fact stands a file of the source code, named where it helps. When the book and the code disagree, the code is right and the book has a mistake worth reporting.
