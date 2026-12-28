# news-forensics

Deterministic text, domain, timeline, and media forensics for news articles. Zero network calls, zero database, and zero LLM usage.

Extracted from [Agent News](../../README.md) as a standalone workspace crate (`crates/news-forensics`).

## Capabilities

- **Wording & style (`wording`)**: hedging and certainty markers, sentence length, lexical diversity, exclamation and capital rates, and numeric density.
- **Quotes & verification (`quotes`, `norm`, `verify_quote`)**: extract quoted passages and verify exact or 80%-window matches against source bodies.
- **Wire agencies & domains (`wire_credits`, `registrable`, `lookalike`, `primary_kind`)**: detect wire-service datelines/credits (Reuters, AP, AFP, etc.), registrable domain extraction, brand look-alike detection, and primary-source URL classification (`government`, `research`, `document`, `post`).
- **Timelines (`parse_time`)**: parse ISO-8601, compact GDELT, and RFC 2822 timestamps into UTC Unix seconds.
- **Media forensics (`dhash`, `exif_fields`, `reverse_links`)**: 64-bit perceptual difference hashes (via `image`), EXIF metadata extraction (via `kamadak-exif`), and reverse-image search URLs (Google Lens, TinEye, Yandex, Bing).
- **Combined measurement (`measure`, `SourceInput`, `Groups`)**: produces the deterministic step-1 `signals` JSON (`language`, `provenance`, `temporal`, `media`, `triangulation`) across a story's sources.

## Usage

```rust
use news_forensics::{SourceInput, measure};

let inputs = [SourceInput {
    n: 1,
    url: "https://example.com/article",
    site_name: "Example",
    lang: "en",
    text: "Officials reportedly met on Tuesday.",
    full: "",
    author: "",
    published: "2026-12-15T10:00:00Z",
    modified: "",
    links: &[],
    video: "",
    has_meta: true,
    seen: "",
}];

let signals = measure(&inputs, 1_797_300_000);
```
