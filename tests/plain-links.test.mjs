// Encoded links (Google News redirects, Bluesky content hashes) are left out of the
// assistant's tool replies: they spend the model's context, and assistants' hidden-text
// checks block a whole reply that carries one.
import { test } from "node:test";
import assert from "node:assert/strict";
import { plainLinks } from "../static/agent/site-actions.js";

const GNEWS = "https://news.google.com/rss/articles/CBMikAFBVV95cUxPVGVOekpaaVBWY3lSSElJa0JPS1RMRFVmR3VlSEE3dDdVNVB6cmlSeWxYWFliS1N0cERUd241R2hmRW9TaUo2SkFEenVZSXRlRld3Um03SjEyNDhZZk5GekdGTlMwQ3FNd1FFWm4tSGZnbVpFaDNEYm5naGFhUFUwQjc0QTB1SzZoc1FwRnVVWjk?oc=5";
const CID = "https://cdn.bsky.app/img/avatar_thumbnail/plain/did:plc:4tnunc56jpmenycorkuql2gb/bafkreihxsrzlwbawdkhjavkz7kjnouicimi7ysq4yfe4pt6odwgprg2nfa";
const KEEP = [
  "https://bsky.app/profile/theophite.bsky.social/post/3n56uzqy3as2e",
  "https://mstdn.social/@dadamsda/117826746662552133",
  "https://lh3.googleusercontent.com/J6_coFbogxhRI9iM864NL_liGXvsQp2AupsKei7z0cNNfDvGUmWUy20nuUhkREQyrpY4bEeIBuc=s0-w300",
  "http://localhost:8080/story/2026-12-22-pangram-dishonesty-claims-and-metascience-debate",
];
// A run of 80 or more Base64 characters, as hidden-text checks look for.
const encoded = (v) => /[A-Za-z0-9+/_-]{80,}/.test(JSON.stringify(v));

test("these links carry a long encoded part", () => {
  assert.ok(encoded({ url: GNEWS }));
  assert.ok(encoded({ url: CID }));
});

test("encoded links are left out, others kept", () => {
  const reply = { sources: [{ url: GNEWS }, ...KEEP.map((url) => ({ url }))], photos: [{ url: CID }], text: `read ${GNEWS} first` };
  assert.equal(plainLinks(reply), 3);
  assert.equal(reply.sources[0].url, "");
  assert.deepEqual(reply.sources.slice(1).map((s) => s.url), KEEP);
  assert.equal(reply.photos[0].url, "");
  assert.equal(reply.text, "read https://news.google.com/ first");
  assert.equal(encoded(reply), false);
});
