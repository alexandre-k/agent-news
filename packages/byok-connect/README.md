# byok-connect

**Choose your AI**: a drop-in web component for agentic websites. A visitor keeps the
site's built-in model, signs in with an AI account in one click (no key to copy), or plugs
in their own OpenAI-compatible model. Keys stay in the visitor's browser and go only to the
service they picked.

- **Sign in with an AI account**: Otari by Mozilla.ai (US and EU accounts), OpenRouter, and
  the Packetwraith Pay credits wallet, built in. Add your own provider in a few lines with
  `pkceProvider()` (OAuth 2.0 + PKCE redirect) or `popupProvider()` (popup + postMessage).
- **Use my own model**: presets for Ollama, llama-swap, LiteLLM and LM Studio, a connection
  test that lists the server's models, and clear messages for refused keys, CORS and
  mixed-content problems.
- **Saved setups**: switch, remove one, or forget them all.
- **No dependencies, no build step.** Plain ES modules, a custom element with Shadow DOM,
  no `innerHTML` (works under Trusted Types) and a constructed stylesheet (works under
  `style-src 'self'`).
- **Works with the agentic-web / nsDeploy browser runtime** out of the box: it saves setups
  where that runtime reads them (`nsweb-byok-profiles-v1`), so no glue code is needed.

## Install

```sh
npm install byok-connect
```

## Use

```html
<byok-connect site-name="My Site" builtin reload></byok-connect>

<script type="module">
  import { defineByokConnect, otari, openrouter, finishSignIn } from "byok-connect";

  const providers = [otari(), openrouter()];
  // Run once at page start, before anything reads the saved setup: it finishes a
  // sign-in the visitor is coming back from (and does nothing otherwise).
  const result = await finishSignIn({ providers });

  defineByokConnect();
  const panel = document.querySelector("byok-connect");
  panel.providers = providers;
  if (result) panel.showResult(result, { apply: false });

  panel.addEventListener("byok-apply", (e) => {
    // e.detail = { mode: "builtin" | "own", setup: { name, router, model, provider, keyHint } }
    // The key itself is never in an event. Read it where you call the model:
  });
</script>
```

Where you call the model:

```js
import { createStore } from "byok-connect/headless";
const setup = createStore().active(); // { key, router, model } or null for the built-in model
await fetch(`${setup.router}/chat/completions`, {
  method: "POST",
  headers: { Authorization: `Bearer ${setup.key}`, "Content-Type": "application/json" },
  body: JSON.stringify({ model: setup.model, messages }),
});
```

### Attributes

| Attribute | Meaning |
|---|---|
| `site-name` | Your site's name, shown in "Built-in … helper" and in the key label providers show. |
| `builtin` | Offer the site's own model as the first choice. |
| `builtin-active` | The site's own model is in use now. |
| `site-model` | The site has a default model, so "Model" may stay empty. |
| `reload` | Reload the page after a choice is applied (unless a `byok-apply` listener calls `preventDefault()`). |
| `placeholder-key` | Value stored as the key for a server that needs none, for runtimes that refuse an empty key. |
| `theme` | `light`, `dark` or `auto`. By default it follows the page's `color-scheme`. |
| `no-auto-finish` | Don't finish a pending sign-in in `connectedCallback` (you call `finishSignIn` yourself). |

### Properties

`providers`, `store` (from `createStore()`), `strings` (override any text, e.g. for
translations; see `src/strings.js`), `presets` (the "Use my own model" chips).

### Events

`byok-apply` (cancelable), `byok-signin` (`{status, providerId, reason}`), `byok-remove`.

### Theming

Set any of these on the element: `--byok-bg`, `--byok-surface`, `--byok-surface-2`,
`--byok-ink`, `--byok-muted`, `--byok-line`, `--byok-outline`, `--byok-accent`,
`--byok-accent-soft`, `--byok-ok`, `--byok-warn`, `--byok-bad`, `--byok-radius`,
`--byok-font`, `--byok-font-display`, `--byok-font-mono`.

## Providers

```js
import { otari, openrouter, packetwraithPay, pkceProvider, popupProvider } from "byok-connect";

otari({ model: "alibaba/qwen3.8-flash", limit: "5", expiration: "30-days" });
openrouter({ model: "google/gemma-4-31b-it:free" });
packetwraithPay({ app: "your-app-id" }); // your site must be registered with the wallet

// Your own OAuth (PKCE) provider:
pkceProvider({
  id: "acme", name: "Acme AI", by: "by Acme", fact: "Free tier included",
  router: "https://api.acme.ai/v1", model: "acme-small", keyPrefix: "acme_",
  authorize: ({ challenge, state, redirectUri, clientId }) => {
    const u = new URL("https://acme.ai/oauth/authorize");
    u.search = new URLSearchParams({ client_id: clientId, redirect_uri: redirectUri, state,
      code_challenge: challenge, code_challenge_method: "S256", response_type: "code" });
    return u.toString();
  },
  exchange: async ({ code, verifier, redirectUri, clientId, fetch }) => {
    const r = await fetch("https://acme.ai/oauth/token", { method: "POST",
      body: new URLSearchParams({ grant_type: "authorization_code", code, code_verifier: verifier,
        redirect_uri: redirectUri, client_id: clientId }) });
    return (await r.json()).access_token;
  },
});
```

## Security and the Open Agentic Web spec

Written against the Open Agentic Web MVP Profile 0.3 (section 4, pluggable inference and
BYOK; section 5, security):

- The visitor can pick the router address, model and credential, and delete stored setups.
- A key is never put in a URL, event, log or manifest. Only a one-time code travels in the
  address, and it is removed from the address bar before the token request.
- Only the tab that started a sign-in can finish it (state and PKCE verifier in that tab's
  `sessionStorage`). The reply's `state` and, for Otari, its issuer (RFC 9207) are checked.
- Popup sign-ins accept a message only from the provider's exact origin and window.
- Redirect sign-ins run only in a secure context and not inside a frame, as Otari requires.
- An address with a key in it, or plain http from an https page (except localhost), is refused.
- Keys live in `localStorage` for your origin, so any script on your page can read them.
  Load no third-party scripts and send a strict Content Security Policy.

## License

Apache-2.0. The Otari and OpenRouter sign-ins follow the agentic-web / nsDeploy browser
runtime (Apache-2.0, Cognizant AI Lab); see NOTICE.
