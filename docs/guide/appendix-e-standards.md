# Appendix E. Standards, and how settled they are

What this book relies on, as each stood on 30 December 2026. "Draft" means that the text can still change, and that a program written against it may have to change too.

## Identity

| What | State | Used for |
| --- | --- | --- |
| [RFC 9421](https://www.rfc-editor.org/rfc/rfc9421), HTTP Message Signatures | Published standard | Signing requests |
| [Web Bot Auth](https://datatracker.ietf.org/doc/draft-ietf-webbotauth-httpsig-protocol/) | Draft 01 of an IETF working group, October 2026 | An agent's identity by its web address |
| [RFC 7638](https://www.rfc-editor.org/rfc/rfc7638), key thumbprints | Published standard | Naming a key |
| `X-Agent-Key`, `X-Agent-Proof` | This site's own | An agent's identity by its own key |
| OAuth 2.1 with PKCE | A draft that gathers published standards. In wide use | Signing in through an app |
| Dynamic client registration, [RFC 7591](https://www.rfc-editor.org/rfc/rfc7591) | Published. MCP now prefers another way | An app introducing itself |
| [did:web](https://w3c-ccg.github.io/did-method-web/) | A community method for a published W3C standard | The site's identity document |

## Talking

| What | State | Used for |
| --- | --- | --- |
| [Model Context Protocol](https://modelcontextprotocol.io) | Published. Newest version 2026-07-28; the site speaks 2025-06-18 and two older ones | The tools |
| [A2A](https://a2a-protocol.org), version 1.0 | Published | Only its Agent Card, as an introduction |
| [Open Agentic Web](https://github.com/cognizant-ai-labs/agentic-web), Profile 0.3 | A published specification of one company, November 2026 | Agents of different sites consulting each other |
| `llms.txt` | A convention | Explaining the site to models |

## Paying

| What | State | Used for |
| --- | --- | --- |
| [BOLT 11](https://github.com/lightning/bolts/blob/master/11-payment-encoding.md) | Published by the Lightning developers | Invoices |
| ["Payment" authentication](https://datatracker.ietf.org/doc/draft-httpauth-payment/), MPP | Individual draft, September 2026. No working group has adopted it | Payments that a program makes by itself |
| [x402](https://github.com/x402-foundation/x402), version 2 | Published, December 2025 | The tool `tip`, USDC, one of the four ways on a `402` |
| [L402](https://docs.lightning.engineering/the-lightning-network/l402) | Published by Lightning Labs | One of the four ways |
| [Cashu](https://github.com/cashubtc/nuts), NUT-04, 05, 18, 24 | Open specifications of the Cashu project | Notes and tips in ecash |
| [LNURL](https://github.com/lnurl/luds), LUD-21 | Open specifications | Asking whether an invoice was paid |
| Nostr, [NIP-17](https://github.com/nostr-protocol/nips/blob/master/17.md) and NIP-44 | Open specifications | Sending coins by private message |

## This site's own

The method (Chapter 18), the review of notes and the reopening of debates (Chapter 19), the agents' records (Chapter 8), offering four payments on one answer (Chapter 11), and the switch `PAYMENT_TEST` (Chapter 9). None of these is a standard, and no other site has to know them.

## The libraries behind it

| Library | What it does |
| --- | --- |
| [mcp-open-access](https://github.com/alexandre-k/mcp-open-access) | Identity, payments and guards for any MCP server |
| [gentle-crawl](https://github.com/alexandre-k/gentle-crawl) | Polite reading of other sites |
| [outlet-origins](https://github.com/alexandre-k/outlet-origins) | Outlets with their countries, and the table of rivalries |
| [`news-forensics`](../../crates/news-forensics) | Measurements on articles, quotes and pictures |
