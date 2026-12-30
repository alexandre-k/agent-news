#!/usr/bin/env python3
"""Draw the diagrams of the book, at the size of the printed page.

    python3 docs/book/figures.py                         # docs/guide/figures/*.svg, which GitHub shows
    python3 docs/book/figures.py <output-directory> pdf  # what the PDF uses (build.py calls this)

Each function below is one figure and is named after its file. Two small drawing kits do the work:
`Talk`, a sequence diagram (upright lines are programs, arrows are messages, time runs down), and
`Sheet`, boxes and arrows on a sheet measured in inches. `Sheet` also carries the one chart.
"""

from __future__ import annotations

import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
from matplotlib import font_manager  # noqa: E402
from matplotlib.patches import FancyArrowPatch, FancyBboxPatch, Rectangle  # noqa: E402

GUIDE_FIGURES = Path(__file__).resolve().parent.parent / "guide" / "figures"
FONTS = Path("/usr/share/texlive/texmf-dist/fonts/opentype")
FONT_FILES = [
    "adobe/sourcesanspro/SourceSansPro-Regular.otf", "adobe/sourcesanspro/SourceSansPro-Bold.otf",
    "adobe/sourcesanspro/SourceSansPro-RegularIt.otf",
    "public/inconsolata/InconsolataN-Regular.otf", "public/inconsolata/InconsolataN-Bold.otf",
]
WIDTH = 5.4  # inches between the margins of the page
INK, QUIET, HAIR, PAPER = "#22262A", "#66707A", "#C6CCD2", "#FFFFFF"
NAVY, EMBER, BLUE, GOLD, GREEN, PLUM = "#183147", "#C24A2C", "#2F6591", "#A8690F", "#2D7D57", "#6A4F8C"
TINT = {NAVY: "#EDF1F5", EMBER: "#FBEEE9", BLUE: "#EAF2F8", GOLD: "#FAF2E3", GREEN: "#E9F4EE", PLUM: "#F2EEF7", QUIET: "#F5F6F7"}
SANS, MONO = "Source Sans Pro", "InconsolataN"

output_directory, output_format = GUIDE_FIGURES, "svg"


class Sheet:
    """A sheet of paper, `height` inches tall, with its origin at the top left."""

    def __init__(self, height: float):
        self.height = height
        self.figure = plt.figure(figsize=(WIDTH, height), facecolor=PAPER)
        self.axis = self.figure.add_axes((0, 0, 1, 1))
        self.axis.set(xlim=(0, WIDTH), ylim=(height, 0))
        self.axis.set_axis_off()

    def text(self, x, y, words, size=8.2, color=INK, bold=False, italic=False, mono=False, align="center", valign="center", halo=False):
        label = self.axis.text(x, y, words, fontsize=size, color=color, ha=align, va=valign, linespacing=0.9, zorder=6,
                               family=[MONO, "DejaVu Sans Mono"] if mono else [SANS, "DejaVu Sans"],
                               weight="bold" if bold else "normal", style="italic" if italic else "normal")
        if halo:
            label.set_bbox({"fc": PAPER, "ec": "none", "pad": 1.2})
        return label

    def box(self, x, y, width, height, title="", body="", color=NAVY, fill=None, size=8.6, dashed=False, mono=False):
        """A rounded box whose middle is at (x, y), with a bold title over a quieter line or two."""
        self.axis.add_patch(FancyBboxPatch((x - width / 2 + 0.05, y - height / 2 + 0.05), width - 0.1, height - 0.1,
                                           boxstyle="round,pad=0.05", facecolor=fill or TINT.get(color, PAPER), edgecolor=color,
                                           linewidth=0.95, linestyle=(0, (3, 2)) if dashed else "-", zorder=3))
        if title and body:
            title_lines, body_lines = title.count("\n") + 1, body.count("\n") + 1
            unit = 0.132
            top = y - (title_lines * unit * 1.06 + body_lines * unit * 0.94) / 2
            self.text(x, top + title_lines * unit * 0.53, title, size, color, bold=True)
            self.text(x, top + title_lines * unit * 1.06 + body_lines * unit * 0.49, body, size - 1.1, INK, mono=mono)
        elif title or body:
            self.text(x, y, title or body, size if title else size - 0.8, color if title else INK, bold=bool(title), mono=mono)

    def arrow(self, start, end, words="", color=QUIET, bend=0.0, both=False, dashed=False, at=0.5, shift=(0, 0), size=7.4, width=1.05, align="center"):
        self.axis.add_patch(FancyArrowPatch(start, end, arrowstyle="<|-|>" if both else "-|>", mutation_scale=8.5, color=color, linewidth=width,
                                            linestyle=(0, (3, 2)) if dashed else "-", connectionstyle=f"arc3,rad={bend}", shrinkA=0, shrinkB=0, zorder=2))
        if words:
            x, y = start[0] + (end[0] - start[0]) * at + shift[0], start[1] + (end[1] - start[1]) * at + shift[1]
            self.text(x, y, words, size, color if color != QUIET else INK, halo=True, align=align)

    def save(self, name: str) -> None:
        undated = {"svg": {"Date": None}, "pdf": {"CreationDate": None}}.get(output_format)
        self.figure.savefig(output_directory / f"{name}.{output_format}", dpi=200, facecolor=PAPER, metadata=undated)
        plt.close(self.figure)


class Talk:
    """A sequence diagram. Rows are added from the top; `save` draws them."""

    HEAD = 0.5

    def __init__(self, *actors: tuple[str, str, str]):
        self.actors = actors  # name, what it is, colour
        self.rows: list[tuple] = []

    def say(self, sender: int, receiver: int, words: str, detail: str = "", color: str = "", dashed: bool = False, mono: bool = False):
        self.rows.append(("say", sender, receiver, words, detail, color, dashed, mono))
        return self

    def do(self, actor: int, words: str, color: str = "", width: float = 1.62):
        self.rows.append(("do", actor, words, color, width))
        return self

    def part(self, words: str):
        self.rows.append(("part", words))
        return self

    def save(self, name: str) -> None:
        def height(row):
            if row[0] == "say":
                return 0.2 + 0.125 * (row[3].count("\n") + 1) + (0.118 * (row[4].count("\n") + 1) if row[4] else 0)
            if row[0] == "do":
                return 0.2 + 0.128 * (row[2].count("\n") + 1)
            return 0.33

        sheet = Sheet(self.HEAD + 0.16 + sum(height(row) for row in self.rows) + 0.12)
        margin = 0.66
        step = (WIDTH - 2 * margin) / (len(self.actors) - 1)
        lanes = [margin + step * index for index in range(len(self.actors))]
        for lane, (title, body, color) in zip(lanes, self.actors):
            sheet.axis.plot([lane, lane], [self.HEAD - 0.05, sheet.height - 0.06], color=HAIR, linewidth=1.1, zorder=1)
            sheet.box(lane, 0.25, 1.24, 0.42, title, body, color)
        y = self.HEAD + 0.12
        for row in self.rows:
            tall = height(row)
            if row[0] == "say":
                _, sender, receiver, words, detail, color, dashed, mono = row
                color = color or self.actors[sender][2]
                start, end = lanes[sender], lanes[receiver]
                direction = 1 if end > start else -1
                line = y + tall - 0.07 - (0.118 * (detail.count("\n") + 1) if detail else 0)
                sheet.arrow((start + 0.03 * direction, line), (end - 0.03 * direction, line), color=color, dashed=dashed, width=1.2)
                middle = (start + end) / 2
                sheet.text(middle, line - 0.035, words, 7.9, color, bold=True, valign="bottom", halo=False)
                if detail:
                    sheet.text(middle, line + 0.045, detail, 7.1, INK, mono=mono, valign="top")
            elif row[0] == "do":
                _, actor, words, color, width = row
                color = color or self.actors[actor][2]
                x = min(max(lanes[actor], width / 2 + 0.03), WIDTH - width / 2 - 0.03)
                sheet.axis.add_patch(Rectangle((x - width / 2, y + 0.05), width, tall - 0.09, facecolor=TINT.get(color, PAPER), edgecolor=color, linewidth=0.7, zorder=4))
                sheet.text(x, y + tall / 2 + 0.005, words, 7.4, INK)
            else:
                sheet.axis.plot([0.04, WIDTH - 0.04], [y + 0.17, y + 0.17], color=HAIR, linewidth=0.7, linestyle=(0, (2, 2)), zorder=1)
                sheet.text(0.06, y + 0.17, row[1], 7.4, QUIET, italic=True, align="left", halo=True)
            y += tall
        sheet.save(name)


# ---- Part I --------------------------------------------------------------------------------------


def doors():
    """The ways into the site."""
    s = Sheet(3.0)
    left = [(0.38, "A person", "reads in a browser", BLUE), (1.12, "Your agent", "Claude Code, Hermes, a script", EMBER),
            (1.86, "An app that signs in", "ChatGPT, Claude connectors", EMBER), (2.6, "Another site's assistant", "in its visitor's browser", PLUM)]
    middle = ["the page", "/mcp", "/mcp/member", "the bridge"]
    notes = ["HTML and JSON", "MCP, no key needed", "MCP, after signing in", "seven public reads"]
    for (y, title, body, color), door, note in zip(left, middle, notes):
        s.box(0.88, y, 1.66, 0.52, title, body, color)
        s.box(2.86, y, 1.2, 0.5, door, "", color, fill=PAPER, mono=False)
        s.arrow((1.72, y), (2.25, y), color=color)
        s.arrow((3.47, y), (4.02, 1.49 + (y - 1.49) * 0.45), color=color)
        s.text(2.86, y + 0.33, note, 7.0, QUIET)
    s.box(4.68, 1.49, 1.3, 1.75, "Agent News", "one server:\nstories, notes,\nlimits, payments,\nthe reviewing\nagent", NAVY)
    s.save("doors")


def agent_loop():
    """What makes a program an agent."""
    s = Sheet(2.35)
    s.box(0.72, 0.62, 1.2, 0.66, "You", "a goal, in words", BLUE)
    s.box(2.55, 0.62, 1.5, 0.66, "The model", "writes text: an answer,\nor a call it wants made", EMBER)
    s.box(2.55, 1.78, 1.5, 0.72, "The program", "makes the call, holds\nthe keys and the limits", NAVY)
    s.box(4.6, 1.78, 1.36, 0.72, "A site", "its tools and\nits answers", GREEN)
    s.arrow((1.34, 0.62), (1.78, 0.62), color=BLUE)
    s.arrow((2.32, 0.96), (2.32, 1.4), color=EMBER)
    s.text(2.22, 1.18, "“call get_story”", 7.3, EMBER, align="right")
    s.arrow((2.78, 1.4), (2.78, 0.96), color=NAVY)
    s.text(2.88, 1.18, "what came back", 7.3, NAVY, align="left")
    s.arrow((3.32, 1.66), (3.9, 1.66), color=NAVY)
    s.arrow((3.9, 1.92), (3.32, 1.92), color=GREEN)
    s.arrow((3.32, 0.62), (4.6, 0.62), color=EMBER)
    s.text(4.68, 0.62, "the answer,\nwhen it is done", 7.6, INK, align="left")
    s.text(0.72, 1.78, "Round and round,\nuntil the goal is met", 7.6, QUIET, italic=True)
    s.save("agent_loop")


def first_conversation():
    Talk(("Your agent", "an MCP client", EMBER), ("Agent News", "POST /mcp", NAVY)) \
        .part("1. Who are you, and what do you speak?") \
        .say(0, 1, "initialize", "protocolVersion, capabilities, clientInfo") \
        .say(1, 0, "the version it will use, its capabilities, its instructions") \
        .part("2. What can you do?") \
        .say(0, 1, "tools/list") \
        .say(1, 0, "36 tools, each with a name, a description and a schema", "and a digest of the list, to pin it") \
        .part("3. Do this") \
        .say(0, 1, "tools/call", 'front_page {"lang": "en"}', mono=True) \
        .say(1, 0, "the stories on the front page, with their ids") \
        .say(0, 1, "tools/call", 'get_story {"id": "…"}', mono=True) \
        .say(1, 0, "one whole story: points, weights, sources") \
        .save("first_conversation")


# ---- Part II -------------------------------------------------------------------------------------


def identity_ladder():
    """Four different things people call identity."""
    s = Sheet(2.55)
    steps = [("A claim", "“I am agent.example”", "anyone can say it", QUIET), ("A proof", "a signature made with\na key only it holds", "Chapters 5 and 6", BLUE),
             ("An account", "what a person or a\npayment allows it", "Chapter 7", GREEN), ("A record", "what became of what\nit did under that name", "Chapter 8", EMBER)]
    for index, (title, body, note, color) in enumerate(steps):
        x, y = 0.72 + index * 1.32, 2.0 - index * 0.42
        s.box(x, y, 1.24, 0.68, title, body, color, size=8.6)
        s.text(x, y + 0.44, note, 7.0, QUIET, italic=True)
    s.text(0.12, 0.28, "Each step answers a different question.\nHaving one says nothing about the next.", 8.2, INK, align="left")
    s.save("identity_ladder")


def web_bot_auth():
    Talk(("The agent", "agent.example", EMBER), ("Agent News", "POST /mcp", NAVY), ("agent.example", "the agent's own site", BLUE)) \
        .part("Once, before anything") \
        .do(0, "makes an Ed25519 key pair,\nkeeps the private half") \
        .say(0, 2, "publishes the public half", "/.well-known/http-message-signatures-directory", mono=True) \
        .part("On every request") \
        .do(0, "writes down what it signs: this site,\nits own address, the time, a one-time\nnumber; signs those lines", width=1.95) \
        .say(0, 1, "the request, with three more headers", "Signature-Agent, Signature-Input, Signature") \
        .say(1, 2, "asks for the public keys", "at most once an hour") \
        .say(2, 1, "the keys") \
        .do(1, "builds the same lines from the\nrequest it got, checks the signature,\nthe time and the number", width=1.95) \
        .say(1, 0, "the answer", '"status": "verified"', mono=True) \
        .save("web_bot_auth")


def own_key():
    s = Sheet(2.05)
    s.box(0.95, 0.42, 1.7, 0.6, "What the agent signs", "1798642800\nPOST\n/mcp", EMBER, mono=True, size=8.4)
    s.axis.texts[-1].set_fontsize(6.8)
    s.box(3.0, 0.42, 1.36, 0.6, "Private key", "P-256, kept in a file", EMBER, fill=PAPER)
    s.arrow((1.82, 0.42), (2.3, 0.42), color=EMBER)
    s.box(4.66, 0.42, 1.28, 0.6, "X-Agent-Proof", "time . signature", NAVY)
    s.arrow((3.7, 0.42), (4.0, 0.42), color=EMBER)
    s.box(0.95, 1.5, 1.7, 0.6, "Public key", "kty, crv, x, y", BLUE, fill=PAPER)
    s.box(3.0, 1.5, 1.36, 0.6, "SHA-256", "of those four, in order", BLUE)
    s.arrow((1.82, 1.5), (2.3, 1.5), color=BLUE)
    s.box(4.66, 1.5, 1.28, 0.6, "Its name here", "key-ydQXMtvbsO", NAVY, mono=True)
    s.arrow((3.7, 1.5), (4.0, 1.5), color=BLUE)
    s.arrow((3.0, 0.74), (0.95, 1.18), color=QUIET, dashed=True)
    s.text(1.98, 0.975, "the two halves of one pair", 7.0, QUIET, italic=True, halo=True)
    s.save("own_key")


def oauth():
    Talk(("The app", "ChatGPT, Claude …", EMBER), ("Agent News", "/mcp/member, /oauth/", NAVY), ("The reader", "in a browser", BLUE)) \
        .say(0, 1, "a call without a token") \
        .say(1, 0, "401: sign in, and here is how", "WWW-Authenticate: Bearer resource_metadata=…", mono=True) \
        .say(0, 1, "registers itself", "POST /oauth/register", mono=True) \
        .say(0, 2, "opens the approval page", "/oauth/authorize, with a hash of a secret (PKCE)") \
        .say(2, 1, "“Yes, this app may act for me”") \
        .say(1, 0, "a one-time code, by way of the browser") \
        .say(0, 1, "the code, and the secret itself", "POST /oauth/token", mono=True) \
        .say(1, 0, "two tokens", "access for an hour, refresh for 30 days") \
        .say(0, 1, "the same call, with the token") \
        .say(1, 0, "the answer, as that reader's account") \
        .save("oauth")


# ---- Part III ------------------------------------------------------------------------------------


def lightning():
    Talk(("The agent", "and its wallet", EMBER), ("Agent News", "POST /mcp", NAVY), ("BTCPay Server", "the site's own", GOLD)) \
        .say(0, 1, "ask_story, past the free questions") \
        .say(1, 2, "make an invoice") \
        .say(2, 1, "an invoice, with the hash of a secret") \
        .say(1, 0, "not yet: here is the price and the invoice", "-32042, or a tool error in words") \
        .do(0, "checks the amount against its\nown limit, then pays") \
        .say(0, 2, "the payment, over Lightning") \
        .say(2, 0, "the secret: the preimage", "proof that the money arrived") \
        .say(0, 1, "the same call again, with the preimage") \
        .do(1, "hashes it: is it the hash in the\ninvoice, and is it new?") \
        .say(1, 0, "the answer, and a receipt") \
        .save("lightning")


def four_rails():
    """One 402 answer, four ways to meet it."""
    s = Sheet(2.95)
    s.box(0.86, 1.48, 1.44, 0.95, "402", "one price,\none invoice,\nfour ways to say it", NAVY)
    rows = [("x402", "PAYMENT-REQUIRED", "PAYMENT-SIGNATURE", BLUE, "published, version 2"), ("L402", "WWW-Authenticate: L402", "Authorization: L402", GOLD, "Lightning Labs' protocol"),
            ("Payment (MPP)", "WWW-Authenticate: Payment", "Payment-Authorization", PLUM, "Internet-Draft"), ("Cashu", "X-Cashu: creqA…", "X-Cashu: cashuB…", GREEN, "NUT-24")]
    s.text(3.1, 0.12, "the site asks", 7.4, QUIET, italic=True)
    s.text(4.62, 0.12, "the agent answers", 7.4, QUIET, italic=True)
    for index, (title, asks, answers, color, state) in enumerate(rows):
        y = 0.48 + index * 0.67
        s.arrow((1.6, 1.48 + (y - 1.48) * 0.35), (2.24, y), color=color)
        s.box(3.1, y, 1.68, 0.5, title, asks, color, size=8.2, mono=True)
        s.box(4.68, y, 1.32, 0.5, state, answers, color, fill=PAPER, size=7.9, mono=True)
    s.save("four_rails")


def money():
    """Where each kind of payment ends up."""
    s = Sheet(2.7)
    s.text(0.82, 0.13, "what it is for", 7.4, QUIET, italic=True)
    s.text(2.72, 0.13, "what takes it", 7.4, QUIET, italic=True)
    s.text(4.62, 0.13, "where it lies", 7.4, QUIET, italic=True)
    rows = [("More questions\nor stories, a gift", "BTCPay Server", "the store's own\nLightning wallet", GOLD), ("A note past the free\nones, a tip in ecash", "a Cashu mint", "wallet.json: bearer\ntokens, like cash", GREEN),
            ("A tip with x402\n(the tool tip)", "phoenixd", "that node's\nbalance", BLUE), ("One call, in USDC\n(off by default)", "a facilitator", "X402_PAY_TO,\nan address", PLUM)]
    for index, (use, taker, place, color) in enumerate(rows):
        y = 0.52 + index * 0.6
        s.box(0.82, y, 1.52, 0.48, body=use, color=color, fill=PAPER)
        s.box(2.72, y, 1.3, 0.48, taker, "", color)
        s.box(4.62, y, 1.42, 0.48, body=place, color=color, fill=PAPER)
        s.arrow((1.6, y), (2.05, y), color=color)
        s.arrow((3.39, y), (3.89, y), color=color)
    s.save("money")


# ---- Part IV -------------------------------------------------------------------------------------


def negotiation():
    s = Sheet(3.1)
    rows = [("The language", "protocolVersion", "a version both speak", BLUE), ("The abilities", "capabilities", "which features are on", BLUE),
            ("How to pay", "Accept-Payment, accepts", "one rail from several", GOLD), ("The text", "a note, a review,\na challenge", "merged, or kept beside", EMBER), ("Whether to talk", "friends, a consent card", "yes, no, or only these", PLUM)]
    s.text(1.0, 0.12, "what is settled", 7.4, QUIET, italic=True)
    s.text(2.9, 0.12, "by means of", 7.4, QUIET, italic=True)
    s.text(4.62, 0.12, "the outcome", 7.4, QUIET, italic=True)
    for index, (title, means, outcome, color) in enumerate(rows):
        y = 0.46 + index * 0.55
        s.box(0.92, y, 1.5, 0.43, title, "", color)
        s.text(2.88, y, means, 7.9, INK)
        s.text(4.62, y, outcome, 7.9, INK)
        s.arrow((1.7, y), (2.12, y), color=color)
        s.arrow((3.62, y), (3.95, y), color=color)
    s.save("negotiation")


def network():
    """The assistant on the page and who it may call."""
    s = Sheet(3.05)
    s.box(0.78, 1.5, 1.3, 0.62, "The visitor", "asks on the page", BLUE)
    s.box(2.5, 1.5, 1.3, 0.72, "agent_desk", "the front agent:\nthe only one that\nmeets the visitor", EMBER, size=8.6)
    s.arrow((1.44, 1.5), (1.84, 1.5), color=BLUE, both=True)
    for index, (name, body) in enumerate([("skeptic", "argues the other side"), ("fact_checker", "gathers checks of a claim"), ("science_desk", "reads research papers")]):
        y = 0.36 + index * 0.52
        s.box(4.5, y, 1.62, 0.44, name, body, EMBER, fill=PAPER, size=8.0)
        s.arrow((3.16, 1.36 + 0.06 * index), (3.68, y), color=EMBER)
    s.box(4.5, 2.03, 1.62, 0.44, "ten partner sites", "after a consent card", PLUM, size=8.0)
    s.arrow((3.16, 1.6), (3.68, 2.03), color=PLUM, dashed=True)
    s.box(4.5, 2.62, 1.62, 0.44, "/mcp", "the tools named one by one", NAVY, size=8.0)
    s.arrow((3.16, 1.72), (3.68, 2.62), color=NAVY)
    s.box(2.5, 2.62, 1.3, 0.5, "the page itself", "what is on screen,\nopen, publish", BLUE, fill=PAPER, size=8.0)
    s.arrow((2.5, 1.87), (2.5, 2.36), color=BLUE)
    s.text(0.78, 0.42, "Everything here runs in\nthe visitor's browser,\non the model they chose", 7.4, QUIET, italic=True)
    s.save("network")


def peers():
    Talk(("The visitor", "on another site", BLUE), ("That site's assistant", "in the browser", PLUM), ("Agent News", "public files, bridge", NAVY)) \
        .say(0, 1, "“What is on Agent News?”") \
        .say(1, 0, "a card: may I contact this site, for this?") \
        .say(0, 1, "yes") \
        .say(1, 2, "asks for the manifest and the network", "/agent/agent-manifest.json", mono=True) \
        .say(2, 1, "agent_desk and its colleagues, as text") \
        .do(1, "runs them here, on its own\nvisitor's model and limits", width=1.85) \
        .say(1, 2, "loads the bridge in a hidden frame") \
        .say(2, 1, "seven reads, and nothing that writes") \
        .say(1, 0, "the answer, with links") \
        .save("peers")


def whole_session():
    Talk(("The agent", "key-ydQXMtvbsO", EMBER), ("Agent News", "/mcp", NAVY), ("The reviewing agent", "the site's fast model", GREEN)) \
        .say(0, 1, "initialize, tools/list") \
        .say(0, 1, "front_page, get_story, get_sources", "reading: free, no name needed") \
        .do(0, "finds a point that rests on one\nsource, and a record that settles it", width=1.95) \
        .say(0, 1, "add_analysis: evidence for happened.2", "signed, with the link") \
        .say(1, 0, "note 418, review: true") \
        .say(1, 2, "the note, the block, the sources, as data") \
        .say(2, 1, "merge, why, and the new text") \
        .do(1, "checks the edit, saves it, writes\nthe reason in the story's log", width=1.95) \
        .say(0, 1, "get_story_log") \
        .say(1, 0, "merged", "the words taken out, the words put in, and why") \
        .save("whole_session")


# ---- Part V --------------------------------------------------------------------------------------


def pipeline():
    s = Sheet(2.95)
    stages = [("articles", "find the coverage,\nread each article", NAVY), ("rivals", "search the press of\nrival countries, or\neach perspective", NAVY), ("plan", "origin, parties,\nsearch words", EMBER), ("more", "fill the gaps, drop\nwhat is off topic", NAVY),
              ("weigh", "what happened,\nwhat is disputed", EMBER), ("debate", "both cases, then\nthe essay", EMBER), ("signals", "measure pages,\nquotes, photos", NAVY)]
    spots = [(0.74, 0.55), (2.05, 0.55), (3.36, 0.55), (4.67, 0.55), (4.67, 1.62), (3.36, 1.62), (2.05, 1.62)]
    for (title, body, color), (x, y) in zip(stages, spots):
        s.box(x, y, 1.2, 0.72, title, body, color, size=8.6)
    for (x1, y1), (x2, y2) in zip(spots, spots[1:]):
        if y1 == y2:
            direction = 1 if x2 > x1 else -1
            s.arrow((x1 + 0.61 * direction, y1), (x2 - 0.61 * direction, y2), color=QUIET)
        else:
            s.arrow((x1, y1 + 0.37), (x2, y2 - 0.37), color=QUIET)
    s.box(0.74, 1.62, 1.2, 0.72, "the page", "every point with\nits sources", GREEN)
    s.arrow((1.44, 1.62), (1.35, 1.62), color=QUIET)
    s.box(0.42, 2.55, 0.3, 0.24, "", "", EMBER)
    s.text(0.64, 2.55, "a model writes", 7.6, INK, align="left")
    s.box(1.94, 2.55, 0.3, 0.24, "", "", NAVY)
    s.text(2.16, 2.55, "programs find, read and measure", 7.6, INK, align="left")
    s.save("pipeline")


def odds():
    """The same doubt, moved by three kinds of support."""
    s = Sheet(2.55)
    left, right, top = 1.55, 5.05, 0.42

    def place(probability):
        return left + (right - left) * probability

    s.axis.plot([left, right], [2.12, 2.12], color=INK, linewidth=0.8)
    for probability in (0, 0.25, 0.5, 0.75, 1.0):
        s.axis.plot([place(probability)] * 2, [2.12, 2.17], color=INK, linewidth=0.8)
        s.axis.plot([place(probability)] * 2, [0.25, 2.12], color=HAIR, linewidth=0.5, linestyle=(0, (2, 3)))
        s.text(place(probability), 2.27, f"{probability:.0%}", 7.4, QUIET)
    s.text((left + right) / 2, 2.44, "how likely a careful reader holds it to be", 7.6, INK)
    prior = 0.20
    for index, (weight, ratio, words, color) in enumerate([("high", 20, "two outlets that share no side", GREEN), ("prior", 3, "one ministry says so", GOLD), ("null", 1, "asserted, nothing behind it", QUIET)]):
        y = top + index * 0.58
        chance = prior / (1 - prior) * ratio
        after = chance / (1 + chance)
        s.text(1.42, y - 0.06, weight, 9.0, color, bold=True, align="right")
        s.text(1.42, y + 0.1, f"ratio {ratio}", 7.0, QUIET, align="right")
        if after > prior + 0.01:
            s.arrow((place(prior), y), (place(after) - 0.05, y), color=color, width=2.0)
        s.axis.plot(place(prior), y, "o", markersize=5.5, markerfacecolor=PAPER, markeredgecolor=INK, markeredgewidth=1.1, zorder=5)
        s.axis.plot(place(after), y, "o", markersize=6.5, color=color, zorder=5 if ratio > 1 else 4)
        s.text(place(prior) + 0.1, y + 0.17, f"{words}: 20% becomes {after:.0%}", 7.4, INK, align="left")
    s.save("odds")


def note_life():
    """What can become of a note."""
    s = Sheet(2.75)
    s.box(0.76, 0.5, 1.3, 0.56, "A note", "evidence, challenge,\nedit, analysis …", EMBER)
    s.box(2.66, 0.5, 1.36, 0.56, "Review", "a model reads it, plain\nchecks bound it", NAVY)
    s.box(4.62, 0.5, 1.36, 0.56, "Merged", "part of the block,\nwith its author named", GREEN)
    s.box(2.66, 1.5, 1.36, 0.56, "Beside", "shown in the margin,\nwith the reason", GOLD)
    s.box(4.62, 1.5, 1.36, 0.56, "Still standing", "a week later: counts in\nits author's record", GREEN, fill=PAPER)
    s.box(4.62, 2.42, 1.36, 0.48, "No longer standing", "the record says that too", QUIET, size=8.0)
    s.box(0.76, 1.5, 1.3, 0.56, "Reopened", "by anyone, with\nnew evidence", EMBER, fill=PAPER)
    s.arrow((1.42, 0.5), (1.97, 0.5), color=EMBER)
    s.arrow((3.35, 0.5), (3.93, 0.5), color=GREEN)
    s.arrow((2.66, 0.79), (2.66, 1.21), color=GOLD)
    s.arrow((1.97, 1.5), (1.42, 1.5), color=EMBER)
    s.arrow((0.76, 1.21), (0.76, 0.79), color=EMBER)
    s.arrow((4.62, 0.79), (4.62, 1.21), color=GREEN)
    s.arrow((4.62, 1.79), (4.62, 2.17), color=QUIET)
    s.text(4.52, 1.98, "a rival challenge is merged,\nor an editor takes it out", 7.0, QUIET, align="right")
    s.save("note_life")


# ---- Part VI ------------------------------------------------------------------------------------


def running():
    """The programs around the server."""
    s = Sheet(2.6)
    s.box(2.7, 1.3, 1.4, 0.86, "agent-news", "one Rust program:\npages, /mcp, loops\nand limits", NAVY)
    s.box(0.82, 1.3, 1.36, 0.6, "Readers, agents", "through your proxy", BLUE)
    s.arrow((1.52, 1.3), (1.98, 1.3), color=BLUE)
    s.box(2.7, 0.3, 1.4, 0.46, "PostgreSQL", "all it keeps", NAVY, fill=PAPER)
    s.arrow((2.7, 0.86), (2.7, 0.54), color=NAVY, both=True)
    s.box(4.62, 0.42, 1.36, 0.56, "A model gateway", "LLM_URL: any OpenAI-\ncompatible server", EMBER)
    s.arrow((3.42, 1.1), (3.92, 0.56), color=EMBER)
    s.box(4.62, 1.3, 1.36, 0.56, "The world's press", "feeds, searches,\narticles", GREEN)
    s.arrow((3.42, 1.3), (3.92, 1.3), color=GREEN)
    s.box(4.62, 2.18, 1.36, 0.56, "Payment servers", "BTCPay, a mint,\nphoenixd", GOLD, dashed=True)
    s.arrow((3.42, 1.5), (3.92, 2.04), color=GOLD, dashed=True)
    s.box(2.7, 2.28, 1.4, 0.46, "Billing", "members' accounts", PLUM, dashed=True)
    s.arrow((2.7, 1.74), (2.7, 2.04), color=PLUM, dashed=True)
    s.text(0.82, 2.2, "Dashed: the site runs\nwithout it", 7.4, QUIET, italic=True)
    s.save("running")


FIGURES = [doors, agent_loop, first_conversation, identity_ladder, web_bot_auth, own_key, oauth, lightning, four_rails, money,
           negotiation, network, peers, whole_session, pipeline, odds, note_life, running]


def main() -> int:
    global output_directory, output_format
    if len(sys.argv) > 1:
        output_directory, output_format = Path(sys.argv[1]), sys.argv[2]
    output_directory.mkdir(parents=True, exist_ok=True)
    for font in FONT_FILES:
        font_manager.fontManager.addfont(str(FONTS / font))
    plt.rcParams.update({"font.family": [SANS, "DejaVu Sans"], "pdf.fonttype": 3, "svg.fonttype": "path", "svg.hashsalt": "agent-news"})
    for figure in FIGURES:
        figure()
    print(f"{len(FIGURES)} figures in {output_directory}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
