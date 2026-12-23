// The reads Altera News shares with other agentic sites, through its action bridge.
// When another site's assistant calls the altera_news network, the bridge loads this
// module in a hidden frame on this site's origin. Each read calls the same public JSON
// API the page reads, so every caller gets what any visitor could see. Nothing here sees
// a visitor's page, account or comments draft, and nothing here writes.
import { SiteActions } from "../site-actions.js";
import { CALLERS } from "./callers.js";

/** Public reads, for the sites in friends.callers: they return only what the public pages show. */
const SHARED = ["get_front_page", "search_stories", "check_claim", "get_story", "get_comments", "get_analyses", "get_trends", "lookup_term"];

class BridgeActions {
  /** The sites allowed in: friends.callers in the network's HOCON (bridge/callers.js). */
  static CALLERS = CALLERS;

  /**
   * Register the shared reads.
   *
   * :param actions: The runtime registry facade with a register(definition) method.
   */
  static registerActions(actions) {
    for (const def of SiteActions.definitions()) {
      if (!SHARED.includes(def.name)) continue;
      actions.register(Object.assign({}, def, { availability: "bridge", callerOrigins: BridgeActions.CALLERS }));
    }
  }
}

// The bridge calls the module's registerActions export.
export const registerActions = BridgeActions.registerActions;
