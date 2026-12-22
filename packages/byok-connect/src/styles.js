// styles.js - the component's stylesheet, after the "Choose your AI" Stitch screens. It is
// applied as a constructed stylesheet (adoptedStyleSheets), so it needs no inline <style>
// and no 'unsafe-inline' in the page's Content Security Policy. Theme it with --byok-*.

export const CSS = `
:host {
  --byok-bg: light-dark(#faf9f6, #121212);
  --byok-surface: light-dark(#f3f2ee, #181818);
  --byok-surface-2: light-dark(#eceae5, #242424);
  --byok-hover: light-dark(#e3e1db, #2c2c2c);
  --byok-ink: light-dark(#161614, #f3f2ee);
  --byok-muted: light-dark(#5c5b57, #a8a6a1);
  --byok-line: light-dark(#dedcd6, #2a2a2a);
  --byok-line-strong: light-dark(#c9c6bf, #3d3d3d);
  --byok-accent: light-dark(#0b6577, #4cc9f0);
  --byok-accent-hover: light-dark(#095566, #6dd4f4);
  --byok-on-accent: light-dark(#ffffff, #121212);
  --byok-ok: light-dark(#1d6b38, #74d99f);
  --byok-warn: light-dark(#8a5a00, #f2c56b);
  --byok-bad: light-dark(#a01d14, #ff8a80);
  --byok-radius: 16px;
  --byok-font: "Lato", system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  --byok-font-display: "Crimson Pro", Georgia, serif;
  --byok-font-mono: "Spline Sans Mono", ui-monospace, Menlo, Consolas, monospace;
  display: block;
  color: var(--byok-ink);
  font: 15px/1.5 var(--byok-font);
  -webkit-font-smoothing: antialiased;
}
/* Light or dark follows the page's color-scheme; theme="auto" follows the system. */
:host([theme="auto"]) { color-scheme: light dark; }
:host([theme="light"]) { color-scheme: light; }
:host([theme="dark"]) { color-scheme: dark; }
:host([hidden]) { display: none; }
* { box-sizing: border-box; }
.sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
.wrap { display: flex; flex-direction: column; gap: 24px; }
.head { display: flex; flex-direction: column; gap: 8px; }
h2 { font: 600 30px/1.15 var(--byok-font-display); letter-spacing: -.01em; margin: 0; text-wrap: balance; }
.sub { font-size: 15px; color: var(--byok-muted); margin: 0; }
.ico { width: 1.1em; height: 1.1em; flex: none; fill: currentColor; vertical-align: -.18em; }
button, select { font: inherit; color: inherit; }
button { cursor: pointer; min-height: 44px; border-radius: 999px; padding: 0 20px; font-weight: 700; font-size: 14px;
  border: 1px solid var(--byok-line); background: var(--byok-surface-2); color: var(--byok-ink);
  display: inline-flex; align-items: center; justify-content: center; gap: 8px; transition: background-color .15s, border-color .15s; }
button:hover:not(:disabled) { background: var(--byok-hover); border-color: var(--byok-line-strong); }
button:disabled { opacity: .5; cursor: not-allowed; }
button.primary { width: 100%; background: var(--byok-accent); border-color: var(--byok-accent); color: var(--byok-on-accent); }
button.primary:hover:not(:disabled) { background: var(--byok-accent-hover); border-color: var(--byok-accent-hover); }
button.danger { background: transparent; color: var(--byok-bad); }
button.danger:hover:not(:disabled) { background: color-mix(in srgb, var(--byok-bad) 10%, transparent); border-color: color-mix(in srgb, var(--byok-bad) 40%, transparent); }
button.quiet { background: transparent; color: var(--byok-muted); }
button.quiet:hover:not(:disabled) { color: var(--byok-ink); }
button.link { min-height: 32px; padding: 0 8px; background: none; border-color: transparent; color: var(--byok-muted); font-size: 13px; }
button.link:hover:not(:disabled) { color: var(--byok-ink); background: none; border-color: transparent; }
button.small { min-height: 36px; padding: 0 14px; font-size: 13px; }
:focus-visible { outline: 2px solid var(--byok-accent); outline-offset: 2px; }
a { color: var(--byok-accent); font-size: 13px; }

.status { align-self: flex-start; display: inline-flex; align-items: center; gap: 10px; padding: 8px 14px; margin-top: 8px;
  border-radius: 12px; background: var(--byok-surface); border: 1px solid var(--byok-line); font-size: 13px; color: var(--byok-muted); }
.status .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--byok-muted); flex: none; opacity: .6; }
.status[data-state="on"] .dot { background: var(--byok-ok); opacity: 1; }
.status[data-state="busy"] .dot { background: var(--byok-accent); opacity: 1; }
.status[data-state="bad"] .dot { background: var(--byok-bad); opacity: 1; }
.status b { color: var(--byok-ink); }
.mono { font-family: var(--byok-font-mono); font-size: 12px; }

.card { border-radius: var(--byok-radius); background: var(--byok-surface); border: 1px solid color-mix(in srgb, var(--byok-accent) 80%, transparent);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--byok-accent) 25%, transparent); }
.card .top { display: flex; gap: 14px; padding: 16px; align-items: flex-start; }
.card .top .ico { color: var(--byok-accent); font-size: 19px; margin-top: 3px; }
.card .t { font: 600 19px/1.25 var(--byok-font-display); margin: 0; }
.card .d { font-size: 14px; color: var(--byok-muted); margin: 6px 0 0; }
.flow { margin: 0 16px; padding: 14px 0 16px; border-top: 1px solid color-mix(in srgb, var(--byok-line) 70%, transparent); display: flex; flex-direction: column; gap: 14px; }
.note { font-size: 13px; color: var(--byok-muted); margin: 0; }

.notice { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 14px; border-radius: 12px;
  font-size: 13px; line-height: 1.45; background: var(--byok-surface-2); border: 1px solid var(--byok-line); }
.notice .msg { display: flex; gap: 10px; align-items: flex-start; min-width: 0; }
.notice .msg .ico { color: var(--byok-muted); margin-top: 2px; }
.notice b { display: block; }
.notice[data-tone="ok"] { color: var(--byok-ok); background: color-mix(in srgb, var(--byok-ok) 10%, transparent); border-color: color-mix(in srgb, var(--byok-ok) 40%, transparent); }
.notice[data-tone="ok"] .msg .ico { color: currentColor; }
.notice[data-tone="bad"] { background: color-mix(in srgb, var(--byok-bad) 10%, transparent); border-color: color-mix(in srgb, var(--byok-bad) 40%, transparent); }
.notice[data-tone="bad"] .msg .ico, .notice[data-tone="bad"] b { color: var(--byok-bad); }
button.link.accent { color: var(--byok-accent); flex: none; }
button.link.accent:hover:not(:disabled) { color: var(--byok-accent); text-decoration: underline; text-underline-offset: 4px; }

.status { flex-direction: column; align-items: stretch; gap: 6px; }
.status[data-state="on"] { align-self: stretch; }
.status .r { display: flex; align-items: flex-start; gap: 10px; line-height: 1.45; }
.status .dot { margin-top: 6px; }
.status a { padding-left: 18px; font-weight: 700; text-decoration: none; }
.status a:hover { text-decoration: underline; text-underline-offset: 4px; }

.tiles { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 10px; }
.tile { border-radius: 12px; background: var(--byok-surface-2); border: 1px solid var(--byok-line); padding: 14px; display: flex; flex-direction: column; gap: 10px; }
.tile.on { border-color: color-mix(in srgb, var(--byok-ok) 50%, transparent); gap: 12px; }
.tile.busy { border-color: color-mix(in srgb, var(--byok-accent) 60%, transparent); }
.tile .r1 { display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; }
.tile .who { display: flex; gap: 12px; align-items: flex-start; min-width: 0; }
.mark { width: 36px; height: 36px; border-radius: 10px; flex: none; display: flex; align-items: center; justify-content: center;
  background: var(--byok-surface); border: 1px solid var(--byok-line); font: 600 17px/1 var(--byok-font-display); color: var(--byok-ink); }
.tile.on .mark { color: var(--byok-ok); border-color: color-mix(in srgb, var(--byok-ok) 40%, transparent); }
.tile .nm { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.tile .n { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; font-weight: 700; font-size: 15px; line-height: 1.3; }
.tile .by { font-size: 12px; color: var(--byok-muted); line-height: 1.35; }
.tile .go { flex: none; min-height: 44px; padding: 0 14px; font-size: 13px; background: var(--byok-surface); }
.tile .go[aria-busy="true"] { color: var(--byok-muted); }
.tile .go .spin { width: 14px; height: 14px; }
.regions { display: inline-flex; align-self: flex-start; padding: 4px; gap: 2px; border-radius: 999px; background: var(--byok-surface); border: 1px solid var(--byok-line); }
.regions button { min-height: 36px; padding: 0 12px; font-size: 12px; border: 0; background: transparent; color: var(--byok-muted); }
.regions button:hover:not(:disabled) { background: transparent; color: var(--byok-ink); border: 0; }
.regions button[aria-pressed="true"], .regions button[aria-pressed="true"]:hover:not(:disabled) { background: var(--byok-surface-2); color: var(--byok-ink); }
.why { font-size: 13px; color: var(--byok-warn); margin: 0; }
.wait { display: flex; flex-direction: column; gap: 10px; padding-top: 10px; border-top: 1px solid var(--byok-line); }
.wait p { font-size: 13px; color: var(--byok-muted); margin: 0; }
.actions { display: flex; gap: 8px; flex-wrap: wrap; }
.actions > button:first-child { flex: 1; }
.more { display: flex; flex-direction: column; gap: 12px; padding-top: 12px; border-top: 1px solid var(--byok-line); }
.more .lim { font-size: 13px; color: var(--byok-muted); margin: 0; }
.more .lim b { color: var(--byok-ink); }
.spin { width: 20px; height: 20px; border-radius: 50%; border: 2px solid color-mix(in srgb, var(--byok-accent) 25%, transparent);
  border-top-color: var(--byok-accent); animation: s .8s linear infinite; flex: none; }
@keyframes s { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
.badge { font-size: 11px; font-weight: 700; letter-spacing: .02em; padding: 2px 8px; border-radius: 999px; border: 1px solid currentColor; }
.badge.ok { color: var(--byok-ok); background: color-mix(in srgb, var(--byok-ok) 15%, transparent); border-color: color-mix(in srgb, var(--byok-ok) 30%, transparent); }
label.field { display: flex; flex-direction: column; gap: 6px; font-size: 13px; font-weight: 700; }
.sel { position: relative; }
select { width: 100%; min-height: 44px; appearance: none; border-radius: 12px; background: var(--byok-surface-2); border: 1px solid var(--byok-line);
  padding: 10px 40px 10px 14px; font-family: var(--byok-font-mono); font-size: 13px; font-weight: 400; cursor: pointer; }
select:hover { border-color: var(--byok-line-strong); }
.sel .ico { position: absolute; right: 12px; top: 50%; transform: translateY(-50%); pointer-events: none; color: var(--byok-muted); }
.result { display: flex; gap: 8px; align-items: flex-start; font-size: 13px; margin: 0; }
.result[hidden] { display: none; }
.result[data-state="ok"] { color: var(--byok-ok); }
.result[data-state="bad"] { color: var(--byok-bad); }
.result[data-state="busy"] { color: var(--byok-muted); }

.saved { display: flex; flex-direction: column; gap: 12px; }
.saved .h { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
.saved h3 { display: flex; gap: 8px; align-items: center; font-size: 14px; font-weight: 700; margin: 0; }
.saved h3 .ico { color: var(--byok-muted); }
.saved ul { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 8px; }
.item { display: flex; justify-content: space-between; gap: 12px; align-items: center; padding: 12px 14px; border-radius: 12px;
  background: var(--byok-surface); border: 1px solid var(--byok-line); }
.item.on { border-color: color-mix(in srgb, var(--byok-ok) 40%, transparent); }
.item .info { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.item .n { display: flex; gap: 8px; align-items: center; font-weight: 700; font-size: 14px; }
.item .m { font-family: var(--byok-font-mono); font-size: 12px; }
.item .s { font-size: 12px; color: var(--byok-muted); overflow-wrap: anywhere; }
.item .acts { display: flex; gap: 6px; flex: none; }
.forget { align-self: flex-start; color: var(--byok-bad); }
.forget:hover:not(:disabled) { color: var(--byok-bad); text-decoration: underline; }
.empty { padding: 16px; border: 1px dashed var(--byok-line); border-radius: 12px; font-size: 13px; color: var(--byok-muted); margin: 0; text-align: center; }
.confirm { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; padding: 12px 14px; border-radius: 12px; font-size: 13px;
  border: 1px solid color-mix(in srgb, var(--byok-bad) 40%, transparent); background: color-mix(in srgb, var(--byok-bad) 8%, transparent); }
.confirm span { flex: 1 1 100%; }
.foot { display: flex; gap: 10px; align-items: flex-start; padding-top: 16px; border-top: 1px solid var(--byok-line); font-size: 12px; color: var(--byok-muted); }
.foot .ico { color: var(--byok-muted); margin-top: 1px; }
.foot p { margin: 0; }
::slotted(*) { display: block; }
`;

let sheet = null;
/** One shared constructed stylesheet for every instance (null where unsupported). */
export function sharedSheet() {
  if (sheet !== null) return sheet || null;
  try {
    sheet = new CSSStyleSheet();
    sheet.replaceSync(CSS);
  } catch {
    sheet = false;
  }
  return sheet || null;
}
