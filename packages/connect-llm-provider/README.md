# connect-llm-provider

**Let visitors use their own LLM provider on your site, by signing in with OAuth.** A drop-in
web component and a small headless library for agentic websites. A visitor signs in with their
own AI account, approves a key and its spending limit on the provider's site, and comes right
back. There is no key to copy. Keys stay in the visitor's browser and go only to the provider
they picked.

(Earlier versions were published as `byok-connect`.)

- **Built-in providers**: Otari by Mozilla.ai (US and EU accounts), OpenRouter, and the
  Packetwraith Pay credits wallet. Add your own in a few lines with `pkceProvider()`
  (OAuth 2.0 + PKCE) or `popupProvider()` (popup + postMessage).
- **Errors handled for you**: every way a sign-in can stop (denied, cancelled, pop-up
  blocked, wrong state, wrong issuer, expired, storage blocked, insecure page, framed page)
  has a code and a plain sentence the visitor can act on (`messageFor(code)`).
- **Testable**: `testConnection()` checks the key against the provider and lists its models;
  `specChecks()` checks a page against the Open Agentic Web key rules, for your test suite.
- **Compliant with the Open Agentic Web MVP Profile 0.3** (Cognizant AI Lab), sections 4 and 5;
  see below.
- **No dependencies, no build step.** Plain ES modules, a custom element with Shadow DOM,
  no `innerHTML` (works under Trusted Types) and a constructed stylesheet (works under
  `style-src 'self'`). Translatable, light and dark themes.
- **Works with the agentic-web / nsDeploy browser runtime**: it saves setups where that
  runtime reads them (`nsweb-byok-profiles-v1`), so no glue code is needed.

## Install

```sh
npm install connect-llm-provider
```

## Use

```html
<connect-llm-provider site-name="My Site" reload></connect-llm-provider>

<script type="module">
  import { defineConnectLlmProvider, otari, openrouter, finishSignIn } from "connect-llm-provider";

  const providers = [otari(), openrouter()];
  // Run once at page start, before anything reads the saved setup: it finishes a
  // sign-in the visitor is coming back from (and does nothing otherwise). In the
  // sign-in tab itself it hands the reply to the page that opened it ("relayed") and
  // closes that tab.
  const result = await finishSignIn({ providers });

  defineConnectLlmProvider();
  const panel = document.querySelector("connect-llm-provider");
  panel.providers = providers;
  if (result) panel.showResult(result, { apply: false });

  panel.addEventListener("llm-apply", (e) => {
    // e.detail.setup = { name, router, model, provider, hasKey, keyHint }
    // The key itself is never in an event. Read it where you call the model:
  });
</script>
```

Where you call the model:

```js
import { createStore } from "connect-llm-provider/headless";
const setup = createStore().active(); // { key, router, model }, or null when not connected
if (!setup) throw new Error("Choose an AI first"); // the spec asks for a clear message
await fetch(`${setup.router}/chat/completions`, {
  method: "POST",
  headers: { Authorization: `Bearer ${setup.key}`, "Content-Type": "application/json" },
  body: JSON.stringify({ model: setup.model, messages }),
});
```

Each provider tile has its own Connect button. While the visitor approves on the provider's
site, the tile shows "Connecting…" with "Open tab again" and "Cancel". When they come back the
panel shows a notice ("Connected to Otari…", "The Otari sign-in was cancelled…", or an alert
with the reason), the connected tile (limit, model, test, disconnect) and the setups saved in
this browser.

### Without the component

```js
import { startSignIn, finishSignIn, messageFor, otari } from "connect-llm-provider/headless";

const provider = otari();
button.onclick = async () => {               // must run from a click: it opens a tab
  const signIn = startSignIn(provider, { regionId: "eu", siteName: "My Site" });
  const r = await signIn.done;               // signIn.cancel(), signIn.reopen()
  if (r.status === "connected") use(r.profile.router, r.profile.model);
  else show(messageFor(r.code, { name: provider.name, site: "otari.ai" }));
};
```

### Errors

| Code | When |
|---|---|
| `denied` | The visitor refused on the provider's site. |
| `cancelled` | They closed the provider's tab or pressed Cancel. |
| `popup_blocked` | The browser blocked the sign-in window. |
| `state_mismatch` | The reply was not for the sign-in this tab started (ignored). |
| `wrong_issuer` | The reply did not come from the provider (RFC 9207, ignored). |
| `expired` | The sign-in took longer than the provider allows. |
| `exchange_failed` | The provider did not hand over the key; `reason` has its words. |
| `storage_blocked`, `save_failed` | The browser would not keep the key. |
| `insecure`, `framed`, `no_popup` | The page can't run a sign-in (http page, inside a frame, no `window.open`). |

### Tests

```js
import { specChecks, testConnection, createStore } from "connect-llm-provider/headless";

for (const c of specChecks({ providers })) console.assert(c.result !== "fail", c.rule, c.detail);
const s = createStore().active();
const t = await testConnection(s.router, s.key); // { ok, status, ms, models, reason }
```

The package's own tests run with `bun test` (happy-dom), with no network.

### Attributes

| Attribute | Meaning |
|---|---|
| `site-name` | Your site's name, used in the label of the key the provider makes. |
| `reload` | Reload the page after a setup is applied (unless a `llm-apply` listener calls `preventDefault()`). |
| `theme` | `light`, `dark` or `auto`. By default it follows the page's `color-scheme`. |
| `hide-header`, `hide-saved`, `hide-footer` | Leave out the title and status, the saved list, or the privacy line. |
| `no-auto-finish` | Don't finish a pending sign-in in `connectedCallback` (you call `finishSignIn` yourself). |

### Slots

`before-account` and `after-account` put your own cards above and below the sign-in card,
for example other ways to connect that your site shows as disabled.

### Properties

`providers`, `store` (from `createStore()`), `strings` (override any text, e.g. for
translations; see `src/strings.js`; a provider's own words are `"<id>.by"`, `"<id>.fact"`
and `"region.<id>"`).

### Events

`llm-apply` (cancelable, `{setup}`), `llm-signin` (`{status, providerId, code}`),
`llm-remove` (`{id, wasActive}`; `id` is `"*"` when all were forgotten).

### Theming

Set any of these on the element: `--llm-bg`, `--llm-surface`, `--llm-surface-2`,
`--llm-hover`, `--llm-ink`, `--llm-muted`, `--llm-line`, `--llm-line-strong`,
`--llm-accent`, `--llm-accent-hover`, `--llm-on-accent`, `--llm-ok`, `--llm-warn`,
`--llm-bad`, `--llm-radius`, `--llm-font`, `--llm-font-display`, `--llm-font-mono`.

## Providers

```js
import { otari, openrouter, packetwraithPay, pkceProvider, popupProvider } from "connect-llm-provider";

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
BYOK; section 5, security), and checked by `specChecks()`:

- The visitor picks the provider, the model and the credential, and can delete stored
  setups one by one or all at once.
- A key is sent only to the router it belongs to, in the `Authorization` header. It is never
  put in a URL, cookie, event, log or manifest. Only a one-time code travels in the address,
  and it is removed from the address bar before the token request.
- Only the tab that started a sign-in can finish it (state and PKCE verifier in that tab's
  `sessionStorage`). The reply's `state` and, for Otari, its issuer (RFC 9207) are checked.
  The sign-in tab hands its reply back over a same-origin `BroadcastChannel` or `postMessage`.
- Popup sign-ins accept a message only from the provider's exact origin and window.
- Sign-ins run only in a secure context and not inside a frame, as Otari requires.
- With no setup, `active()` is `null` so your page can show a clear message.
- Keys live in `localStorage` for your origin, so any script on your page can read them.
  Load no third-party scripts and send a strict Content Security Policy.

## License

Apache-2.0. The Otari and OpenRouter sign-ins follow the agentic-web / nsDeploy browser
runtime (Apache-2.0, Cognizant AI Lab); see NOTICE.
