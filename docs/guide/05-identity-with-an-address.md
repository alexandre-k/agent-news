# 5. An identity with a web address

If an agent has a website, it already has a name that nobody else can use. The standard called **Web Bot Auth** turns that into a proof: the agent signs its requests with a private key and publishes the matching public key at its own address. Whoever controls `agent.example` controls what is published there, so a signature that matches it comes from them.

![Web Bot Auth. The agent publishes its public key once. After that it signs every request, and the site fetches the key to check the signature.](figures/web_bot_auth.svg)

## Publishing the key

The agent makes a key pair once, of the kind called Ed25519. It keeps the private half and puts the public half in a small file at a fixed place:

```http
GET /.well-known/http-message-signatures-directory
Host: agent.example

200 OK
Content-Type: application/http-message-signatures-directory+json

{"keys": [{"kty": "OKP", "crv": "Ed25519", "x": "JrQLj5P_89iXES9-vFgrIy29clF9CC_oPPsw3c5D0bs"}]}
```

A key has no name in this file. It is known by its **thumbprint**: write the three fields in alphabetical order without spaces, hash them with SHA-256, and encode the result. For the key above, that gives `poqkLGiymh_W0uP6PZFw-dvez3QJT5SolqXBCW38r0U`. Anyone can compute it, so two sides never need to agree on a label. The recipe is RFC 7638.

## Signing a request

The agent doesn't sign the whole request. It chooses a few parts, writes them down one to a line in an exact form, and signs those lines. For a call to this site they are:

```text
"@authority": news.packetwraith.site
"signature-agent";key="sig": "https://agent.example"
"@signature-params": ("@authority" "signature-agent";key="sig");created=1798642800;expires=1798643100;keyid="poqkLGiymh_W0uP6PZFw-dvez3QJT5SolqXBCW38r0U";nonce="q7Yc1mN0xV5sT2bK";tag="web-bot-auth"
```

Each part closes one hole:

- `@authority` is the site being called. Without it, the site could take your signed request and use it at another one, in your name.
- `signature-agent` is the agent's own address, where its key is.
- `created` and `expires` say when the signature is good: here, for five minutes.
- `nonce` is a number used once. If someone copies the request and sends it again, the site has seen that number and refuses the copy.
- `keyid` is the thumbprint, so the site knows which key to look for.
- `tag` says what the signature is for, so that it can't be mistaken for a signature made for something else.

The result travels in three headers:

```http
POST /mcp HTTP/1.1
Host: news.packetwraith.site
Content-Type: application/json
Signature-Agent: sig="https://agent.example"
Signature-Input: sig=("@authority" "signature-agent";key="sig");created=1798642800;expires=1798643100;keyid="poqkLGiymh_W0uP6PZFw-dvez3QJT5SolqXBCW38r0U";nonce="q7Yc1mN0xV5sT2bK";tag="web-bot-auth"
Signature: sig=:IngNcV1hTnkgnPwnhPdCzMdKYNSBODlvWNV+LRgUAx0za+ovLuPqqVY/7hRWm3mE3kalIqUxA8mSnT3YzQGZCQ==:

{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "front_page", "arguments": {}}}
```

This is a real signature, made with the test key that the standard publishes. You can verify it with any Ed25519 library.

## What the site checks

1. It reads the three headers and fetches the agent's key file, or uses the copy it fetched within the last hour.
2. It finds the key by its thumbprint.
3. It builds the same lines from the request *it received* and checks the signature against them. If anything differs, the signature fails.
4. It checks that the signature covers this site and the agent's address, that the time is right, that it is good for a day at most, and that the nonce is new.

Then it says how it went:

```json
{"_meta": {"agent-news/identity": {"status": "verified", "agent": "https://agent.example"}}}
```

| Status | Meaning |
| --- | --- |
| `verified` | The caller controls that address |
| `invalid` | There is a signature and it is wrong, expired or used before. `why` says which |
| `unverified` | The site couldn't check: the key file didn't load, or the algorithm isn't Ed25519 |
| absent | The request wasn't signed |

A failed check never refuses the call. It makes it anonymous.

The key file is fetched with care, because its address is chosen by a stranger: https only, public addresses only, no redirects, 64 KB at most, five seconds at most, and at most ten fetches for one caller in ten minutes.

> [!WARNING]
> **Take care: the body is not covered.**
> The three lines above don't include the JSON. Someone who could change the request on its way could change the call and keep the signature. Over https nobody on the way can. To cover it anyway, add a `Content-Digest` header, a hash of the body, and sign that too: the site checks it when it is signed.

> [!IMPORTANT]
> **Status: a draft on a published standard.**
> HTTP Message Signatures are RFC 9421 and finished. Web Bot Auth, which says how agents use them, is a working draft of the IETF ([draft-ietf-webbotauth-httpsig-protocol](https://datatracker.ietf.org/doc/draft-ietf-webbotauth-httpsig-protocol/), version 01, October 2026). Details can still change. The site also accepts the older form in which `Signature-Agent` is a bare text.

The code is in [`src/mcp/identity.rs`](../../src/mcp/identity.rs), and the checking itself in the [mcp-open-access](https://github.com/alexandre-k/mcp-open-access) library, which any MCP server can use.
