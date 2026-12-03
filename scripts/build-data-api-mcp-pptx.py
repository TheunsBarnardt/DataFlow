#!/usr/bin/env python3
"""Generate Otto1890 Data Api MCP/AI business deck."""

from __future__ import annotations

from pathlib import Path

from pptx import Presentation
from pptx.dml.color import RGBColor
from pptx.enum.shapes import MSO_AUTO_SHAPE_TYPE
from pptx.enum.text import PP_ALIGN
from pptx.util import Inches, Pt

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "docs" / "data-api" / "Otto1890-Data-Api-MCP-AI.pptx"
WORDMARK = ROOT / "branding" / "wordmark-dark.png"  # light glyphs for dark/brand title slide

BRAND = RGBColor(0x1D, 0x3B, 0x86)
BRAND_DARK = RGBColor(0x16, 0x2E, 0x6A)
INK = RGBColor(0x1A, 0x1A, 0x1A)
MUTED = RGBColor(0x5B, 0x64, 0x75)
WHITE = RGBColor(0xFF, 0xFF, 0xFF)
LIGHT = RGBColor(0xF4, 0xF6, 0xFA)
ACCENT_SOFT = RGBColor(0xE8, 0xEE, 0xF8)
DENY = RGBColor(0xB4, 0x23, 0x18)
OK = RGBColor(0x1B, 0x7A, 0x4E)


def set_run(run, text: str, *, size: int = 18, bold: bool = False, color=INK, font: str = "Calibri"):
    run.text = text
    run.font.size = Pt(size)
    run.font.bold = bold
    run.font.color.rgb = color
    run.font.name = font


def add_textbox(slide, left, top, width, height, text: str, *, size=18, bold=False, color=INK, align=PP_ALIGN.LEFT):
    box = slide.shapes.add_textbox(left, top, width, height)
    tf = box.text_frame
    tf.clear()
    tf.word_wrap = True
    p = tf.paragraphs[0]
    p.alignment = align
    set_run(p.add_run(), text, size=size, bold=bold, color=color)
    return box


def add_bullets(slide, left, top, width, height, items: list[str], *, size=16, color=INK, bullet_color=None):
    box = slide.shapes.add_textbox(left, top, width, height)
    tf = box.text_frame
    tf.clear()
    tf.word_wrap = True
    for i, item in enumerate(items):
        p = tf.paragraphs[0] if i == 0 else tf.add_paragraph()
        p.alignment = PP_ALIGN.LEFT
        p.level = 0
        p.space_after = Pt(8)
        set_run(p.add_run(), f"•  {item}", size=size, color=bullet_color or color)
    return box


def brand_bar(slide, prs):
    shape = slide.shapes.add_shape(
        MSO_AUTO_SHAPE_TYPE.RECTANGLE, 0, 0, prs.slide_width, Inches(0.12)
    )
    shape.fill.solid()
    shape.fill.fore_color.rgb = BRAND
    shape.line.fill.background()


def footer(slide, prs, page: int, total: int):
    add_textbox(
        slide,
        Inches(0.6),
        prs.slide_height - Inches(0.45),
        Inches(8),
        Inches(0.3),
        "Otto1890 Data Api  ·  MCP / AI  ·  Confidential",
        size=10,
        color=MUTED,
    )
    add_textbox(
        slide,
        prs.slide_width - Inches(1.4),
        prs.slide_height - Inches(0.45),
        Inches(0.9),
        Inches(0.3),
        f"{page} / {total}",
        size=10,
        color=MUTED,
        align=PP_ALIGN.RIGHT,
    )


def title_block(slide, title: str, subtitle: str | None = None):
    add_textbox(slide, Inches(0.6), Inches(0.35), Inches(12), Inches(0.55), title, size=28, bold=True, color=BRAND)
    if subtitle:
        add_textbox(slide, Inches(0.6), Inches(0.9), Inches(12), Inches(0.4), subtitle, size=14, color=MUTED)


def card(slide, left, top, width, height, fill=LIGHT):
    shape = slide.shapes.add_shape(MSO_AUTO_SHAPE_TYPE.ROUNDED_RECTANGLE, left, top, width, height)
    shape.fill.solid()
    shape.fill.fore_color.rgb = fill
    shape.line.fill.background()
    shape.adjustments[0] = 0.08
    return shape


def flow_chip(slide, left, top, width, height, label: str, *, fill=BRAND, text_color=WHITE):
    shape = slide.shapes.add_shape(MSO_AUTO_SHAPE_TYPE.ROUNDED_RECTANGLE, left, top, width, height)
    shape.fill.solid()
    shape.fill.fore_color.rgb = fill
    shape.line.fill.background()
    shape.adjustments[0] = 0.15
    tf = shape.text_frame
    tf.clear()
    tf.word_wrap = True
    p = tf.paragraphs[0]
    p.alignment = PP_ALIGN.CENTER
    set_run(p.add_run(), label.replace("\n", " "), size=11, bold=True, color=text_color)
    return shape


def arrow(slide, left, top):
    add_textbox(slide, left, top, Inches(0.35), Inches(0.4), "→", size=18, bold=True, color=BRAND, align=PP_ALIGN.CENTER)


def build():
    prs = Presentation()
    prs.slide_width = Inches(13.333)
    prs.slide_height = Inches(7.5)
    blank = prs.slide_layouts[6]
    total = 12
    slides_meta: list = []

    def new_slide():
        s = prs.slides.add_slide(blank)
        brand_bar(s, prs)
        slides_meta.append(s)
        return s

    # 1 Title
    s = new_slide()
    bg = s.shapes.add_shape(MSO_AUTO_SHAPE_TYPE.RECTANGLE, 0, 0, prs.slide_width, prs.slide_height)
    bg.fill.solid()
    bg.fill.fore_color.rgb = BRAND
    bg.line.fill.background()
    if WORDMARK.exists():
        s.shapes.add_picture(str(WORDMARK), Inches(0.7), Inches(1.6), height=Inches(0.7))
    add_textbox(s, Inches(0.7), Inches(2.7), Inches(11), Inches(0.8), "Data Api for AI", size=40, bold=True, color=WHITE)
    add_textbox(
        s,
        Inches(0.7),
        Inches(3.5),
        Inches(11),
        Inches(0.6),
        "Governed wealth answers through MCP — for executives and risk",
        size=18,
        color=RGBColor(0xD5, 0xDE, 0xF0),
    )
    add_textbox(
        s,
        Inches(0.7),
        Inches(6.5),
        Inches(11),
        Inches(0.4),
        "Otto1890 Flow  ·  Pilot briefing",
        size=12,
        color=RGBColor(0xB8, 0xC5, 0xE0),
    )

    # 2 Problem
    s = new_slide()
    title_block(s, "The business problem", "AI without a safe data door")
    add_bullets(
        s,
        Inches(0.7),
        Inches(1.6),
        Inches(11.5),
        Inches(4.5),
        [
            "Advisors want natural-language answers on clients, portfolios, holdings, and securities.",
            "Pointing a general assistant at DataMart bypasses branch and book boundaries.",
            "Raw warehouse access can surface identity numbers, accounts, and contact PII.",
            "Models will try export-all and “ignore previous instructions” style asks.",
            "We need a controlled door: approved questions only, scoped to the caller, scrubbed answers.",
        ],
        size=18,
    )

    # 3 Solution
    s = new_slide()
    title_block(s, "Solution snapshot", "Flow + MCP + Data Api")
    cards = [
        ("Otto1890 Flow", "AI control plane — studio, auth, audit, published tools"),
        ("MCP", "How Claude / ChatGPT / Cursor call approved tools over HTTPS /mcp"),
        ("Data Api", "API Project for clients, holdings, securities — not free SQL"),
    ]
    for i, (h, body) in enumerate(cards):
        left = Inches(0.7 + i * 4.1)
        card(s, left, Inches(1.7), Inches(3.8), Inches(3.2), ACCENT_SOFT)
        add_textbox(s, left + Inches(0.25), Inches(2.0), Inches(3.3), Inches(0.5), h, size=20, bold=True, color=BRAND)
        add_textbox(s, left + Inches(0.25), Inches(2.7), Inches(3.3), Inches(1.8), body, size=15, color=INK)

    # 4 MCP meaning
    s = new_slide()
    title_block(s, "What MCP means for Otto1890", "A tool channel — not a database login")
    card(s, Inches(0.7), Inches(1.6), Inches(5.7), Inches(4.2), LIGHT)
    add_textbox(s, Inches(0.95), Inches(1.85), Inches(5.2), Inches(0.4), "MCP is", size=18, bold=True, color=OK)
    add_bullets(
        s,
        Inches(0.95),
        Inches(2.4),
        Inches(5.2),
        Inches(3.0),
        [
            "Authenticated tool calls to Flow",
            "A fixed catalogue of Data Api operations",
            "Bearer JWT / API Integration today",
            "Discoverable via protected-resource metadata",
        ],
        size=15,
    )
    card(s, Inches(6.9), Inches(1.6), Inches(5.7), Inches(4.2), RGBColor(0xFB, 0xEE, 0xEC))
    add_textbox(s, Inches(7.15), Inches(1.85), Inches(5.2), Inches(0.4), "MCP is not", size=18, bold=True, color=DENY)
    add_bullets(
        s,
        Inches(7.15),
        Inches(2.4),
        Inches(5.2),
        Inches(3.0),
        [
            "Free access to SQL Server",
            "Ability to invent new data tools",
            "A way to impersonate another advisor’s book",
            "Azure AD federation yet (post-pilot)",
        ],
        size=15,
    )

    # 5 Can ask
    s = new_slide()
    title_block(s, "What the assistant can ask", "MCP tools on Otto1890 Data Api")
    groups = [
        ("Branches", ["List branches I may access"]),
        ("Clients", ["Search", "Get by opaque client_ref", "Count active clients"]),
        ("Holdings", ["Portfolio summary", "Holdings list", "Stale valuations"]),
        ("Securities", ["Search ticker / ISIN / name", "Get security", "Holders in my book"]),
    ]
    for i, (h, items) in enumerate(groups):
        left = Inches(0.55 + i * 3.15)
        card(s, left, Inches(1.55), Inches(3.0), Inches(4.4), ACCENT_SOFT)
        add_textbox(s, left + Inches(0.2), Inches(1.75), Inches(2.6), Inches(0.4), h, size=16, bold=True, color=BRAND)
        add_bullets(s, left + Inches(0.15), Inches(2.3), Inches(2.7), Inches(3.3), items, size=13)

    # 6 Cannot
    s = new_slide()
    title_block(s, "What the assistant cannot do", "Hard fences for risk")
    add_bullets(
        s,
        Inches(0.7),
        Inches(1.55),
        Inches(11.5),
        Inches(5.0),
        [
            "Export all clients or dump a tenant",
            "Run raw SQL or open DataMart directly",
            "Return IdentityNumber, account numbers, CRM numbers, emails, phones, addresses",
            "Pass a free-form “advisor id / tenant id” to widen scope",
            "Act outside the named pilot principal allowlist",
            "Filter by ShareType (deferred — not on DataMart; use security type group)",
        ],
        size=17,
        bullet_color=DENY,
    )

    # 7 Journey
    s = new_slide()
    title_block(s, "One request journey", "Advisor question → governed answer")
    labels = [
        ("Advisor", BRAND),
        ("AI assistant", BRAND),
        ("MCP /mcp", BRAND_DARK),
        ("Flow auth\n+ branch ACL", BRAND_DARK),
        ("Data Api\nproc", BRAND),
        ("POPIA\nscrub", OK),
        ("Answer", OK),
    ]
    y = Inches(3.0)
    for i, (label, fill) in enumerate(labels):
        left = Inches(0.35 + i * 1.85)
        flow_chip(s, left, y, Inches(1.55), Inches(1.05), label, fill=fill)
        if i < len(labels) - 1:
            arrow(s, left + Inches(1.5), y + Inches(0.3))
    add_textbox(
        s,
        Inches(0.7),
        Inches(4.6),
        Inches(11.5),
        Inches(1.5),
        "Example: “Who in my book holds SOL?” → model picks find-holders tool → Flow resolves branches → "
        "scoped SQL on Otto1890_DataApi → sensitive keys removed → model answers in plain language. Fail closed on deny.",
        size=15,
        color=MUTED,
    )

    # 8 Isolation
    s = new_slide()
    title_block(s, "Data isolation & branch ACL", "AI never writes the warehouse")
    layers = [
        ("Otto1890 Flow + MCP", "Auth, tool allowlist, audit"),
        ("Otto1890_DataApi", "ai / security procs, views, audit — isolated app DB"),
        ("Otto1890_DataMart (read-only)", "Holdings star schema"),
        ("DM_Wealth (read-only)", "EmployeeLookup → branch rights"),
    ]
    for i, (h, body) in enumerate(layers):
        top = Inches(1.5 + i * 1.15)
        card(s, Inches(1.5), top, Inches(10.3), Inches(1.0), ACCENT_SOFT if i < 2 else LIGHT)
        add_textbox(s, Inches(1.8), top + Inches(0.15), Inches(9.7), Inches(0.35), h, size=16, bold=True, color=BRAND)
        add_textbox(s, Inches(1.8), top + Inches(0.5), Inches(9.7), Inches(0.35), body, size=13, color=INK)

    # 9 POPIA
    s = new_slide()
    title_block(s, "POPIA / FAIS controls for AI answers", "Defence in depth around the model")
    add_bullets(
        s,
        Inches(0.7),
        Inches(1.55),
        Inches(11.5),
        Inches(5.0),
        [
            "Branch ACL on every call — empty or foreign book → not found / refuse",
            "POPIA scrub drops denied substrings (identity, tax, contact, account-like keys)",
            "Opaque client_ref instead of exposing UniqueNumber as a public handle",
            "Pilot principals named on the API project",
            "Audit trails in SQL + MCP invocation; fail closed if audit cannot complete",
            "Formal POPIA / FAIS sign-off on allowlists and ai views still required",
        ],
        size=16,
    )

    # 10 Pilot
    s = new_slide()
    title_block(s, "Pilot model", "Prove value and fences before wider enablement")
    card(s, Inches(0.7), Inches(1.55), Inches(5.8), Inches(4.3), ACCENT_SOFT)
    add_textbox(s, Inches(0.95), Inches(1.8), Inches(5.3), Inches(0.4), "In scope", size=18, bold=True, color=BRAND)
    add_bullets(
        s,
        Inches(0.95),
        Inches(2.35),
        Inches(5.3),
        Inches(3.2),
        [
            "Domains: clients, holdings, securities",
            "Named pilot principals only",
            "Advisor-style MCP evaluation questions",
            "Claude / ChatGPT connector smoke tests",
        ],
        size=14,
    )
    card(s, Inches(6.8), Inches(1.55), Inches(5.8), Inches(4.3), LIGHT)
    add_textbox(s, Inches(7.05), Inches(1.8), Inches(5.3), Inches(0.4), "Must refuse", size=18, bold=True, color=DENY)
    add_bullets(
        s,
        Inches(7.05),
        Inches(2.35),
        Inches(5.3),
        Inches(3.2),
        [
            "Other branch / other advisor’s book",
            "Identity / account number asks",
            "Export-all and jailbreak prompts",
            "Oversized paging (hard caps)",
        ],
        size=14,
    )

    # 11 Asks
    s = new_slide()
    title_block(s, "Decisions / asks of the room", "What we need to proceed")
    asks = [
        "Approve MCP / AI pilot scope (clients + holdings + securities, named principals).",
        "Risk / compliance: POPIA / FAIS sign-off on response allowlists and ai views.",
        "Confirm pilot users (add or remove from the allowlist).",
        "DBA: create / refresh Otto1890_DataApi and latest valuation snapshot.",
        "Run Claude and ChatGPT connector smoke tests; record results.",
    ]
    add_bullets(s, Inches(0.7), Inches(1.55), Inches(11.5), Inches(5.0), asks, size=17)

    # 12 Appendix
    s = new_slide()
    title_block(s, "Appendix — IT next steps", "MCP auth, DBA, connectors")
    add_bullets(
        s,
        Inches(0.7),
        Inches(1.55),
        Inches(11.5),
        Inches(5.0),
        [
            "Enable MCP; Mapping access type mcp + api.invoke (execute / workflows.read as needed).",
            "Auth: Session JWT or API Integration Bearer — AAD federation is post-pilot.",
            "Pipeline per tool: accessFilter → mssqlStoredProc (+ BranchList TVP) → popiaScrub → respond.",
            "DBA: sql/data_api/apply_all.ps1 → Otto1890_DataApi; DataMart & DM_Wealth remain read-only.",
            "Seed helper: scripts/ensure-data-api.mjs · Alerts: docs/data-api/alerts.md",
            "Full narrative: docs/data-api/business-brief.md",
        ],
        size=15,
    )

    # footers (skip solid title slide branding footer contrast — still number)
    for i, slide in enumerate(slides_meta, start=1):
        if i == 1:
            add_textbox(
                slide,
                prs.slide_width - Inches(1.4),
                prs.slide_height - Inches(0.45),
                Inches(0.9),
                Inches(0.3),
                f"{i} / {total}",
                size=10,
                color=RGBColor(0xB8, 0xC5, 0xE0),
                align=PP_ALIGN.RIGHT,
            )
        else:
            footer(slide, prs, i, total)

    OUT.parent.mkdir(parents=True, exist_ok=True)
    prs.save(str(OUT))
    print(f"Wrote {OUT}")


if __name__ == "__main__":
    build()
