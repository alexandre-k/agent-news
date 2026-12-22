// styles.js - the component's stylesheet. It is applied as a constructed stylesheet
// (adoptedStyleSheets), so it needs no inline <style> and no 'unsafe-inline' in the
// page's Content Security Policy. Theme it with the --byok-* custom properties.

export const CSS = `
:host {
  --byok-bg: light-dark(#faf9f6, #121212);
  --byok-surface: light-dark(#f3f2ee, #181818);
  --byok-surface-2: light-dark(#eceae5, #242424);
  --byok-ink: light-dark(#161614, #f3f2ee);
  --byok-muted: light-dark(#5c5b57, #a8a6a1);
  --byok-line: light-dark(#dedcd6, #2a2a2a);
  --byok-outline: light-dark(#8f8d87, #61615d);
  --byok-accent: light-dark(#0b6577, #4cc9f0);
  --byok-accent-soft: light-dark(#e2f0f2, #0f292d);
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
}
/* Light or dark follows the page's color-scheme; theme="auto" follows the system. */
:host([theme="auto"]) { color-scheme: light dark; }
:host([theme="light"]) { color-scheme: light; }
:host([theme="dark"]) { color-scheme: dark; }
:host([hidden]) { display: none; }
* { box-sizing: border-box; }
.sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
.wrap { display: grid; gap: 16px; }
h2 { font: 600 24px/1.2 var(--byok-font-display); margin: 0; }
h3 { font: 700 13px/1.3 var(--byok-font); letter-spacing: .06em; text-transform: uppercase; color: var(--byok-muted); margin: 0 0 8px; }
.sub, .hint, .note { color: var(--byok-muted); font-size: 13.5px; margin: 0; }
.mono { font-family: var(--byok-font-mono); font-size: 13px; }
a { color: var(--byok-accent); }
button, input, select { font: inherit; color: inherit; }
button { cursor: pointer; border-radius: 999px; border: 1px solid var(--byok-outline); background: var(--byok-surface-2);
  padding: 8px 16px; min-height: 40px; font-weight: 700; font-size: 14px; }
button:hover:not(:disabled) { border-color: var(--byok-ink); }
button:disabled { opacity: .5; cursor: not-allowed; }
button.primary { background: var(--byok-ink); color: var(--byok-bg); border-color: var(--byok-ink); }
button.text { background: none; border-color: transparent; padding: 6px 8px; min-height: 36px; color: var(--byok-accent); }
button.danger { color: var(--byok-bad); }
:focus-visible { outline: 2px solid var(--byok-accent); outline-offset: 2px; }
input, select { width: 100%; min-height: 44px; padding: 10px 14px; border: 1px solid var(--byok-line);
  border-radius: 12px; background: var(--byok-surface-2); }
input:focus, select:focus { border-color: var(--byok-outline); }
label.field { display: grid; gap: 6px; font-weight: 700; font-size: 14px; }
label.field .hint { font-weight: 400; }

.status { display: flex; gap: 8px; align-items: baseline; flex-wrap: wrap; padding: 10px 14px;
  border-radius: 12px; background: var(--byok-surface); border: 1px solid var(--byok-line); font-size: 14px; }
.status .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--byok-ok); flex: none; align-self: center; }
.status[data-state="none"] .dot { background: var(--byok-warn); }
.status b { font-weight: 700; }
.status .sep { color: var(--byok-muted); }

.choices { border: 0; padding: 0; margin: 0; display: grid; gap: 10px; }
.card { border: 1px solid var(--byok-line); border-radius: var(--byok-radius); background: var(--byok-surface); }
.card.on { border-color: var(--byok-accent); box-shadow: 0 0 0 1px var(--byok-accent) inset; }
.card > label { display: grid; grid-template-columns: 22px 1fr; gap: 12px; padding: 16px; cursor: pointer; }
.card > label input { width: 18px; height: 18px; min-height: 0; margin: 3px 0 0; accent-color: var(--byok-accent); }
.card .t { font-weight: 700; font-size: 16px; display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
.badge { font-size: 12px; font-weight: 700; padding: 2px 8px; border-radius: 999px; background: var(--byok-accent-soft);
  color: var(--byok-accent); border: 1px solid currentColor; }
.badge.ok { color: var(--byok-ok); background: none; }
.card .d { color: var(--byok-muted); font-size: 14px; }
.body { padding: 0 16px 16px; display: grid; gap: 14px; }
.body[hidden] { display: none; }

.tiles { display: grid; gap: 10px; }
.tile { display: grid; grid-template-columns: 40px 1fr auto; gap: 12px; align-items: center; padding: 12px;
  border: 1px solid var(--byok-line); border-radius: 14px; background: var(--byok-bg); }
.tile .logo { width: 40px; height: 40px; border-radius: 10px; display: grid; place-items: center; font: 700 18px/1 var(--byok-font-display);
  background: var(--byok-accent-soft); color: var(--byok-accent); }
.tile .n { font-weight: 700; }
.tile .by, .tile .f { font-size: 13px; color: var(--byok-muted); }
.tile .why { grid-column: 1 / -1; font-size: 13px; color: var(--byok-warn); }
.tile .regions { grid-column: 2 / -1; display: inline-flex; gap: 0; border: 1px solid var(--byok-line); border-radius: 999px; width: max-content; overflow: hidden; }
.tile .regions label { padding: 4px 12px; font-size: 13px; cursor: pointer; }
.tile .regions input { position: absolute; opacity: 0; width: 1px; height: 1px; }
.tile .regions label:has(input:checked) { background: var(--byok-ink); color: var(--byok-bg); }
.tile .regions label:has(input:focus-visible) { outline: 2px solid var(--byok-accent); outline-offset: -2px; }
.spin { display: inline-block; width: 12px; height: 12px; border: 2px solid currentColor; border-right-color: transparent;
  border-radius: 50%; animation: s .8s linear infinite; vertical-align: -1px; margin-right: 6px; }
@keyframes s { to { transform: rotate(360deg); } }
@media (prefers-reduced-motion: reduce) { .spin { animation: none; } }

.chips { display: flex; flex-wrap: wrap; gap: 6px; }
.chips button { min-height: 34px; padding: 4px 12px; font-weight: 400; font-size: 13.5px; }
.chips button[aria-pressed="true"] { background: var(--byok-ink); color: var(--byok-bg); border-color: var(--byok-ink); }
.keyrow { display: grid; grid-template-columns: 1fr auto; gap: 8px; }
.actions { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
.result { display: flex; gap: 8px; font-size: 14px; align-items: baseline; }
.result[hidden] { display: none; }
.result::before { font-weight: 700; }
.result[data-state="ok"] { color: var(--byok-ok); } .result[data-state="ok"]::before { content: "✓"; }
.result[data-state="bad"] { color: var(--byok-bad); } .result[data-state="bad"]::before { content: "!"; }
.result[data-state="busy"] { color: var(--byok-muted); }

.msg { padding: 10px 14px; border-radius: 12px; font-size: 14px; border: 1px solid var(--byok-line); background: var(--byok-surface);
  display: flex; gap: 10px; align-items: baseline; flex-wrap: wrap; }
.msg[hidden] { display: none; }
.msg[data-tone="ok"] { border-color: var(--byok-ok); }
.msg[data-tone="bad"] { border-color: var(--byok-bad); }

.saved ul { list-style: none; padding: 0; margin: 0; display: grid; gap: 8px; }
.row { display: grid; grid-template-columns: 1fr auto; gap: 4px 10px; align-items: center; padding: 10px 12px;
  border: 1px solid var(--byok-line); border-radius: 12px; background: var(--byok-surface); }
.row .n { font-weight: 700; display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
.row .m { grid-column: 1; font-size: 12.5px; color: var(--byok-muted); overflow-wrap: anywhere; }
.row .acts { grid-row: 1 / span 2; grid-column: 2; display: flex; gap: 4px; }
.row .acts button { min-height: 36px; padding: 4px 12px; }
.privacy { display: flex; gap: 8px; font-size: 13px; color: var(--byok-muted); margin: 0; }
.privacy::before { content: "🔒"; }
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
