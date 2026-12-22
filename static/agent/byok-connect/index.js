// byok-connect - "Choose your AI": a drop-in panel that lets a visitor of an agentic
// website use the site's built-in model, sign in with an AI provider (Otari, OpenRouter,
// Packetwraith Pay, or your own OAuth/popup provider), or plug in their own model.
//
//   import { defineByokConnect } from "byok-connect";
//   defineByokConnect();            // registers <byok-connect>
//
// Headless use (no UI) goes through the same functions the element uses.

export { ByokConnectElement, defineByokConnect } from "./element.js";
export { createStore, guessName, keyHint, normalizeProfile } from "./store.js";
export { otari, openrouter, packetwraithPay, pkceProvider, popupProvider, defaultProviders, providerForKey, OWN_MODEL_PRESETS } from "./providers.js";
export { availability, checkAddress, finishSignIn, hasPendingSignIn, startPopup, startRedirect, testConnection, keyLabelFor } from "./connect.js";
export { STRINGS, fill } from "./strings.js";
export { CSS } from "./styles.js";
