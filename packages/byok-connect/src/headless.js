// The parts with no DOM, for pages that draw their own UI or run before it exists.
export { createStore, guessName, keyHint, normalizeProfile } from "./store.js";
export { otari, openrouter, packetwraithPay, pkceProvider, popupProvider, defaultProviders, providerForKey } from "./providers.js";
export { availability, checkAddress, finishSignIn, hasPendingSignIn, keyLabelFor, signInHost, startPopup, startRedirect, startSignIn, testConnection } from "./connect.js";
export { specChecks } from "./spec.js";
export { STRINGS, fill, messageFor } from "./strings.js";
