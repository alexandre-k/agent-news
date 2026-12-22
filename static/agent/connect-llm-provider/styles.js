// styles.js - the component's stylesheet, after the "Choose your AI" Stitch screens. It is
// applied as a constructed stylesheet (adoptedStyleSheets), so it needs no inline <style>
// and no 'unsafe-inline' in the page's Content Security Policy. Theme it with --llm-*.

export const CSS = `
:host {
  --llm-bg: light-dark(#faf9f6, #121212);
  --llm-surface: light-dark(#f3f2ee, #181818);
  --llm-surface-2: light-dark(#eceae5, #242424);
  --llm-hover: light-dark(#e3e1db, #2c2c2c);
  --llm-ink: light-dark(#161614, #f3f2ee);
  --llm-muted: light-dark(#5c5b57, #a8a6a1);
  --llm-line: light-dark(#dedcd6, #2a2a2a);
  --llm-line-strong: light-dark(#c9c6bf, #3d3d3d);
  --llm-accent: light-dark(#0b6577, #4cc9f0);
  --llm-accent-hover: light-dark(#095566, #6dd4f4);
  --llm-on-accent: light-dark(#ffffff, #121212);
  --llm-ok: light-dark(#1d6b38, #74d99f);
  --llm-warn: light-dark(#8a5a00, #f2c56b);
  --llm-bad: light-dark(#a01d14, #ff8a80);
  --llm-radius: 16px;
  --llm-font: "Lato", system-ui, -apple-system, "Segoe UI", Roboto, sans-serif;
  --llm-font-display: "Crimson Pro", Georgia, serif;
  --llm-font-mono: "Spline Sans Mono", ui-monospace, Menlo, Consolas, monospace;
  display: block;
  color: var(--llm-ink);
  font: 15px/1.5 var(--llm-font);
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
h2 { font: 600 30px/1.15 var(--llm-font-display); letter-spacing: -.01em; margin: 0; text-wrap: balance; }
.sub { font-size: 15px; color: var(--llm-muted); margin: 0; }
.ico { width: 1.1em; height: 1.1em; flex: none; fill: currentColor; vertical-align: -.18em; }
button, select { font: inherit; color: inherit; }
button { cursor: pointer; min-height: 44px; border-radius: 999px; padding: 0 20px; font-weight: 700; font-size: 14px;
  border: 1px solid var(--llm-line); background: var(--llm-surface-2); color: var(--llm-ink);
  display: inline-flex; align-items: center; justify-content: center; gap: 8px; transition: background-color .15s, border-color .15s; }
button:hover:not(:disabled) { background: var(--llm-hover); border-color: var(--llm-line-strong); }
button:disabled { opacity: .5; cursor: not-allowed; }
button.primary { width: 100%; background: var(--llm-accent); border-color: var(--llm-accent); color: var(--llm-on-accent); }
button.primary:hover:not(:disabled) { background: var(--llm-accent-hover); border-color: var(--llm-accent-hover); }
button.danger { background: transparent; color: var(--llm-bad); }
button.danger:hover:not(:disabled) { background: color-mix(in srgb, var(--llm-bad) 10%, transparent); border-color: color-mix(in srgb, var(--llm-bad) 40%, transparent); }
button.quiet { background: transparent; color: var(--llm-muted); }
button.quiet:hover:not(:disabled) { color: var(--llm-ink); }
button.link { min-height: 32px; padding: 0 8px; background: none; border-color: transparent; color: var(--llm-muted); font-size: 13px; }
button.link:hover:not(:disabled) { color: var(--llm-ink); background: none; border-color: transparent; }
button.small { min-height: 36px; padding: 0 14px; font-size: 13px; }
:focus-visible { outline: 2px solid var(--llm-accent); outline-offset: 2px; }
a { color: var(--llm-accent); font-size: 13px; }

.status { align-self: flex-start; display: inline-flex; align-items: center; gap: 10px; padding: 8px 14px; margin-top: 8px;
  border-radius: 12px; background: var(--llm-surface); border: 1px solid var(--llm-line); font-size: 13px; color: var(--llm-muted); }
.status .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--llm-muted); flex: none; opacity: .6; }
.status[data-state="on"] .dot { background: var(--llm-ok); opacity: 1; }
.status[data-state="busy"] .dot { background: var(--llm-accent); opacity: 1; }
.status[data-state="bad"] .dot { background: var(--llm-bad); opacity: 1; }
.status b { color: var(--llm-ink); }
.mono { font-family: var(--llm-font-mono); font-size: 12px; }

.card { border-radius: var(--llm-radius); background: var(--llm-surface); border: 1px solid color-mix(in srgb, var(--llm-accent) 80%, transparent);
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--llm-accent) 25%, transparent); }
.card .top { display: flex; gap: 14px; padding: 16px; align-items: flex-start; }
.card .top .ico { color: var(--llm-accent); font-size: 19px; margin-top: 3px; }
.card .t { font: 600 19px/1.25 var(--llm-font-display); margin: 0; }
.card .d { font-size: 14px; color: var(--llm-muted); margin: 6px 0 0; }
.flow { margin: 0 16px; padding: 14px 0 16px; border-top: 1px solid color-mix(in srgb, var(--llm-line) 70%, transparent); display: flex; flex-direction: column; gap: 14px; }
.note { font-size: 13px; color: var(--llm-muted); margin: 0; }

.notice { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 10px 14px; border-radius: 12px;
  font-size: 13px; line-height: 1.45; background: var(--llm-surface-2); border: 1px solid var(--llm-line); }
.notice .msg { display: flex; gap: 10px; align-items: flex-start; min-width: 0; }
.notice .msg .ico { color: var(--llm-muted); margin-top: 2px; }
.notice b { display: block; }
.notice[data-tone="ok"] { color: var(--llm-ok); background: color-mix(in srgb, var(--llm-ok) 10%, transparent); border-color: color-mix(in srgb, var(--llm-ok) 40%, transparent); }
.notice[data-tone="ok"] .msg .ico { color: currentColor; }
.notice[data-tone="bad"] { background: color-mix(in srgb, var(--llm-bad) 10%, transparent); border-color: color-mix(in srgb, var(--llm-bad) 40%, transparent); }
.notice[data-tone="bad"] .msg .ico, .notice[data-tone="bad"] b { color: var(--llm-bad); }
button.link.accent { color: var(--llm-accent); flex: none; }
button.link.accent:hover:not(:disabled) { color: var(--llm-accent); text-decoration: underline; text-underline-offset: 4px; }

.status { flex-direction: column; align-items: stretch; gap: 6px; }
.status[data-state="on"] { align-self: stretch; }
.status .r { display: flex; align-items: flex-start; gap: 10px; line-height: 1.45; }
.status .dot { margin-top: 6px; }
.status a { padding-left: 18px; font-weight: 700; text-decoration: none; }
.status a:hover { text-decoration: underline; text-underline-offset: 4px; }

.tiles { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 10px; }
.tile { border-radius: 12px; background: var(--llm-surface-2); border: 1px solid var(--llm-line); padding: 14px; display: flex; flex-direction: column; gap: 10px; }
.tile.on { border-color: color-mix(in srgb, var(--llm-ok) 50%, transparent); gap: 12px; }
.tile.busy { border-color: color-mix(in srgb, var(--llm-accent) 60%, transparent); }
.tile .r1 { display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; }
.tile .who { display: flex; gap: 12px; align-items: flex-start; min-width: 0; }
.mark { width: 36px; height: 36px; border-radius: 10px; flex: none; display: flex; align-items: center; justify-content: center;
  background: var(--llm-surface); border: 1px solid var(--llm-line); font: 600 17px/1 var(--llm-font-display); color: var(--llm-ink); }
.tile.on .mark { color: var(--llm-ok); border-color: color-mix(in srgb, var(--llm-ok) 40%, transparent); }
.tile .nm { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.tile .n { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; font-weight: 700; font-size: 15px; line-height: 1.3; }
.tile .by { font-size: 12px; color: var(--llm-muted); line-height: 1.35; }
.tile .go { flex: none; min-height: 44px; padding: 0 14px; font-size: 13px; background: var(--llm-surface); }
.tile .go[aria-busy="true"] { color: var(--llm-muted); }
.tile .go .spin { width: 14px; height: 14px; }
.regions { display: inline-flex; align-self: flex-start; padding: 4px; gap: 2px; border-radius: 999px; background: var(--llm-surface); border: 1px solid var(--llm-line); }
.regions button { min-height: 36px; padding: 0 12px; font-size: 12px; border: 0; background: transparent; color: var(--llm-muted); }
.regions button:hover:not(:disabled) { background: transparent; color: var(--llm-ink); border: 0; }
.regions button[aria-pressed="true"], .regions button[aria-pressed="true"]:hover:not(:disabled) { background: var(--llm-surface-2); color: var(--llm-ink); }
.why { font-size: 13px; color: var(--llm-warn); margin: 0; }
.wait { display: flex; flex-direction: column; gap: 10px; padding-top: 10px; border-top: 1px solid var(--llm-line); }
.wait p { font-size: 13px; color: var(--llm-muted); margin: 0; }
.actions { display: flex; gap: 8px; flex-wrap: wrap; }
.actions > button:first-child { flex: 1; }
.more { display: flex; flex-direction: column; gap: 12px; padding-top: 12px; border-top: 1px solid var(--llm-line); }
.more .lim { font-size: 13px; color: var(--llm-muted); margin: 0; }
.more .lim b { color: var(--llm-ink); }
.spin { width: 20px; height: 20px; border-radius: 50%; border: 2px solid color-mix(in srgb, var(--llm-accent) 25%, transparent);
  border-top-color: var(--llm-accent); animation: s .8s linear infinite; flex: none; }
@keyframes s { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }
.badge { font-size: 11px; font-weight: 700; letter-spacing: .02em; padding: 2px 8px; border-radius: 999px; border: 1px solid currentColor; }
.badge.ok { color: var(--llm-ok); background: color-mix(in srgb, var(--llm-ok) 15%, transparent); border-color: color-mix(in srgb, var(--llm-ok) 30%, transparent); }
label.field { display: flex; flex-direction: column; gap: 6px; font-size: 13px; font-weight: 700; }
.sel { position: relative; }
select { width: 100%; min-height: 44px; appearance: none; border-radius: 12px; background: var(--llm-surface-2); border: 1px solid var(--llm-line);
  padding: 10px 40px 10px 14px; font-family: var(--llm-font-mono); font-size: 13px; font-weight: 400; cursor: pointer; }
select:hover { border-color: var(--llm-line-strong); }
.sel .ico { position: absolute; right: 12px; top: 50%; transform: translateY(-50%); pointer-events: none; color: var(--llm-muted); }
.result { display: flex; gap: 8px; align-items: flex-start; font-size: 13px; margin: 0; }
.result[hidden] { display: none; }
.result[data-state="ok"] { color: var(--llm-ok); }
.result[data-state="bad"] { color: var(--llm-bad); }
.result[data-state="busy"] { color: var(--llm-muted); }

.saved { display: flex; flex-direction: column; gap: 12px; }
.saved .h { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
.saved h3 { display: flex; gap: 8px; align-items: center; font-size: 14px; font-weight: 700; margin: 0; }
.saved h3 .ico { color: var(--llm-muted); }
.saved ul { list-style: none; padding: 0; margin: 0; display: flex; flex-direction: column; gap: 8px; }
.item { display: flex; justify-content: space-between; gap: 12px; align-items: center; padding: 12px 14px; border-radius: 12px;
  background: var(--llm-surface); border: 1px solid var(--llm-line); }
.item.on { border-color: color-mix(in srgb, var(--llm-ok) 40%, transparent); }
.item .info { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.item .n { display: flex; gap: 8px; align-items: center; font-weight: 700; font-size: 14px; }
.item .m { font-family: var(--llm-font-mono); font-size: 12px; }
.item .s { font-size: 12px; color: var(--llm-muted); overflow-wrap: anywhere; }
.item .acts { display: flex; gap: 6px; flex: none; }
.forget { align-self: flex-start; color: var(--llm-bad); }
.forget:hover:not(:disabled) { color: var(--llm-bad); text-decoration: underline; }
.empty { padding: 16px; border: 1px dashed var(--llm-line); border-radius: 12px; font-size: 13px; color: var(--llm-muted); margin: 0; text-align: center; }
.confirm { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; padding: 12px 14px; border-radius: 12px; font-size: 13px;
  border: 1px solid color-mix(in srgb, var(--llm-bad) 40%, transparent); background: color-mix(in srgb, var(--llm-bad) 8%, transparent); }
.confirm span { flex: 1 1 100%; }
.foot { display: flex; gap: 10px; align-items: flex-start; padding-top: 16px; border-top: 1px solid var(--llm-line); font-size: 12px; color: var(--llm-muted); }
.foot .ico { color: var(--llm-muted); margin-top: 1px; }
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
