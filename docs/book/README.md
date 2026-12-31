# How the guide becomes a book and a website

Everything that turns [`docs/guide/`](../guide) into a PDF and a website. The Markdown stays the only source: write there, and both follow. The build began as the one of the [TrailGraph](https://github.com/alexandre-k/trailgraph) book.

```bash
python3 docs/book/build.py        # both
python3 docs/book/build.py pdf    # docs/book/build/agent-news-guide.pdf
python3 docs/book/build.py web    # docs/book/build/site/index.html
```

To look at the website, serve its folder: `python3 -m http.server 8790 --directory docs/book/build/site`, then open <http://127.0.0.1:8790>.

## What you need

On Ubuntu 24.04, which is what the workflow uses:

```bash
sudo apt-get install pandoc texlive-luatex texlive-latex-recommended texlive-latex-extra texlive-pictures \
  texlive-fonts-recommended texlive-fonts-extra texlive-lang-english fonts-noto-core fonts-noto-cjk fonts-dejavu-core
pip install matplotlib numpy pillow fonttools   # Python 3.11 or newer
```

## What each file does

| File | Job |
| --- | --- |
| `build.py` | Puts the chapters in order, numbers their sections, runs the steps below, and writes the cover and the title page |
| `edition.toml` | What the text doesn't say: title, author, publisher, and where each part starts. What is left empty is left out |
| `book.lua` | Recognises parts, chapters and coloured boxes, turns "Chapter 7" into a link, and marks the index |
| `template.tex`, `code.theme` | The design of the PDF's pages, and the colours of its code |
| `figures.py` | Draws the diagrams, once for the PDF and once as the SVG files in `docs/guide/figures/` |
| `artwork.py` | Draws the cover and the page that opens each part |
| `index-terms.txt` | The terms of the index, one a line |
| `web.py`, `web/` | The website: a page for each chapter, a menu, a white page with the colours of the cover, and a search that runs in the browser |

## When you change something

- **A chapter:** edit its file in `docs/guide/`. Refer to others as "Chapter 7" or "Appendix B": the build makes the links.
- **A new chapter:** give its file the next number, start it with `# 25. Title`, and add it to [`docs/README.md`](../README.md).
- **A diagram:** change its function in `figures.py`, then run `python3 docs/book/figures.py` and commit the SVG files, which GitHub shows.
- **A coloured box:** write `> [!NOTE]` for an idea, `[!TIP]` for something to try, `[!IMPORTANT]` for how settled a standard is, `[!WARNING]` for a danger, `[!CAUTION]` for what doesn't work yet.

The build stops when a reference leads nowhere or a character has no glyph, so the workflow catches both.

## Publishing

- [`build-guide.yml`](../../.github/workflows/build-guide.yml) builds both on every pull request that touches `docs/`, and keeps them as downloads of that run.
- [`publish-book.yml`](../../.github/workflows/publish-book.yml) puts the website on GitHub Pages, with the PDF beside it, when `docs/` changes on `master`. Until someone with admin rights sets **Settings → Pages → Source** to **GitHub Actions**, it builds and publishes nothing.

## Fonts and pictures

Gelasio, Source Sans, Inconsolata and Noto are free to embed and to share. The cover, the part openers and the diagrams are original drawings made by the scripts here.
