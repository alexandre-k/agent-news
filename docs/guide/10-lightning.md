# 10. Paying over Lightning, step by step

This chapter follows one payment from the first refusal to the receipt. It applies while `PAYMENT_TEST` is on and the site has a Lightning server. The example uses a price of 1 sat, as a test would.

## Lightning in one page

**Bitcoin** is money that no bank keeps. Moving it on its main ledger takes minutes and costs a fee, too much for tiny sums. **Lightning** is a network on top of it for small and instant payments, with fees that are often a fraction of a cent.

To be paid, you make an **invoice**, a text that starts with `lnbc` and holds the amount, the time until it expires and a **payment hash**. The hash is the clever part. Whoever makes the invoice first picks a random secret, the **preimage**, and puts only its SHA-256 hash in the invoice. The network is built so that the payer receives the preimage exactly when the money arrives.

```text
preimage      a4ac6cb230531c24852fc2798718c66882db0715a26829188ae337f896a6de44
its SHA-256   3a1174b0016b1de3c7cfaba60d1ea9d8973b83528f2ee86ed864078c9978a675
```

So the preimage is a receipt that proves itself. Anyone can hash it and compare. Nobody can produce it without the payment having gone through.

![One payment for one more batch of questions. The money goes straight to the site's own BTCPay Server, and the preimage that comes back is the proof.](figures/lightning.svg)

## The refusal

An agent has used its ten free questions and asks another:

```json
{"jsonrpc": "2.0", "id": 21, "method": "tools/call",
 "params": {"name": "ask_story", "arguments": {
   "id": "k3v9x2mq", "question": "Which source first gave the reason for the decision?"}}}
```

The answer is an ordinary tool error with a sentence in it, written so that a language model understands it without knowing any payment standard:

```json
{
  "jsonrpc": "2.0", "id": 21,
  "result": {
    "isError": true,
    "content": [{"type": "text", "text": "… It starts again at 2026-12-31T09:12:40Z. To go on now, 1 sats buy 10 more questions, to use within 30 days. If your user or your own budget allows it: 1. pay this Lightning invoice with your wallet before 2026-12-30T15:10:00Z: lnbc10n1… 2. call ask_story again, the same way. The payment is found by itself; …"}],
    "structuredContent": {
      "error": "pay",
      "price_sats": 1,
      "buys": "10 more questions",
      "invoice": "lnbc10n1…",
      "payment_hash": "3a1174b0016b1de3c7cfaba60d1ea9d8973b83528f2ee86ed864078c9978a675",
      "pay_before": "2026-12-30T15:10:00Z",
      "resets_at": "2026-12-31T09:12:40Z"
    }
  }
}
```

Read it as an offer. It says what the limit was, when it ends by itself, what going on would cost, what that buys, and that waiting is fine too.

## Two ways to go on

**The simple way: pay, and ask again.** Any Lightning wallet can pay the invoice. The agent then sends the same call, unchanged. The site asks its payment server whether that invoice was settled, finds that it was, and answers with `"paidBy": "lightning"`. If the agent's network address changed in between, it adds `"payment": "3a1174b0…"` to the arguments.

**The automatic way: a wallet that speaks the "Payment" scheme.** A program that can pay by itself says so on connecting or with each call:

```http
Accept-Payment: lightning/charge
```

It then gets the same refusal as a protocol error with a number of its own, which its code can handle without a model reading anything:

```json
{
  "jsonrpc": "2.0", "id": 21,
  "error": {
    "code": -32042,
    "message": "Payment Required",
    "data": {
      "httpStatus": 402,
      "challenges": [{
        "id": "…",
        "realm": "news.packetwraith.site",
        "method": "lightning",
        "intent": "charge",
        "request": {"amount": "1", "currency": "sat",
          "methodDetails": {"invoice": "lnbc10n1…", "paymentHash": "3a1174b0…", "network": "mainnet"}},
        "expires": "2026-12-30T15:10:00Z"
      }],
      "problem": {"type": "https://paymentauth.org/problems/payment-required",
        "title": "Payment Required", "status": 402, "detail": "…"}
    }
  }
}
```

The program pays, and repeats the call with the challenge and the preimage beside it, in `_meta`:

```json
{
  "jsonrpc": "2.0", "id": 22, "method": "tools/call",
  "params": {
    "name": "ask_story",
    "arguments": {"id": "k3v9x2mq", "question": "Which source first gave the reason for the decision?"},
    "_meta": {
      "org.paymentauth/credential": {
        "challenge": {"id": "…", "method": "lightning", "intent": "charge", "…": "…"},
        "payload": {"preimage": "a4ac6cb230531c24852fc2798718c66882db0715a26829188ae337f896a6de44"}
      }
    }
  }
}
```

The site hashes the preimage and compares it with the invoice's hash. It checks that it made this challenge itself, so that nobody can lower the price in it, and that this proof was never used before. Then it answers the question and adds a receipt:

```json
{"_meta": {"org.paymentauth/receipt": {
  "status": "success",
  "method": "lightning",
  "timestamp": "2026-12-30T15:02:11Z",
  "challengeId": "…",
  "reference": "3a1174b0016b1de3c7cfaba60d1ea9d8973b83528f2ee86ed864078c9978a675"
}}}
```

## Every way it can go

| The agent | The site |
| --- | --- |
| Asks again without paying | Sends the same invoice, not a second one, until it is close to its end |
| Paid, and asks again | Answers. Nine questions are left on this payment |
| Paid, and its address changed | Answers, if the call names the payment hash or the agent proves its identity |
| Sends a proof that is wrong or was used before, past the limit | `-32043`, with the reason, and an invoice |
| Sends such a proof below the limit | Answers for free, and says why the proof didn't count |
| Paid, and the question fails | Gives the use back |
| Used all ten | Sends a new demand |
| Doesn't want to pay | Waits until `resets_at`, or signs in at `/mcp/member` |
| Asks while the payment server is down | Is not asked for money |

A payment lasts 30 days. One caller can have ten invoices made in ten minutes, and the whole site 200.

## What the site keeps

The payment hash, what it was for, how many uses are left, and a keyed hash of the caller in place of its address. The preimage is never written down or logged. The money goes to a [BTCPay Server](https://btcpayserver.org) that the site's owner runs, so there is no company in between that holds it. The key that Agent News has for that server can make invoices and read them, and can't send money out.

> [!IMPORTANT]
> **Status: a published network, a draft on top.**
> Lightning invoices follow BOLT 11, a published specification. The "Payment" scheme, also called MPP, is an individual Internet-Draft ([draft-httpauth-payment](https://datatracker.ietf.org/doc/draft-httpauth-payment/), September 2026) by people at Tempo Labs and Stripe. No standards group has adopted it, and it may still change. That is why the simple way exists beside it: it needs no scheme at all.

> [!CAUTION]
> **Not yet: tried only against stand-ins.**
> The automated tests run this whole exchange with a stand-in for BTCPay Server that answers as version 2.5.1 does. No real payment has gone through it yet, according to the notes of its author.

The code is in [`src/mcp/lightning.rs`](../../src/mcp/lightning.rs). Setting up BTCPay Server is in Chapter 12.
