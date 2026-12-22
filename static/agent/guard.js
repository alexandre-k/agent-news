// guard.js: Agent Customs (customs/, vendored and pinned) in front of every partner call.
// site.js calls PartnerGuard.install once the assistant has booted. The page also loads
// this file in its <head>, so that Agent Customs' page check finds the guard; loading it
// fetches nothing else, because the guard itself is imported only when installed.

/**
 * Partner networks whose job is translating, so their replies come back in the language
 * asked for: Agent Customs lets those replies be in a language other than English.
 */
const TRANSLATION_PARTNERS = new Set([
  "https://lingo-bridge-271272218381.us-central1.run.app/lingo_bridge",
]);

export class PartnerGuard {
  /**
   * Install the guard: it checks a partner's files before contact and guards each request
   * and reply. Its signed recall list (read from its author's server) and its AI
   * double-check (on the visitor's key) stay off.
   *
   * :param engine: The booted runtime engine.
   * :return: What installCustomsGuard returned, with the locks set.
   */
  static async install(engine) {
    const { installCustomsGuard } = await import("./customs/guard.js");
    const { installLocks } = await import("./customs/locks.js");
    const guard = installCustomsGuard(engine, { recalls: false, semanticJudge: false, locks: false });
    PartnerGuard.installLocks(engine, guard, installLocks);
    return guard;
  }

  /**
   * Agent Customs' runtime locks, installed as its guard installs them, with one change:
   * a translation partner's reply may be in a language other than English. Customs then
   * skips only its "not in English" rule for that partner; hidden characters, secrets,
   * takeover, leak and download-and-run orders (in twelve languages) still block a reply,
   * and requests to it are checked as before. The guard offers no option for this, so its
   * locks are off and these take their place; its pinned files stay unchanged.
   *
   * :param engine: The booted runtime engine.
   * :param guard: What installCustomsGuard returned (its pin store and reports).
   * :param installLocks: customs/locks.js's installLocks.
   */
  static installLocks(engine, guard, installLocks) {
    const inspected = (url) => guard.log.some((r) => r?.target?.url === url);
    const locks = installLocks(engine, {
      store: guard.store,
      isForeignPartner: (base, name) => TRANSLATION_PARTNERS.has(`${String(base).replace(/\/$/, "")}/${name || ""}`),
      // As the guard does: a tripped canary revokes the partners' pins.
      onCanaryTrip: (event) => {
        for (const url of event.partners || []) {
          const revoked = guard.store.delete(url);
          for (const r of guard.log) {
            if (r?.target?.url !== url) continue;
            r.guard.canaryTripped = true;
            if (revoked) r.guard.pinned = false;
          }
        }
      },
      // As the guard does: each block is shown to the visitor.
      notify: (event) => {
        const partners = (event.partners || []).filter(inspected);
        import("./customs/guard-notice.js")
          .then(({ showLockNotice }) => showLockNotice({ ...event, partners }))
          .catch(() => { /* a notice never changes a decision */ });
      },
    });
    guard.locks = locks;
    guard.canary = locks.canary;
  }
}
