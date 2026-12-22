// byok-connect - "Choose your AI": let visitors of an agentic website sign in with an LLM
// provider over OAuth (Otari, OpenRouter, Packetwraith Pay, or your own), with clear
// errors, a connection test and the Open Agentic Web spec's key rules built in.
//
//   import { defineByokConnect } from "byok-connect";
//   defineByokConnect();            // registers <byok-connect>
//
// Without the element, use the same functions from "byok-connect/headless".

export { ByokConnectElement, defineByokConnect } from "./element.js";
export * from "./headless.js";
export { STRINGS, fill, messageFor } from "./strings.js";
export { CSS } from "./styles.js";
