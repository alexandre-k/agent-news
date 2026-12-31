// A small DOM for the page's tests, with what they ask of one.
// As in a browser, append() and replaceChildren() write anything that is not a
// node as text, null included: that is how the bar once came to read "insomnius nullnull".
export class Text { constructor(s) { this.textContent = String(s); } remove() { this.parentElement?.drop(this); } }
export class Elem {
  constructor(tag) { this.tag = tag; this.kids = []; this.attrs = {}; this.on = {}; this.parentElement = null; this.hidden = false; }
  get dataset() {
    const key = (k) => "data-" + k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
    return new Proxy(this.attrs, { get: (a, k) => a[key(k)], set: (a, k, v) => { a[key(k)] = String(v); return true; } });
  }
  get classList() {
    const all = () => new Set(this.className.split(" ").filter(Boolean));
    const put = (c, on) => { const s = all(); if (on) s.add(c); else s.delete(c); this.className = [...s].join(" "); };
    return { contains: (c) => all().has(c), add: (c) => put(c, true), remove: (c) => put(c, false), toggle: put };
  }
  get className() { return this.attrs.class || ""; }
  set className(v) { this.attrs.class = v; }
  get id() { return this.attrs.id || ""; }
  setAttribute(k, v) { this.attrs[k] = String(v); if (k === "hidden") this.hidden = true; }
  getAttribute(k) { return this.attrs[k] ?? null; }
  addEventListener(k, f) { this.on[k] = f; }
  drop(x) { this.kids = this.kids.filter((k) => k !== x); x.parentElement = null; }
  put(at, xs) { for (const x of xs) { const n = x instanceof Elem || x instanceof Text ? x : new Text(x); n.remove(); n.parentElement = this; this.kids.splice(at++, 0, n); } }
  append(...xs) { for (const x of xs) this.put(this.kids.length, [x]); }
  after(...xs) { this.parentElement.put(this.parentElement.kids.indexOf(this) + 1, xs); }
  remove() { this.parentElement?.drop(this); }
  replaceChildren(...xs) { for (const k of [...this.kids]) this.drop(k); this.append(...xs); }
  get firstChild() { return this.kids[0] || null; }
  get nextElementSibling() { const s = this.parentElement.kids; return s[s.indexOf(this) + 1] || null; }
  get isConnected() { let n = this; while (n.parentElement) n = n.parentElement; return n.tag === "html"; }
  get children() { return this.kids.filter((k) => k instanceof Elem); }
  scrollIntoView() { this.seen = true; }
  get all() { return this.kids.filter((k) => k instanceof Elem).flatMap((k) => [k, ...k.all]); }
  cloneNode() { const c = new Elem(this.tag); Object.assign(c.attrs, this.attrs); c.append(...this.kids.map((k) => k instanceof Elem ? k.cloneNode() : new Text(k.textContent))); return c; }
  is(one) {
    return (one.match(/^[a-z]+/i) || [this.tag])[0] === this.tag && [...one.matchAll(/([.#])([\w-]+)|\[([\w-]+)(?:="([^"]*)")?\]/g)]
      .every(([, k, name, attr, v]) => k === "." ? this.classList.contains(name) : k === "#" ? this.id === name : v === undefined ? attr in this.attrs : this.attrs[attr] === v);
  }
  /** Descendants only, and ">" as a space: enough for this file's selectors. */
  querySelectorAll(sel) {
    return this.all.filter((n) => sel.split(",").some((s) => {
      const parts = s.replace(/>/g, " ").trim().split(/\s+/);
      if (!n.is(parts.pop())) return false;
      for (let up = n.parentElement; parts.length; up = up.parentElement) { if (!up) return false; if (up.is(parts[parts.length - 1])) parts.pop(); }
      return true;
    }));
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  set textContent(s) { this.replaceChildren(new Text(s)); }
  get textContent() { return this.kids.map((c) => c.textContent).join(""); }
}
