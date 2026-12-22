# Testing instructions for the judges

> Paste into the Devpost testing instructions. Replace CODE with a guest pass made on the live site:
> `kubectl -n news exec deploy/news -- /usr/local/bin/altera-news pass new 10 judges`.
> Check whether Devpost shows this field publicly; anyone with the code can use it until it expires.

Altera News is free to read at https://news.packetwraith.site. Everything below is free for you until
judging ends.

1. **Try the agent network, no account needed:** on any page, press **Explore & discuss**. Every
   visitor gets 20 free calls on the site's model. Try "What is on the front page?", then open the story
   "China seeks advances in key core technologies" and ask "Is it true that China already makes 7nm chips
   despite US export controls?". Open *How this answer was made* under the reply.
2. **Ask a partner agent:** ask it to translate a quote from the story into another language. It asks
   Lingo Bridge, a partner site's agent, once you approve the card, and Agent Customs checks the partner
   first.
3. **See a site action with its confirmation:** ask it to comment on the story or to vote on a verdict.
   It asks you to confirm before anything is posted.
4. **More calls, as a member (free):** open **Settings**, paste `CODE` in the sign-in field, and press
   **Sign in**. The pass lasts until judging ends. You can also pick your own provider and key in the
   assistant's model settings.
5. **The agent files:** `/agent/agent-manifest.json`, `/agent/altera_news.network.json` and
   `/.well-known/nsdeploy.json`.
6. **From your own agent:** the MCP endpoint is `https://news.packetwraith.site/mcp` (reading needs no
   account; send the pass code as a bearer token for member tools), and other sites' agents can call
   eight public reads, claim check included, through `/agent/bridge/action-bridge.html`.
