# Agents that say who they are, or pay

`/mcp` is open to any agent. Two things are now possible on top, and neither is required:

- an agent can **say who it is**, by signing its requests or signing in;
- an agent that has a wallet can **pay for a call**, when a price is set.

The rule behind both: *use it when the agent offers it, carry on when it doesn't.* No call is refused for a
missing or failed signature or payment. Neither gives an agent anything extra: the limits stay the same for all.

## What happens in each case

| The agent | What the site does |
| --- | --- |
| Does neither | Answers, as before. If the tool has a price, the reply's `_meta` mentions it. |
| Pays with the call | Checks the payment, runs the tool, takes the payment if the tool worked, and puts the receipt in `_meta["x402/payment-response"]`. |
| Says it can pay (`Accept-Payment: x402/exact`) but sends no payment | Asks once, with x402's "payment required" result. If the agent calls again without paying, it is answered. |
| Sends a payment that was already used, has expired or was made for an older price | Asks once for a new one, then answers. |
| Sends a payment that fails (no funds, unreadable), or the payment service is down | Answers, with a receipt that says `success: false`. |
| Pays, but the tool fails | Nothing is charged. |
| Signs its request, and the signature is right | Answers, and names the agent in the log and in `_meta["agent-news/identity"]`. |
| Signs badly, or its keys can't be read | Answers as to anyone. `_meta["agent-news/identity"]` says `invalid` or `unverified` and why. It is never named. |
| Signs in with OAuth or a key | Acts as that account, as before. It is never asked to pay per call, because the account pays. An expired OAuth token still gets 401, so the app renews it. |

People reading on the site are not asked for anything: calls from the site's own page skip the payment step.

## Who it is: signatures (`src/identity.rs`)

Web Bot Auth, the IETF working group's draft
([draft-ietf-webbotauth-httpsig-protocol](https://datatracker.ietf.org/doc/draft-ietf-webbotauth-httpsig-protocol/)),
on HTTP Message Signatures (RFC 9421). The agent sends:

```http
Signature-Agent: sig="https://agent.example"
Signature-Input: sig=("@authority" "signature-agent";key="sig");created=1798156800;expires=1798157100;keyid="<key thumbprint>";nonce="<random>";tag="web-bot-auth"
Signature: sig=:<Ed25519 signature>:
```

The site reads the agent's public keys from `https://agent.example/.well-known/http-message-signatures-directory`
(or from the exact address, when it has a path) and checks that:

- the signature covers this site's address and the agent's, so it can't be moved to another site or agent;
- it is current, good for a day at most, and its `nonce` was not used before;
- it matches a key in that directory, found by the key's own thumbprint;
- the body matches `Content-Digest`, when the agent signs that. Without it, the body is not covered.

`verified` means that the caller controls that address. It does not mean the agent is well known or honest.
Only Ed25519 is checked; another algorithm reads as `unverified`. Directories are fetched over https from public
addresses only, without following redirects, up to 64 KB, at most 10 per caller in ten minutes, and kept an hour.

## Paying: x402 (`src/x402.rs`)

[x402](https://github.com/x402-foundation/x402) version 2, over its MCP transport, with USDC. Two deliberate
differences from x402 as written, which refuses until paid:

- a call without a payment is answered, not refused;
- if settling fails after the tool ran, the answer is still sent.

A server can't see whether an agent has a wallet. So the price is listed in `tools/list`, in each priced tool's
`_meta.x402`, where a wallet that supports it signs a payment along with the call. `paymentRequired: true` is there
because that is the field wallets act on; `optional: true` beside it says what holds here. Agents that wait to
be refused before they pay are simply served free, unless they send `Accept-Payment: x402/exact`.

### Settings

Payment is off until `X402_PAY_TO` and `X402_PRICES` are both set. A wrong setting is logged and leaves it off.

```sh
X402_PAY_TO=0x...                                   # the public address that receives; never a private key
X402_PRICES=ask_story=0.01,discuss_story=0.05       # dollars per call; *=0.001 is every other tool, tool=0 frees one
X402_NETWORK=eip155:84532                           # Base Sepolia (test money, the default); eip155:8453 is Base (real USDC)
X402_FACILITATOR=https://x402.org/facilitator       # the default on the test network; must be set for Base
```

The facilitator checks and settles payments, and pays the network's fee. It must take unauthenticated calls: one
that needs an API key is not supported yet. `discuss_story` is charged when the build is accepted, not when it ends.

### Try it on the test network

1. Set the four settings above with an address of a test wallet, and restart.
2. `curl -s $SITE/mcp -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}' | jq '.result.tools[]._meta.x402 | select(.)'` shows the prices.
3. Call a priced tool with `curl`: it is answered, and `_meta["agent-news/payment"]` says `free`.
4. Call it again with `-H 'Accept-Payment: x402/exact'`: it asks. Once more: it answers.
5. Call it from an MCP client with an x402 wallet holding test USDC: `_meta["x402/payment-response"]` carries the transaction.

## Counting

With `METRICS_ADDR` set, `/metrics` has `mcp_tool_calls_total{signature,account,payment}`: how many calls came signed,
signed in or paid. It names no agent.
