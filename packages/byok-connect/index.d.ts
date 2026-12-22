// Types for byok-connect.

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
  /** null means the site's built-in model. */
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
export const OWN_MODEL_PRESETS: { id: string; label: string; router: string; keyOptional: boolean }[];

export interface SignInResult {
  status: "connected" | "cancelled" | "failed";
  providerId: string;
  reason?: string;
  profile?: Profile;
}
export function availability(provider: Provider): { ok: boolean; reason?: "insecure" | "framed" | "no-popup" };
export function startRedirect(provider: RedirectProvider, opts?: { regionId?: string; siteName?: string }): Promise<void>;
export function startPopup(provider: PopupProvider, opts?: { store?: Store }): Promise<SignInResult>;
export function finishSignIn(opts: { providers: Provider[]; store?: Store; fetch?: typeof fetch }): Promise<SignInResult | null>;
export function hasPendingSignIn(): boolean;
export function keyLabelFor(siteName?: string): string;
export function checkAddress(value: string, opts?: { key?: string }):
  | { ok: true; url: string }
  | { ok: false; reason: "empty" | "invalid" | "scheme" | "mixed" | "key-in-url" };
export function testConnection(router: string, key?: string, opts?: { fetch?: typeof fetch; timeoutMs?: number }):
  Promise<{ ok: boolean; status?: number; ms?: number; models: string[]; reason?: "refused" | "unreachable" | "http" }>;

export const STRINGS: Record<string, string>;
export function fill(text: string, vars?: Record<string, string | number>): string;
export const CSS: string;

export class ByokConnectElement extends HTMLElement {
  providers: Provider[];
  store: Store;
  strings: Partial<typeof STRINGS>;
  presets: typeof OWN_MODEL_PRESETS;
  showResult(result: SignInResult, opts?: { apply?: boolean }): void;
}
export function defineByokConnect(tag?: string): CustomElementConstructor;

declare global {
  interface HTMLElementTagNameMap { "byok-connect": ByokConnectElement }
  interface HTMLElementEventMap {
    "byok-apply": CustomEvent<{ mode: "builtin" | "own"; setup: PublicSetup | null }>;
    "byok-signin": CustomEvent<{ status: SignInResult["status"]; providerId: string; reason?: string }>;
    "byok-remove": CustomEvent<{ id: string; wasActive: boolean }>;
  }
}
