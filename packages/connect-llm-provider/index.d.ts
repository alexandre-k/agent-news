// Types for connect-llm-provider.

export interface Profile {
  id: string;
  name: string;
  /** The credential. Sent only to `router`, in the Authorization header. */
  key: string;
  model: string;
  /** OpenAI-compatible base URL, e.g. https://api.otari.ai/api/v1 */
  router: string;
  provider?: string;
  runner: boolean;
  updatedAt: string;
}
export type PublicSetup = Omit<Profile, "key"> & { hasKey: boolean; keyHint: string };

export interface StoreNames {
  storeKey: string; tabKeyItem: string; tabRouterItem: string; tabModelItem: string; looseKeyItem: string;
}
export interface Store {
  names: StoreNames;
  load(): { version: number; selectedId: string; updatedAt: string; profiles: Profile[] };
  selected(): Profile | null;
  upsert(profile: Partial<Profile>, opts?: { select?: boolean }): Profile | null;
  remove(id: string): ReturnType<Store["load"]>;
  clear(): ReturnType<Store["load"]>;
  select(id: string): ReturnType<Store["load"]>;
  applyToTab(setup: { key?: string; router?: string; model?: string } | null): void;
  /** The setup this tab uses, or null when none (or an empty one) is pinned. */
  active(): { key: string; router: string; model: string } | null;
}
export function createStore(options?: Partial<StoreNames> & { local?: Storage; session?: Storage }): Store;
export function guessName(p: { router?: string; model?: string }): string;
export function keyHint(key: string): string;
export function normalizeProfile(raw: unknown): Profile | null;

export interface Region { id: string; label: string; issuer: string; authorizeUrl: string; tokenUrl: string; router: string }
interface ProviderBase {
  id: string; name: string; by?: string; fact?: string; router: string; model: string;
  keyPrefix?: string; manageUrl?: string; regions?: Region[]; lifetimeMs: number;
  routerForKey?(key: string): string;
}
export interface RedirectProvider extends ProviderBase {
  kind: "redirect";
  authorize(ctx: { challenge: string; state: string; redirectUri: string; clientId: string; region?: Region; keyLabel: string }): string;
  exchange(ctx: { code: string; verifier: string; redirectUri: string; clientId: string; region?: Region; fetch: typeof fetch }): Promise<string>;
  checkReply(params: URLSearchParams, region?: Region): string | null;
}
export interface PopupProvider extends ProviderBase {
  kind: "popup"; origin: string; features: string;
  url(ctx: { siteOrigin: string }): string;
  accept(data: unknown): string | null;
}
export type Provider = RedirectProvider | PopupProvider;

export function pkceProvider(cfg: Partial<RedirectProvider> & Pick<RedirectProvider, "id" | "name" | "router" | "model" | "authorize" | "exchange">): RedirectProvider;
export function popupProvider(cfg: Partial<PopupProvider> & Pick<PopupProvider, "id" | "name" | "router" | "model" | "origin" | "url" | "accept">): PopupProvider;
export function otari(opts?: { model?: string; limit?: string; expiration?: string; us?: Partial<Region>; eu?: Partial<Region> }): RedirectProvider;
export function openrouter(opts?: { model?: string }): RedirectProvider;
export function packetwraithPay(opts: { app: string; wallet?: string; router?: string; model?: string; services?: string[] }): PopupProvider;
export function defaultProviders(): Provider[];
export function providerForKey(providers: Provider[], key: string): Provider | null;

export type ErrorCode =
  | "denied" | "cancelled" | "popup_blocked" | "state_mismatch" | "wrong_issuer" | "expired"
  | "exchange_failed" | "storage_blocked" | "insecure" | "framed" | "no_popup" | "save_failed";
export interface SignInResult {
  /** "relayed": this page was the sign-in window; it handed the reply to the page that opened it. */
  status: "connected" | "cancelled" | "failed" | "relayed";
  providerId: string;
  code?: ErrorCode;
  /** The provider's own words, when it gave any. */
  reason?: string;
  profile?: Profile;
}
export interface SignIn {
  done: Promise<SignInResult>;
  /** Bring the provider's tab back to the front. */
  reopen(): boolean;
  cancel(): void;
}
export function availability(provider: Provider): { ok: boolean; reason?: "insecure" | "framed" | "no_popup" };
/** Start a sign-in from a click: opens the provider in a new tab (or a small window). */
export function startSignIn(provider: Provider, opts?: { regionId?: string; siteName?: string; store?: Store; fetch?: typeof fetch; sameTab?: boolean }): SignIn;
/** Run at every page load, first. Finishes a sign-in that comes back to this page. */
export function finishSignIn(opts: { providers: Provider[]; store?: Store; fetch?: typeof fetch; relayWaitMs?: number }): Promise<SignInResult | null>;
export function hasPendingSignIn(): boolean;
export function signInHost(provider: Provider, regionId?: string): string;
export function keyLabelFor(siteName?: string): string;
/** @deprecated 0.1: use startSignIn(). */
export function startRedirect(provider: RedirectProvider, opts?: { regionId?: string; siteName?: string }): Promise<void>;
/** @deprecated 0.1: use startSignIn(). */
export function startPopup(provider: PopupProvider, opts?: { store?: Store }): Promise<SignInResult>;
export function checkAddress(value: string, opts?: { key?: string }):
  | { ok: true; url: string }
  | { ok: false; reason: "empty" | "invalid" | "scheme" | "mixed" | "key-in-url" };
export function testConnection(router: string, key?: string, opts?: { fetch?: typeof fetch; timeoutMs?: number }):
  Promise<{ ok: boolean; status?: number; ms?: number; models: string[]; reason?: "refused" | "unreachable" | "http" }>;

export interface SpecCheck {
  id: "key-not-in-url" | "key-not-in-cookie" | "key-matches-router" | "profiles-deletable" | "secure-context" | "not-framed" | "no-third-party-scripts" | "csp" | string;
  result: "pass" | "fail" | "warn" | "unknown";
  /** The Open Agentic Web MVP Profile rule, in short. */
  rule: string;
  /** What this page shows. */
  detail: string;
}
/** Checks this page against the Open Agentic Web key rules. Reads only. */
export function specChecks(opts?: { store?: Store; providers?: Provider[] }): SpecCheck[];

export const STRINGS: Record<string, string>;
export function fill(text: string, vars?: Record<string, string | number>): string;
/** The visitor-facing sentence for an error code. */
export function messageFor(code: ErrorCode | string, vars?: Record<string, string | number>, strings?: Record<string, string>): string;
export const CSS: string;

export class ConnectLlmProviderElement extends HTMLElement {
  providers: Provider[];
  store: Store;
  /** Any text in STRINGS, plus a provider's own words as "<id>.by", "<id>.fact" and "region.<id>". */
  strings: Record<string, string>;
  showResult(result: SignInResult, opts?: { apply?: boolean }): void;
}
export function defineConnectLlmProvider(tag?: string): CustomElementConstructor;

declare global {
  interface HTMLElementTagNameMap { "connect-llm-provider": ConnectLlmProviderElement }
  interface HTMLElementEventMap {
    /** A setup was chosen. Cancel it to stop the reload that the reload attribute asks for. */
    "llm-apply": CustomEvent<{ setup: PublicSetup }>;
    "llm-signin": CustomEvent<{ status: SignInResult["status"]; providerId: string; code?: ErrorCode }>;
    /** id is "*" when every saved setup was forgotten. */
    "llm-remove": CustomEvent<{ id: string; wasActive: boolean }>;
  }
}
