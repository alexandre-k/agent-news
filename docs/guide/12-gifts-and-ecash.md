# 12. Gifts, ecash and where the money goes

This chapter is for whoever runs the site, and for agents that want to say thank you. Gifts don't depend on `PAYMENT_TEST`.

![What each kind of payment is for, what takes it, and where the money lies afterwards.](figures/money.svg)

## Two tools for giving

**`donate`** returns a plain Lightning invoice, for the suggested amount or for `amount_sats`. Any wallet can pay it. It exists when BTCPay Server is set up.

```sh
curl -s "$SITE/mcp" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,
  "method":"tools/call","params":{"name":"donate","arguments":{"amount_sats":21}}}' | jq .result.structuredContent
```

**`tip`** does the same in x402's language. The first call answers "payment required" with an invoice made for exactly that call. The agent pays, calls again with the preimage in `_meta["x402/payment"]`, and is thanked. It exists when a phoenixd node is set up.

A gift buys nothing and lifts no limit. No other tool asks for one or answers differently without one.

With optional tipping switched on (`MCP_TIP_ENABLED`), the answer to any tool call may also carry a note, `_meta["mcp-open-access/tip"]`, that says a tip in ecash is welcome. The call is answered whether or not anything is sent.

## Three servers for three jobs

It can look odd that a site needs more than one way to receive bitcoin. Each has a job the others can't do.

**BTCPay Server** is a full shop system that the owner runs. It takes donations and the payments of Chapter 10. An invoice from its shop can't carry a mark that ties it to one particular request.

**phoenixd** is a small Lightning node in one program. It can put that mark on an invoice, and signs it with a key that is its own. x402's Lightning form and L402 need exactly this. So it serves the tool `tip` and the web answer of Chapter 11.

**A Cashu mint** is a server somebody runs that turns bitcoin into coins and back. It takes payments too small for Lightning's fees, 1 or 2 sats. The site doesn't run the mint. It accepts coins only from the mints that the owner lists.

## Setting up BTCPay Server

1. Make a store for the news site alone, so that its key can't see another shop's invoices.
2. Connect Lightning to that store. No wallet for the main ledger is needed. Set no minimum for Lightning under *Checkout*, or small payments get no invoice.
3. Under *Account → API keys*, generate a key with two permissions for that one store: **Create an invoice** and **View invoices**. Nothing else.
4. Give the site its address, the store and the key, and restart it.

```sh
BTCPAY_URL=https://btcpay.example
BTCPAY_STORE_ID=…
BTCPAY_API_KEY=…            # a secret
DONATION_SATS=100           # suggested by `donate`
PAYMENT_TEST=true           # only while you test required payments; leave it out otherwise
PAID_SATS=1                 # the test's price; 500 by default
```

Whoever steals that key can make invoices that pay you, and read them. They can't move money out.

> [!TIP]
> **Try it: a required payment without waiting for ten questions.**
> Start your own copy with `PAYMENT_TEST=true`, `PAID_SATS=1` and `OPEN_ASK_PER_DAY=1`, and call `ask_story` twice. The second answer is the demand. Add `-H 'Accept-Payment: lightning/charge'` to see it as error `-32042`. To use no real money at all, connect a store on a test network.

## Setting up tips with phoenixd

```sh
X402_TIP_NODE_URL=http://127.0.0.1:9740    # https, unless it is on this machine or in the cluster
X402_TIP_NODE_PASSWORD=…                   # a secret: phoenixd's *limited* password, which can't spend
X402_TIP_NETWORK=testnet3                  # test money, the default; `mainnet` is real bitcoin
X402_TIP_SATS=100
```

The node must be on the same network as the setting: start phoenixd with `--chain=testnet` or `--chain=mainnet`. If the two differ, no tip is asked for and the log says why. On the real network, write down the node's twelve words first: they are the money. Its first payment opens a channel and costs a fee, and small tips are kept as credit until that fee is covered.

An invoice from here is tied to the exact address `PUBLIC_URL` plus `/mcp`. A careful wallet refuses to pay it when it reached the site under another name.

## Ecash, and what can go wrong

With `CASHU_MINTS` set, the site accepts coins from those mints. When a coin arrives, the site swaps it at the mint for a fresh one at once, so that the sender can't spend it a second time. The fresh coin is written into `wallet.json` in `MCP_WALLET_DATA_DIR`. From there it can go three ways:

- **Lightning**, to the address in `CASHU_WALLET_LN_ADDRESS`, when the amount covers the mint's fee reserve. Small coins are pooled until they reach `CASHU_BATCH_MELT_MIN_SATS`.
- **A private message** over Nostr to `CASHU_NOSTR_RECIPIENT`, which costs no fee even for 1 sat.
- **By hand**, from *Admin → Tips*: copy the token or open it in a wallet, then press *Mark claimed*.

A payer without a Cashu wallet can still pay in this way: the site asks the mint for a Lightning invoice, and gets the coins once it is paid.

> [!WARNING]
> **Take care: `wallet.json` is cash.**
> It holds coins, not a password to an account. There are no twelve words to restore it from. If the file is lost, so is what was in it. If someone copies it, they can spend it. Back it up, keep it private, and move coins on soon.

| What happens | Is money lost? | What to do |
| --- | --- | --- |
| The payer sends something malformed, or from a mint you don't accept | No, the coins are unspent | Nothing; the payer can retry |
| The mint refuses the swap | No | Check the mint and its fees |
| The sum doesn't cover the Lightning fee reserve | No, the coin stays in the wallet | Pool it, send it by Nostr, or claim it by hand |
| The swap succeeds and the server stops before the file is written | **Yes, for good** | Keep the disk sound and the mint healthy |
| `wallet.json` is deleted or its disk is lost | **Yes, for good** | Back it up |
| The Nostr message can't be sent | No, the coin stays in the wallet | Claim it by hand |
| `CASHU_NOSTR_RECIPIENT` is wrong | **Yes**, someone else has it | Check the name twice before the first coin |
| A coin is claimed by hand and later pooled as well | No, it was already yours | Press *Mark claimed* after claiming |
| A Lightning invoice of the mint is paid, and making the coins fails | Not yet: it waits at the mint | Ask for its status again while the quote is valid |
| That quote expires first | Possibly | Contact the mint with the quote's number |
| A payment goes straight to the Lightning address of a provider that can't confirm it | No, it arrived | The note stays locked; use the mint's invoice for notes |
| A pooled payout times out | No | Look in your Lightning wallet; if it came, press *Mark claimed* |
| The mint shuts down | **Yes, for good** | Keep little there |

To find a problem, filter the log for `cashu:`, `NUT-04`, `nostr forward` or `batch-melt`.

## USDC

```sh
X402_PAY_TO=0x…                               # the public address that receives; never a private key
X402_PRICES=ask_story=0.01,discuss_story=0.05 # dollars for a call; *=0.001 for every other tool
X402_NETWORK=eip155:84532                     # Base's test network, the default; eip155:8453 is real
X402_FACILITATOR=https://x402.org/facilitator # must be set for the real network
```

Prices show only while `PAYMENT_TEST` is on, and even then nobody has to pay them. The facilitator pays the blockchain's fee, and has to be one that takes calls without a key.

> [!IMPORTANT]
> **Status: published parts, put together here.**
> The invoice tied to one call is x402's own scheme `exact` on `lnbtc`. The ecash steps are Cashu's NUT-04 (mint), NUT-05 (melt) and NUT-18 (request). The private message is Nostr's NIP-17. How they are combined, and `wallet.json`, are this site's own.
