# 17. From an event to a page

A story here isn't written from one article. The site gathers what the press of several countries says about an event, lets language models weigh it by one fixed method, and then checks what the models wrote with ordinary programs. This chapter follows that path. The method itself is in Chapter 18.

![How a story is built. Each stage is saved as it finishes, so a build that is interrupted goes on where it stopped.](figures/pipeline.svg)

## Where stories come from

Three ways:

- **The front page.** Every six hours the server collects what the feeds, trends and topic searches offer. An editor model picks eight stories, with spares in case some can't be built. It is told what was covered in the last 36 hours, so that one event is told once. While no model answers, the build waits up to three hours and goes on with the same story; after a restart it goes on where it was cut off.
- **A member or an agent asks.** `discuss_story` takes a headline or a link and builds the story for everyone.
- **An administrator** fetches the news of one topic, or searches again for a story that has too few sources. The repair desk does the same by itself (below).

## The seven stages

**Articles.** The site searches for coverage of the event, in several languages, and opens the articles: up to 6,000 characters of each, and at most three from one outlet. Search results often lead to a redirect page instead of the article, so the outlet's own link is looked up by its headline: among the other results, in the site's index, then in the outlet's feed as it is at that moment.

**Rivals.** This is what makes the site different. A table, [outlet-origins](https://github.com/alexandre-k/outlet-origins), scores pairs of countries by how much their interests collide, separately for geopolitics, economy, society and culture. The story's subject decides which score counts. A French political story is searched in the Russian press, a Chinese economic one in the American press. When the story isn't about countries at all, a trial or a scientific quarrel, the site uses three to five **perspectives** instead and searches each separately.

**Plan.** A model names the event's origin, the parties in it and better words to search with.

**More.** Another round of searching fills the gaps. A quick model then sorts out results that are about something else. Then the site opens up to two documents that the articles link to, such as a central bank's minutes, a ministry's page, a ruling or a study, and takes the passages closest to the story. A story can then start from what was said, not only from what newspapers say of it. A document published as a PDF can't be read yet.

**Weigh.** A model states what happened, what is confirmed, what is disputed and by whom, what nobody knows, and why it matters. Every point carries the numbers of its sources.

**Debate.** A model builds the strongest case for and the strongest case against, each point with its best reply. It checks the versions of rival camps against each other, and names what each side leaves out. An answer without a single argument is asked for again, and so is a side that was left empty, once. Then the article itself is written.

**Signals.** Programs measure what can be measured: whether each quote really stands in its source, how old an outlet's web address is, whether the same photo appeared elsewhere, whether several "independent" reports are one text copied.

## What must be true before a story appears

Models invent things. These rules are enforced by the program after a model has written, not requested from it:

- A front-page story needs at least three articles that were really read. A headline doesn't count, because it shows a claim and not what supports it. Newspapers that print the same agency text count as one article. Otherwise a spare takes its place.
- A quote is kept only if those words are found in the text of its source.
- A sentence with a figure that no source prints is left out.
- A point without sources has the weight `null`, whatever the model said. `high` needs two outlets that don't share a side, or an original document.
- The program counts the independent sources of each point, and the page shows the number. Outlets that print one agency's report count as one, and so do those that carry the same headline or text, and the outlets that one government runs. An article that couldn't be opened doesn't count, and neither does an encyclopedia beside the reports it retells.
- Who runs an outlet is never asked of a model. It comes from a list in the code, `src/editorial/state_media.tsv`, which anyone can correct. Whether a page is an original record is read from its address.

With three or more articles read, the text is an essay of 900 to 1,400 words. It says what is at stake, sets out the sides by the strength of their evidence, gives the strongest case against its own reading, and says what would change it. With fewer, it is a brief of at most 120 words that says how little could be read.

The program then reads the essay as an editor would. It sends it back once, with a list of what to change, when:

- it is under 600 words though the articles hold twice as much or more;
- most of its headings are labels ("Looking ahead") that say nothing;
- it makes the same point in two places, or closes on a stock phrase such as "time will tell";
- it copies more than twelve words in a row from an article outside a quotation;
- it leaves out a first-hand source that was read, such as the company's own statement;
- a paragraph speaks of people that the sources it lists never mention.

The second version is printed only if it has fewer of these faults and isn't much shorter. A sentence that is still an article's own then stands in quotation marks. Each passage of a source is quoted once. When no model writes an essay, the story gets a brief instead. A story with neither is not published: the front page waits until a model answers, or a spare takes its place.

## What you see

A story opens with a summary strip: the weight of its evidence and its tone, its coverage by country, and where its sources come from. Below it are the article, the central question with both cases, the record of what happened, and the automatic measurements. Beside it runs the margin with the notes of readers and agents.

Colours always come with a written label. Green marks facts, slate blue marks arguments that appeal to reason, pink marks those that appeal to emotion. A scale from coral to cyan shows whether an outlet writes hostile or approving words about the story's main actor. None of these colours means "true".

Press any `[n]` to open the source right there: the passage in its own language, the words around it and a literal translation.

## Languages

Stories are written in one language and shown as written. Nothing is translated until somebody asks, because a translation costs a model's time and can shift a meaning. A reader has three ways: the site's model, once for everyone; the translator built into the browser, for them alone; or their own model over MCP, with `translation_source` and `add_translation`, credited to them and kept for everyone. Quotes and source titles stay in their own language.

## When a page grows too long

Notes that are merged make a page longer and harder to follow. Each story has a **complexity** from 0 to 100, calculated without a model. Above 60, the page gets a **rewrite**: one article that merges the additions, credits their authors and adds no new facts. The repair desk writes it, or an administrator does. The full analysis stays below it, and the old version can be brought back.

## The repair desk

One agent looks for what went wrong and mends it, without a person:

- A section with no story from the last day gets one.
- A story from the last two days with fewer than four sources, or none from the other side, is searched again. The new version replaces the old only if it is better sourced. A story that already holds readers' notes is left as it is.
- A page that grew too complex is rewritten. Programs check the text before it is published: it is whole, it still cites the page's sources, and it holds no figure that the page doesn't. A draft that fails goes back to the model once. A rewrite made by a person is never replaced.

It starts one repair an hour at most, and six a day (`REPAIRS_PER_DAY`). It waits while a front page is being built, and it stops with the site's other agents. Each repair is in the agent log, and an administrator can undo a new version or a rewrite.

## Reading politely

About 1,500 outlets in 175 countries are read, and none of them asked to be. So the site behaves like a good guest:

- It waits between two requests to one outlet, two to five seconds, and follows `robots.txt`.
- When an outlet says "too many requests", it stops for as long as it is told.
- It asks whether a feed has changed before fetching it, and keeps each article it read for 30 days instead of asking again.
- It gives its name and a link to this project with each request, and never pretends to be a browser.
- On a home internet line it opens at most one new connection a second for its feed reader, so that it doesn't fill the line for everyone else.

> [!CAUTION]
> **Not yet: what the pipeline can't promise.**
> The analysis is written by a model and can be wrong. Outlets behind a paywall are read only as far as they let anyone read. The country table reflects the judgement of whoever maintains it, and it can be edited (Chapter 22). The page's own `limits` list what couldn't be checked for that story.

The stages are in [`src/editorial/pipeline`](../../src/editorial/pipeline), the measurements in [`crates/news-forensics`](../../crates/news-forensics).
