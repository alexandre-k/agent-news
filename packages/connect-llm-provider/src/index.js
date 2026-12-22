// connect-llm-provider - "Choose your AI": let visitors of an agentic website sign in with an LLM
// provider over OAuth (Otari, OpenRouter, Packetwraith Pay, or your own), with clear
// errors, a connection test and the Open Agentic Web spec's key rules built in.
//
//   import { defineConnectLlmProvider } from "connect-llm-provider";
//   defineConnectLlmProvider();            // registers <connect-llm-provider>
//
// Without the element, use the same functions from "connect-llm-provider/headless".

export { ConnectLlmProviderElement, defineConnectLlmProvider } from "./element.js";
export * from "./headless.js";
export { CSS } from "./styles.js";
