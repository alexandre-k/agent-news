# Testing instructions for the judges

> Paste into the Devpost testing instructions. Replace CODE with a guest pass made on the live site:
> `kubectl -n news exec deploy/news -- /usr/local/bin/altera-news pass new 10 judges`.
> Check whether Devpost shows this field publicly; anyone with the code can use it until it expires.

Altera News is free to read at https://news.packetwraith.site. Everything below is free for you until
judging ends.

1. **Sign in as a member (free):** open **Settings**, paste `CODE` in the sign-in field, and press
   **Sign in**. The pass lasts until judging ends, and the site pays for the model.
2. **Use the agent network:** on any page, press **Research** at the top of the page. Try "What is on the front page?",
   then open a story and ask "Argue the other side of this story." It runs in your browser with the
   site's model. You can also pick your own provider and key in the assistant's model settings.
3. **See a site action with its confirmation:** ask the assistant to comment on the story or to vote on a
   verdict. It asks you to confirm before anything is posted.
4. **The agent files:** `/agent/agent-manifest.json`, `/agent/altera_news.network.json` and
   `/.well-known/nsdeploy.json`.
5. **From your own agent:** the MCP endpoint is `https://news.packetwraith.site/mcp` (reading needs no
   account; send the pass code as a bearer token for member tools), and other sites' agents can call the
   public reads through `/agent/bridge/action-bridge.html`.
