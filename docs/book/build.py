#!/usr/bin/env python3
"""Build the Agent News book from the chapters in docs/guide/.

    python3 docs/book/build.py            # build/agent-news-guide.pdf and the website, build/site/
    python3 docs/book/build.py pdf        # only the PDF
    python3 docs/book/build.py web        # only the website

The chapters are the single source; this folder holds only the design. See README.md.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tomllib
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
from pathlib import Path

BOOK_DIRECTORY = Path(__file__).resolve().parent
REPOSITORY_ROOT = BOOK_DIRECTORY.parent.parent
sys.path.insert(0, str(BOOK_DIRECTORY))

CHAPTERS = REPOSITORY_ROOT / "docs" / "guide"
BUILD_DIRECTORY = BOOK_DIRECTORY / "build"
PDF_NAME = "agent-news-guide"
REPOSITORY = "https://github.com/alexandre-k/agent-news"
MARKDOWN_READER = "markdown+smart+pipe_tables-tex_math_dollars-citations-example_lists-subscript-superscript-fancy_lists-yaml_metadata_block+lists_without_preceding_blankline"
MAXIMUM_LATEX_RUNS = 5
FENCE = re.compile(r"^\s*(```|~~~)")
ROMAN = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII"]


def run(command: list[str], **options) -> subprocess.CompletedProcess:
    completed = subprocess.run(command, capture_output=True, text=True, errors="replace", **options)
    if completed.returncode != 0:
        output = completed.stdout + completed.stderr
        print(output[max(output.find("\n!"), len(output) - 6000, 0) :], file=sys.stderr)
        raise SystemExit(f"{Path(command[0]).name} failed")
    return completed


def describe_edition() -> dict:
    """Version, date and commit of the text, so a printed copy says which code it describes."""
    edition = tomllib.loads((BOOK_DIRECTORY / "edition.toml").read_text(encoding="utf-8"))
    cargo = tomllib.loads((REPOSITORY_ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    commit, timestamp = run(["git", "log", "-1", "--format=%h %ct"], cwd=REPOSITORY_ROOT).stdout.split()
    date = datetime.fromtimestamp(int(timestamp), timezone.utc)
    edition.update(version=cargo["package"]["version"], commit=commit, date=f"{date.day} {date:%B %Y}", timestamp=timestamp)
    return edition


def number_headings(text: str, label: str) -> list[str]:
    """A chapter's file starts at `#`; in the book it is one level deeper and its sections are numbered."""
    lines, section, in_code = [], 0, False
    for line in text.splitlines():
        if FENCE.match(line):
            in_code = not in_code
        elif not in_code and line.startswith("## "):
            section += 1
            line = f"### {label}.{section} {line[3:]}" if label else f"## {line[3:]}"
        elif not in_code and line.startswith("### "):
            line = f"#{line}"
        lines.append(line)
    return lines


def assemble(edition: dict) -> tuple[str, int]:
    """One document out of the chapters' files, with the parts between them; and how many chapters it has."""
    starts = {part["first_chapter"]: (ROMAN[index], part["title"]) for index, part in enumerate(edition["parts"])}
    chapters = sorted(CHAPTERS.glob("[0-9][0-9]-*.md"))
    document: list[str] = []
    for path in chapters:
        number = int(path.name[:2])
        text = path.read_text(encoding="utf-8")
        if number == 0:
            document += number_headings(text, "")
            continue
        if number in starts:
            document += ["", "# Part {}. {}".format(*starts[number]), ""]
        title, _, body = text.partition("\n")
        if not title.startswith(f"# {number}. "):
            raise SystemExit(f"{path.name} must start with '# {number}. '")
        document += [f"#{title}", *number_headings(body, str(number)), ""]
    for path in sorted(CHAPTERS.glob("appendix-*.md")):
        letter = path.name.split("-")[1].upper()
        title, _, body = path.read_text(encoding="utf-8").partition("\n")
        if not title.startswith(f"# Appendix {letter}. "):
            raise SystemExit(f"{path.name} must start with '# Appendix {letter}. '")
        document += [title, *number_headings(body, letter), ""]
    for path in (CHAPTERS / "glossary.md",):
        document += [*number_headings(path.read_text(encoding="utf-8"), ""), ""]
    return "\n".join(document) + "\n", len(chapters) - 1


def is_current(stamp: Path, sources: list[Path]) -> bool:
    digest = hashlib.sha256(b"".join(source.read_bytes() for source in sources)).hexdigest()
    if stamp.exists() and stamp.read_text() == digest:
        return True
    stamp.parent.mkdir(parents=True, exist_ok=True)
    stamp.with_suffix(".new").write_text(digest)
    return False


def draw_images(figure_format: str) -> None:
    """Redraw the figures and the artwork when the scripts behind them have changed."""
    artwork_format = "png" if figure_format == "svg" else "pdf"
    jobs = [("figures", figure_format), ("artwork", artwork_format)]

    def draw(job) -> None:
        name, image_format = job
        script = BOOK_DIRECTORY / f"{name}.py"
        directory = BUILD_DIRECTORY / f"{name}-{image_format}"
        stamp = BUILD_DIRECTORY / f"{directory.name}.sha256"
        if not is_current(stamp, [script]):
            run([sys.executable, str(script), str(directory), image_format])
            stamp.with_suffix(".new").replace(stamp)

    with ThreadPoolExecutor() as executor:
        list(executor.map(draw, jobs))


def tex(text: str) -> str:
    return re.sub(r"([&%$#_{}])", r"\\\1", text)


def cover_and_front_matter(edition: dict) -> tuple[str, str]:
    title, subtitle = edition["title"], edition["subtitle"]
    name, _, kind = title.partition(": ")
    author, publisher = tex(edition["author"]), tex(edition["publisher"])
    cover = rf"""
\thispagestyle{{empty}}\pdfbookmark[0]{{Cover}}{{cover}}
\begin{{tikzpicture}}[remember picture,overlay]
  \node[inner sep=0] at (current page.center) {{\includegraphics[width=\paperwidth,height=\paperheight]{{cover}}}};
  \node[anchor=north west,text width=6.1in,align=left,white,inner sep=0]
    at ([xshift=0.72in,yshift=-0.95in]current page.north west)
    {{{{\display\spaceskip0pt\xspaceskip0pt\fontsize{{60}}{{62}}\selectfont {tex(name)}\par}}\vspace{{8pt}}
     {{\parbox{{4.6in}}{{\raggedright\display\spaceskip0pt\xspaceskip0pt\itshape\fontsize{{29}}{{34}}\selectfont {tex(kind)}}}\par}}\vspace{{17pt}}
     {{\color{{white}}\rule{{0.62in}}{{1.6pt}}\par}}\vspace{{13pt}}
     {{\parbox{{3.9in}}{{\raggedright\sffamily\fontsize{{12.2}}{{16.8}}\selectfont {tex(subtitle)}}}\par}}}};
  \node[anchor=south west,white,inner sep=0] at ([xshift=0.72in,yshift=0.42in]current page.south west)
    {{\sffamily\bfseries\fontsize{{14}}{{17}}\selectfont {author}}};
\end{{tikzpicture}}\clearpage\thispagestyle{{empty}}\null\clearpage"""

    imprint = [
        rf"\textbf{{{tex(title)}}}",
        rf"This edition describes Agent News {edition['version']}. It was typeset from revision "
        rf"\bookcode{{{edition['commit']}}} of the text, dated {edition['date']}.",
        r"The text and the code in this book are released under the Apache License, version 2.0, as Agent News itself is: "
        r"you may use, copy, change and share them on the terms in the file \bookcode{LICENSE} of the source repository. "
        r"The software and this book come without warranty of any kind.",
        rf"Source, issues and new editions: \url{{{REPOSITORY}}}",
    ]
    if edition["publisher"]:
        imprint.insert(1, f"Published by {publisher}")
    if edition["isbn"]:
        imprint.append(f"ISBN {tex(edition['isbn'])}")
    imprint_paragraphs = "\n\n".join(imprint)
    title_page_author = rf"{{\sffamily\fontsize{{15}}{{19}}\selectfont {author}\par}}" if author else ""
    title_page_publisher = rf"{{\sffamily\fontsize{{10}}{{13}}\selectfont\color{{quiet}}{publisher}\par}}" if publisher else ""
    dedication = rf"\thispagestyle{{empty}}\vspace*{{2.2in}}\begin{{center}}\itshape {tex(edition['dedication'])}\end{{center}}\cleartorecto" if edition["dedication"] else ""
    front_matter = rf"""
\thispagestyle{{empty}}\begingroup\raggedright\parindent0pt
\vspace*{{1.15in}}
{{\display\fontsize{{46}}{{49}}\selectfont\color{{navy}}{tex(name)}\par}}\vspace{{7pt}}
{{\begin{{minipage}}{{4.1in}}\raggedright\display\itshape\fontsize{{24}}{{29}}\selectfont\color{{navy}}{tex(kind)}\end{{minipage}}\par}}\vspace{{20pt}}
{{\color{{ember}}\rule{{0.62in}}{{1.6pt}}\par}}\vspace{{14pt}}
{{\begin{{minipage}}{{4.1in}}\raggedright\fontsize{{12}}{{17.5}}\selectfont {tex(subtitle)}\end{{minipage}}\par}}
\vspace{{34pt}}{title_page_author}\vfill {title_page_publisher}\talkstrip{{0}}\par
\endgroup\clearpage
\thispagestyle{{empty}}\null\vfill
{{\sffamily\fontsize{{8.6}}{{12}}\selectfont\raggedright\parindent0pt\parskip7pt
{imprint_paragraphs}

}}\clearpage
{dedication}
\pdfbookmark[0]{{Contents}}{{contents}}\pagestyle{{book}}\marktitle{{Contents}}
\thispagestyle{{opener}}\openchapter{{0}}{{}}{{Contents}}\vspace{{14pt}}
\makeatletter\@starttoc{{toc}}\makeatother\cleartorecto"""
    return cover, front_matter


BACK_MATTER = r"""
\clearpage\phantomsection\addcontentsline{toc}{chapter}{Index}\openchapter{0}{}{Index}\marktitle{Index}
\begingroup\vspace{18pt}\sffamily\fontsize{7.9}{9.9}\selectfont\input{index-body}\endgroup
\clearpage\thispagestyle{empty}\pdfbookmark[0]{Colophon}{colophon}\null\vfill
{\sffamily\fontsize{8.8}{12.6}\selectfont\raggedright\parindent0pt\parskip6pt
\eyebrow{ember}{Colophon}

The text and the headings are set in Gelasio by Eben Sorkin, the face of the Agent News site. Captions and
tables are in Source Sans by Paul D. Hunt, code is in Inconsolata by Raph Levien, and Japanese is in Noto.

The pages were typeset with Pandoc and LuaLaTeX from the same Markdown files as the website, with the build of
the TrailGraph book. The drawings are made by programs that come with the text. The one on the cover is a
conversation: every upright line is a program, every slanted one a message, and the bright path is one exchange.

}"""


def build_index(index_file: Path) -> None:
    """Sort the raw entries of LaTeX into a three-column index with letter headings."""
    style = index_file.with_name("index.ist")
    style.write_text(
        'preamble "\\n\\\\begin{bookindex}\\n"\npostamble "\\n\\\\end{bookindex}\\n"\n'
        'heading_prefix "\\\\indexletter{"\nheading_suffix "}\\n"\nheadings_flag 1\n'
        'delim_0 "\\\\quad "\ndelim_1 "\\\\quad "\ngroup_skip ""\nnumhead_positive ""\nsymhead_positive ""\n'
    )
    body = index_file.with_name("index-body.tex")
    if index_file.exists():
        run(["makeindex", "-q", "-s", style.name, "-o", body.name, index_file.name], cwd=index_file.parent)
    else:
        body.write_text("")


def pandoc(target: Path, target_format: str, markdown: Path, metadata: dict[str, str], *options: str) -> None:
    command = [
        "pandoc", str(markdown), "--from", MARKDOWN_READER, "--to", target_format, "--output", str(target),
        "--lua-filter", str(BOOK_DIRECTORY / "book.lua"), "--highlight-style", str(BOOK_DIRECTORY / "code.theme"), *options,
    ]
    for key, value in metadata.items():
        command += ["--metadata", f"{key}={value}"]
    warnings = run(command).stderr.strip()
    if warnings:
        print(warnings, file=sys.stderr)
    if "BROKEN REFERENCE" in warnings:
        raise SystemExit("A reference leads nowhere")


def book_serif(folder: Path) -> None:
    """Gelasio on a grid of 1000 units, the only one for which LuaTeX writes the right widths of the
    letters into the PDF. With the original grid of 2048 the page looks the same, but a search in the
    PDF finds nothing and copied text has a space after each letter."""
    from fontTools.ttLib import TTFont
    from fontTools.ttLib.scaleUpem import scale_upem

    folder.mkdir(parents=True, exist_ok=True)
    for style in ("Regular", "Italic", "SemiBold", "SemiBoldItalic", "Medium", "MediumItalic"):
        target = folder / f"BookSerif-{style}.otf"
        if target.exists():
            continue
        font = TTFont(run(["kpsewhich", f"Gelasio-{style}.otf"]).stdout.strip())
        scale_upem(font, 1000)
        font["CFF "].cff[0].FontMatrix = [0.001, 0, 0, 0.001, 0, 0]
        font.save(target)


def build_pdf(edition: dict, markdown: Path, chapter_count: int) -> Path:
    work_directory = BUILD_DIRECTORY / "latex"
    work_directory.mkdir(parents=True, exist_ok=True)
    draw_images("pdf")
    book_serif(work_directory / "fonts")
    for name in ("figures", "artwork"):
        link = work_directory / name
        if not link.exists():
            link.symlink_to(BUILD_DIRECTORY / f"{name}-pdf", target_is_directory=True)

    cover, front_matter = cover_and_front_matter(edition)
    parts = {"cover": cover, "frontmatter": front_matter, "backmatter": BACK_MATTER}
    options = ["--template", str(BOOK_DIRECTORY / "template.tex"), "--top-level-division=chapter",
               "--variable", f"chaptercount={chapter_count}"]
    for name, content in parts.items():
        (work_directory / f"{name}.tex").write_text(content, encoding="utf-8")
        options += ["--variable", f"{name}=\\input{{{name}}}"]
    tex_file = work_directory / f"{PDF_NAME}.tex"
    pandoc(tex_file, "latex", markdown, {
        "title": edition["title"], "subtitle": edition["subtitle"], "author": edition["author"],
        "index-terms": str(BOOK_DIRECTORY / "index-terms.txt"),
    }, *options)

    environment = {**os.environ, "SOURCE_DATE_EPOCH": edition["timestamp"], "max_print_line": "2000"}
    index_file = work_directory / f"{PDF_NAME}.idx"
    previous_state = None
    for latex_run in range(1, MAXIMUM_LATEX_RUNS + 1):
        build_index(index_file)
        run(["lualatex", "-interaction=nonstopmode", "-halt-on-error", tex_file.name], cwd=work_directory, env=environment)
        state = b"".join((work_directory / f"{PDF_NAME}{suffix}").read_bytes() for suffix in (".aux", ".toc", ".idx"))
        print(f"LaTeX run {latex_run} done", flush=True)
        if state == previous_state:
            break
        previous_state = state
    log = (work_directory / f"{PDF_NAME}.log").read_text(encoding="utf-8", errors="replace")
    problems = re.findall(r"^(?:Missing character.*|LaTeX Warning: (?:Reference|Hyper reference).*undefined.*)$", log, re.M)
    if problems:
        print("\n".join(sorted(set(problems))), file=sys.stderr)
        raise SystemExit("The PDF has missing characters or references")
    finished = BUILD_DIRECTORY / f"{PDF_NAME}.pdf"
    shutil.copyfile(work_directory / finished.name, finished)
    return finished


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("edition", nargs="?", choices=["all", "pdf", "web"], default="all")
    wanted = parser.parse_args().edition

    BUILD_DIRECTORY.mkdir(exist_ok=True)
    edition = describe_edition()
    text, chapter_count = assemble(edition)
    markdown = BUILD_DIRECTORY / "guide.md"
    markdown.write_text(text, encoding="utf-8")
    if wanted in ("all", "pdf"):
        print("PDF:", build_pdf(edition, markdown, chapter_count))
    if wanted in ("all", "web"):
        from web import build_site

        print("Website:", build_site(edition, markdown))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
