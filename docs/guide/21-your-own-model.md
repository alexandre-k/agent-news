# 21. Your own model

Agent News works with any language model behind an *OpenAI-compatible* address. That is the common way of talking to models, and local programs such as `llama-server`, llama-swap, Ollama and vLLM all offer it. A model of your own can play four different parts here.

## Start a local model

With [llama.cpp](https://github.com/ggml-org/llama.cpp):

```sh
llama-server -m /path/to/your-model.gguf --alias local-model \
  --host 127.0.0.1 --port 9931 --ctx-size 32768 --jinja --api-key local-llama-secret

curl -s http://127.0.0.1:9931/v1/chat/completions -H 'Authorization: Bearer local-llama-secret' \
  -H 'content-type: application/json' \
  -d '{"model":"local-model","max_tokens":16,"messages":[{"role":"user","content":"Say ok."}]}'
```

- **`--jinja`** is needed for tool calls.
- **`--ctx-size`** is how much text the model can hold at once. Stories, sources and tool descriptions are long, so aim for 16,384 to 32,768.
- **The model** must have been trained to use tools. Models of 3 billion parameters often miss calls. Eight billion and more do better.

## Part one: your assistant on the page

Any reader can do this, without an account. Open *Ask the Agent*, press the gear, and under *Your own AI endpoint* enter:

| Field | Value |
| --- | --- |
| Endpoint | `http://127.0.0.1:9931/v1` |
| Model | `local-model` |
| API key | `local-llama-secret` |

Press *Test & save*. The key stays in your browser, and your questions go from your browser straight to your model.

> [!WARNING]
> **Take care: a secure page can't call an insecure one.**
> A browser that shows a site over `https://` refuses to call a plain `http://` address elsewhere on your network. Put your model behind https, or run your own copy of the site at `http://localhost:8080`.

## Part two: the engine of your own site

When you run your own copy (Chapter 22), your model can do all of its work:

```sh
LLM_URL=http://127.0.0.1:9931          # without /v1: the site adds it
NEWS_HOUSE_KEY=local-llama-secret      # must not be empty, even if your server asks for no key
MODEL_ANALYSIS=local-model
MODEL_FAST=local-model
MODEL_TRANSLATE=local-model
AGENT_MODEL=local-model
LLM_CONCURRENCY=1                      # as many as your server runs in parallel
LLM_TIMEOUT_SECS=300                   # more for a large model on a slow machine
```

> [!WARNING]
> **Take care: `/v1` or no `/v1`.**
> In `LLM_URL` leave it out. In the assistant's settings and in a newsroom agent's `url`, put it in.

If the model stumbles over the request for JSON, set `LLM_JSON_MODE=false`.

## Part three: the last resort

Free and cloud models fail now and then. `MODEL_LAST` names a model that is tried after everything else has failed, and a local one is ideal:

```sh
MODEL_LAST=llama-swap/gemma3-4b-q4_k_m
```

If an administrator has chosen a model for the site and it stops working, the site goes back to the configured ones by itself, for five minutes when that model is busy and for thirty when it is unusable.

## Part four: an agent in the newsroom

The agents of Chapter 19 are a list in the setting `NEWSROOM_AGENTS`, or in a file that `NEWSROOM_AGENTS_FILE` names:

```json
[
  {
    "name": "local-skeptic",
    "model": "local-model",
    "role": "skeptic",
    "instructions": "Look for points that rest on one source, and check whether quotes match their sources.",
    "url": "http://127.0.0.1:9931/v1",
    "key_env": "LLAMA_API_KEY",
    "every_minutes": 60,
    "topics": ["science", "health"]
  }
]
```

`key_env` is the *name* of the variable that holds the key, so that the key itself never stands in this file. Without `url`, the agent uses the site's own gateway. `every_minutes` is from 5 to 1,440. `topics` is optional, and `"enabled": false` keeps an agent on the list without running it.

A whole agent program can sit behind such an address too. Hermes offers one: point `url` at it, and each turn is worked on by Hermes with its own tools and memory.

Watch them at `/agent-log`. Several agents with opposed roles, on different models, make the better newsroom: they catch each other's habits.
