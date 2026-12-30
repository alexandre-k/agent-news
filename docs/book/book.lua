-- Pandoc filter that turns the guide into a book. Ported from the TrailGraph book.
--
-- Shared by both editions (LaTeX for the PDF, HTML for the web): it recognises parts, chapters,
-- sections and appendices from the headings, numbers figures by chapter, makes "§5.2", "Chapter 7",
-- "Appendix B" and links to the chapters' files real cross-references, and gives the callouts,
-- tables and code of the guide their book form.

local REPOSITORY_FILE_URL = "https://github.com/alexandre-k/agent-news/blob/master/"
-- GitHub's own alert blocks (`> [!NOTE]`), which it draws in the same five colours.
local CALLOUTS = {
  NOTE = "conceptbox", TIP = "trybox", IMPORTANT = "statusbox", WARNING = "warnbox", CAUTION = "limitbox"
}
local UNITS = {}
for unit in ("s ms MB KB GB % sats sat satoshis seconds minutes hours days weeks months years questions stories notes articles sources agents tools characters words calls"):gmatch("%S+") do
  UNITS[unit] = true
end
local LONGEST_CODE_WORD = 78 -- characters of code that fit on one line inside a callout
local TEXT_WIDTH_CHARACTERS = 92 -- how many table characters fit on one line of the page

local is_latex = FORMAT:match("latex") ~= nil
local is_html = FORMAT:match("html") ~= nil
local stringify = pandoc.utils.stringify

local labels = {}          -- "7", "7.3", "H.1", "II" -> true when the book has that heading
local figure_numbers = {}  -- image name -> "7.2"
local index_terms = {}
local state = { chapter = "", chapter_key = "", section = "", indexed = {}, box_depth = 0 }

local function latex(text) return pandoc.RawInline("latex", text) end
local function latex_block(text) return pandoc.RawBlock("latex", text) end
local function html(text) return pandoc.RawInline("html", text) end
local function html_block(text) return pandoc.RawBlock("html", text) end

local ESCAPES = {
  ["\\"] = "\\textbackslash{}", ["{"] = "\\{", ["}"] = "\\}", ["$"] = "\\$", ["&"] = "\\&",
  ["#"] = "\\#", ["%"] = "\\%", ["_"] = "\\_", ["^"] = "\\textasciicircum{}", ["~"] = "\\textasciitilde{}"
}
local function escape_latex(text) return (text:gsub("[\\{}$&#%%_^~]", ESCAPES)) end

local function to_latex(content)
  local blocks = content
  if #content == 0 then return "" end
  if content[1].t and pandoc.utils.type(content) == "Inlines" then blocks = { pandoc.Plain(content) } end
  return (pandoc.write(pandoc.Pandoc(blocks), "latex"):gsub("%s+$", ""))
end

---------------------------------------------------------------------------------------------------
-- Inline elements
---------------------------------------------------------------------------------------------------

-- Paths and identifiers may break after a separator or at a camelCase hump, never with a hyphen.
local function breakable_code(text)
  local pieces = {}
  local characters_since_break = 0
  for position, code_point in utf8.codes(text) do
    local character = utf8.char(code_point)
    local rest = text:sub(position + #character)
    characters_since_break = characters_since_break + 1
    pieces[#pieces + 1] = escape_latex(character):gsub("^ $", "\\ \\allowbreak{}")
    local separator = character:match("[/_%.:,=&?|%-%)%(>]")
    local hump = character:match("%l") and rest:match("^%u")
    if (separator or hump) and #rest > 2 and characters_since_break > 2 and not rest:match("^[/:%)%.]") then
      pieces[#pieces + 1] = "\\allowbreak{}"
      characters_since_break = 0
    end
  end
  return table.concat(pieces)
end

local function reference(label, text)
  if not labels[label] then return nil end
  if is_latex then return latex("\\hyperref[sec:" .. label .. "]{" .. escape_latex(text) .. "}") end
  return pandoc.Link(text, "#sec-" .. label:lower():gsub("%.", "-"))
end

local function figure_reference(name, bare)
  local number = figure_numbers[name]
  if not number then return nil end
  if is_latex then
    return latex((bare and "" or "Figure~") .. "\\ref{fig:" .. name .. "}")
  end
  return pandoc.Link((bare and "" or "Figure ") .. number, "#fig-" .. name)
end

-- "§14.3)," or "(§9.4)" inside one word.
local function split_section_signs(text)
  local result = pandoc.Inlines({})
  local cursor, found = 1, false
  while true do
    local first, last, label = text:find("§([%w]+%.?%d*)", cursor)
    if not first then break end
    local link = reference(label, "§" .. label)
    if link then
      if first > cursor then result:insert(pandoc.Str(text:sub(cursor, first - 1))) end
      result:insert(link)
      cursor, found = last + 1, true
    else
      io.stderr:write("BROKEN REFERENCE: §" .. label .. " in chapter " .. state.chapter_key .. "\n")
      result:insert(pandoc.Str(text:sub(cursor, last)))
      cursor = last + 1
    end
  end
  if not found then return nil end
  if cursor <= #text then result:insert(pandoc.Str(text:sub(cursor))) end
  return result
end

-- "7", "7)", "10–15).", "II," after "Chapter", "Chapters", "Part" or "Appendix".
local function split_labels(text)
  local result = pandoc.Inlines({})
  local found = false
  for piece, separator in (text .. "\0"):gmatch("([%w%.]*)([^%w%.]*)") do
    local label, trailing = piece:match("^(.-)(%.?)$")
    local link = label ~= "" and reference(label, label)
    if link then
      result:insert(link)
      found = true
      separator = trailing .. separator
    elseif piece ~= "" then
      separator = piece .. separator
    end
    separator = separator:gsub("\0", "")
    if separator ~= "" then result:insert(pandoc.Str(separator)) end
  end
  return found and result or nil
end

local REFERENCE_WORDS = { Chapter = true, Chapters = true, Part = true, Parts = true, Appendix = true, chapters = true }

local function link_references(inlines)
  local result = pandoc.Inlines({})
  local index = 1
  while index <= #inlines do
    local element, following, after = inlines[index], inlines[index + 1], inlines[index + 2]
    local gap = following and (following.t == "Space" or following.t == "SoftBreak")
    if element.t == "Str" then
      local word = element.text:match("(%a+)$")
      local digits = element.text:match("%d$")
      local references = REFERENCE_WORDS[word or ""] and gap and after and after.t == "Str" and split_labels(after.text)
      if references then
        result:insert(element)
        result:insert(pandoc.Str("\u{a0}"))
        result:extend(references)
        index = index + 3
      elseif digits and gap and after and after.t == "Str" and UNITS[after.text:match("^[^%.,;:%)!?–—]+") or ""] then
        result:insert(pandoc.Str(element.text .. "\u{a0}" .. after.text))
        index = index + 3
      elseif word == "Figure" and gap and after and after.t == "Code" and figure_numbers[after.text] then
        result:insert(element)
        result:insert(pandoc.Str("\u{a0}"))
        result:insert(figure_reference(after.text, true))
        index = index + 3
      else
        local pieces = split_section_signs(element.text)
        if pieces then result:extend(pieces) else result:insert(element) end
        index = index + 1
      end
    else
      result:insert(element)
      index = index + 1
    end
  end
  return result
end

local function render_code(element)
  if is_latex then return latex("\\bookcode{" .. breakable_code(element.text) .. "}") end
end

-- Links as GitHub needs them: to another chapter's file, or to a file of the repository.
local function render_link(element)
  local target = element.target
  local number = target:match("^(%d%d)%-[%w%-]+%.md") or target:match("^appendix%-(%a)%-[%w%-]+%.md")
  if number then
    local label = tonumber(number) and tostring(tonumber(number)) or number:upper()
    if not labels[label] then io.stderr:write("BROKEN REFERENCE: " .. target .. "\n") end
    if is_latex then return latex("\\hyperref[sec:" .. label .. "]{" .. to_latex(element.content) .. "}") end
    element.target = "#sec-" .. label:lower()
    return element
  end
  local path = target:match("^%.%./%.%./([^#]+)")
  if path then
    element.target = REPOSITORY_FILE_URL .. path
    target = nil -- the name of the file is in the text already
  elseif target:match("^#") then
    return element -- a reference made above
  elseif target:match("^%.") or not target:match("^%a+:") then
    io.stderr:write("BROKEN REFERENCE: " .. target .. "\n")
  end
  if is_latex and target and target:match("^https?://") and stringify(element.content) ~= target then
    local shown = target:gsub("^https?://", ""):gsub("/$", "")
    return { element, latex("\\footnote{\\url{" .. shown .. "}}") } -- paper cannot be clicked
  end
  return element
end

local function render_math(element)
  if is_latex and element.mathtype == "DisplayMath" then
    return latex("\\bookdisplay{" .. element.text:gsub("^%s+", ""):gsub("%s+$", "") .. "}")
  end
end

local function finish_inlines(inlines)
  local linked = link_references(inlines:walk({ Inlines = link_references }))
  return linked:walk({ Code = render_code, Link = render_link, Math = render_math })
end

---------------------------------------------------------------------------------------------------
-- Index
---------------------------------------------------------------------------------------------------

local function load_index_terms(path)
  local file = path and io.open(path)
  if not file then return end
  for line in file:lines() do
    if line:match("%S") and not line:match("^#") then
      local entry, patterns = line:match("^(.-)%s*=%s*(.+)$")
      if not entry then entry, patterns = line:match("^%s*(.-)%s*$"), line:match("([^!]+)$") end
      local term = { entry = entry, patterns = {} }
      for pattern in patterns:gmatch("[^|]+") do
        term.patterns[#term.patterns + 1] = pattern:match("^%s*(.-)%s*$"):lower()
      end
      index_terms[#index_terms + 1] = term
    end
  end
  file:close()
end

local function find_word(text, pattern)
  local cursor = 1
  while true do
    local first, last = text:find(pattern, cursor, true)
    if not first then return nil end
    local before, after = text:sub(first - 1, first - 1), text:sub(last + 1, last + 1)
    if not before:match("[%w_]") and not after:match("[%w_]") then return first end
    if after == "s" and not text:sub(last + 2, last + 2):match("%w") then return first end
    cursor = last + 1
  end
end

local function index_command(entry, style)
  local sort_key, shown = entry:match("^(.-)@(.+)$")
  local quoted = (shown or entry):gsub("`([^`]+)`", function(code) return "\\bookcode{" .. escape_latex(code) .. "}" end)
  if not shown and quoted ~= entry then
    sort_key = entry:gsub("`", ""):gsub("^[:_]+", "")
  end
  return "\\index{" .. (sort_key and (sort_key .. "@" .. quoted) or quoted) .. (style or "") .. "}"
end

-- One locator per chapter, at the first mention; bold where the guide defines the term.
local function add_index_marks(inlines)
  if not is_latex or #index_terms == 0 or state.chapter_key == "" then return inlines end
  local text, starts = "", {}
  for position, element in ipairs(inlines) do
    starts[position] = #text + 1
    text = text .. ((element.t == "Space" or element.t == "SoftBreak") and " " or stringify(element):gsub("’", "'"))
  end
  text = text:lower()
  local marks = {}
  for _, term in ipairs(index_terms) do
    local seen = state.chapter_key .. "\0" .. term.entry
    if not state.indexed[seen] then
      for _, pattern in ipairs(term.patterns) do
        local found = find_word(text, pattern)
        if found then
          local position = 1
          while starts[position + 1] and starts[position + 1] <= found do position = position + 1 end
          local defined = inlines[position].t == "Strong" and #stringify(inlines[position]) < #pattern + 12
          marks[position] = (marks[position] or "") .. index_command(term.entry, defined and "|textbf" or "")
          state.indexed[seen] = true
          break
        end
      end
    end
  end
  local result = pandoc.Inlines({})
  for position, element in ipairs(inlines) do
    if marks[position] then result:insert(latex(marks[position])) end
    result:insert(element)
  end
  return result
end

---------------------------------------------------------------------------------------------------
-- Headings
---------------------------------------------------------------------------------------------------

local function split_first(inlines, count)
  local head, tail = pandoc.Inlines({}), pandoc.Inlines({})
  for position, element in ipairs(inlines) do
    if position <= count then head:insert(element) else tail:insert(element) end
  end
  return head, tail
end

local function without_prefix(inlines, words)
  local _, rest = split_first(inlines, words)
  while rest[1] and rest[1].t == "Space" do rest:remove(1) end
  return rest
end

-- A running head has one line: cut the title at its first natural stop.
local function short_title(title)
  local text = title
  if utf8.len(text) > 44 then
    for _, stop in ipairs({ " — ", ": ", " (", ", and " }) do
      local first = text:find(stop, 1, true)
      if first and first > 12 then text = text:sub(1, first - 1) end
    end
  end
  return text
end

local function plain_title(inlines) return stringify(inlines) end

-- Never leave one short word alone on the last line of a title.
local function tie_last_words(inlines)
  local tied, position, letters = inlines:clone(), #inlines, 0
  while position > 6 and letters < 8 and tied[position].t == "Str" and tied[position - 1].t == "Space" do
    letters = letters + #tied[position].text
    if letters < 8 then tied[position - 1] = pandoc.Str("\u{a0}") end
    position = position - 2
  end
  return tied
end

local function heading_command(command, label, inlines, extra)
  local plain = plain_title(inlines)
  local rendered = to_latex(finish_inlines(tie_last_words(inlines)))
  local bookmark = "\\texorpdfstring{" .. rendered .. "}{" .. escape_latex(plain) .. "}"
  return latex_block("\\" .. command .. "{" .. (label or "") .. "}{" .. bookmark .. "}{"
    .. escape_latex(short_title(plain)) .. "}" .. (extra or ""))
end

local function heading_kind(header, matter)
  local text = stringify(header.content)
  if header.level == 1 then
    local roman, title = text:match("^Part ([IVX]+)%. (.+)$")
    if roman then return { kind = "part", label = roman, title = pandoc.Inlines(title), matter = "part" } end
    local letter = text:match("^Appendix (%u)%. ")
    if letter then return { kind = "chapter", label = letter, title = without_prefix(header.content, 3), matter = "back" } end
    return { kind = "opening", label = text:match("^%w+"), title = header.content, matter = matter == "part" and "back" or matter }
  end
  if header.level == 2 and matter == "part" then
    return { kind = "chapter", label = text:match("^(%d+)%. "), title = without_prefix(header.content, 1) }
  end
  local number = text:match("^([%dA-Z]+%.%d+) ")
  if number then return { kind = "section", label = number, title = without_prefix(header.content, 1) } end
  if header.level >= 4 then return { kind = "subsection", title = header.content } end
  return { kind = "plainsection", title = header.content }
end

local LATEX_HEADINGS = {
  part = "bookpart", chapter = "bookchapter", opening = "bookopening",
  section = "booksection", plainsection = "bookplainsection", subsection = "booksubsection"
}

local function html_heading(heading)
  local levels = { part = 1, chapter = 1, opening = 1, section = 2, plainsection = 2, subsection = 3 }
  local content = finish_inlines(heading.title)
  if heading.kind == "chapter" or heading.kind == "section" then
    content:insert(1, pandoc.Space())
    content:insert(1, pandoc.Span(heading.label, { class = "number" }))
  elseif heading.kind == "part" then
    content:insert(1, pandoc.Space())
    content:insert(1, pandoc.Span("Part " .. heading.label, { class = "number" }))
  end
  local identifier = heading.label and ("sec-" .. heading.label:lower():gsub("%.", "-")) or
    "sec-" .. state.chapter_key:lower() .. "-" .. stringify(heading.title):lower():gsub("[^%w]+", "-"):gsub("%-$", "")
  return { pandoc.Header(levels[heading.kind], content, { id = identifier, class = heading.kind }) }
end

local function render_heading(heading)
  if heading.kind == "chapter" or heading.kind == "opening" then state.chapter_key = heading.label end
  if is_html then return html_heading(heading) end
  local command = heading.kind == "chapter" and heading.label:match("%u") and "bookappendix" or LATEX_HEADINGS[heading.kind]
  return { heading_command(command, heading.label, heading.title) }
end

---------------------------------------------------------------------------------------------------
-- Tables: natural widths when they fit, otherwise the wide columns share what the narrow ones leave
---------------------------------------------------------------------------------------------------

local function cell_measure(blocks)
  local text = stringify(pandoc.Div(blocks))
  local function width(words) -- in Latin letters; a kana or kanji is as wide as two
    local letters = 0
    for _, codepoint in utf8.codes(words) do letters = letters + (codepoint >= 0x2E80 and 2 or 1) end
    return letters
  end
  local longest_word = 0
  for word in text:gmatch("[^%s%-]+%-?") do longest_word = math.max(longest_word, width(word)) end
  return width(text), longest_word + 0.6
end

local function table_rows(element)
  local head, body = element.head.rows, pandoc.List({})
  for _, section in ipairs(element.bodies) do
    body:extend(section.head)
    body:extend(section.body)
  end
  return head, body
end

local function column_widths(rows, column_count, available)
  local natural, minimum = {}, {}
  for column = 1, column_count do natural[column], minimum[column] = 3, 3 end
  for column, cell in ipairs(rows[1].cells) do -- bold headings, which are never hyphenated
    local length, word = cell_measure(cell.contents)
    natural[column], minimum[column] = math.min(length, word) * 1.2, word * 1.2
  end
  for _, row in ipairs(rows) do
    for column, cell in ipairs(row.cells) do
      local length, word = cell_measure(cell.contents)
      natural[column] = math.max(natural[column], length)
      minimum[column] = math.max(minimum[column], word)
    end
  end
  for column = 1, column_count do
    if natural[column] < 16 then natural[column] = natural[column] + 1.5 end
  end
  local total = 0
  for column = 1, column_count do total = total + natural[column] end
  if total + 2 * column_count <= available then return nil end
  available = available - 2 * (column_count - 1)
  local widths, spare = {}, 0
  local longest_word = 22
  repeat -- the longest words, which are code, may be broken where the others leave no room for them
    longest_word, spare = longest_word - 1, available
    for column = 1, column_count do
      widths[column] = math.min(natural[column], minimum[column], longest_word)
      spare = spare - widths[column]
    end
  until spare > 0.08 * available or longest_word < 6
  while spare > 0.5 do -- the room left goes to the columns with the most still to say
    local weight = 0
    for column = 1, column_count do weight = weight + math.sqrt(math.max(natural[column] - widths[column], 0)) end
    if weight == 0 then break end
    local given = 0
    for column = 1, column_count do
      local wanted = math.max(natural[column] - widths[column], 0)
      local share = math.min(spare * math.sqrt(wanted) / weight, wanted)
      widths[column], given = widths[column] + share, given + share
    end
    spare = spare - given
  end
  for column = 1, column_count do widths[column] = widths[column] / available end
  return widths
end

local function line_count(rows, widths, available)
  local lines = 0
  for _, row in ipairs(rows) do
    local tallest = 1
    for column, cell in ipairs(row.cells) do
      local length = cell_measure(cell.contents)
      if widths then tallest = math.max(tallest, math.ceil(length * 1.1 / (widths[column] * available))) end
    end
    lines = lines + tallest
  end
  return lines
end

local LONGEST_UNBROKEN_TABLE = 18 -- lines; anything longer may continue on the next page

local function render_table(source, follows_text)
  local element = source:walk({ Inlines = link_references }):walk({ Code = render_code, Link = render_link })
  if is_html then return pandoc.Div({ element }, { class = "table-scroll" }) end
  local head, body = table_rows(source) -- measured before the cells turn into LaTeX
  local column_count = #element.colspecs
  local all_rows = pandoc.List({})
  all_rows:extend(head)
  all_rows:extend(body)
  local in_box = state.box_depth > 0
  local widths = column_widths(all_rows, column_count, in_box and TEXT_WIDTH_CHARACTERS - 7 or TEXT_WIDTH_CHARACTERS)
  head, body = table_rows(element)
  local specification = {}
  for column = 1, column_count do
    local right = element.colspecs[column][1] == "AlignRight"
    local center = element.colspecs[column][1] == "AlignCenter"
    if widths then
      specification[column] = string.format(
        ">{%s\\arraybackslash}p{\\dimexpr%.4f\\linewidth-%d\\tabcolsep*%d/%d\\relax}",
        right and "\\raggedleft" or center and "\\centering" or "\\tablecell", widths[column], 2, column_count - 1, column_count)
    else
      specification[column] = right and "r" or center and "c" or "l"
    end
  end
  local function row_text(row, is_head)
    local cells = {}
    for column, cell in ipairs(row.cells) do
      local text = to_latex(cell.contents)
      cells[column] = is_head and ("\\tablehead{" .. text .. "}") or text
    end
    return table.concat(cells, " & ") .. " \\\\"
  end
  local lines = {}
  local unbroken = in_box or line_count(all_rows, widths, TEXT_WIDTH_CHARACTERS) <= LONGEST_UNBROKEN_TABLE
  local environment = unbroken and "tabular" or "longtable"
  lines[#lines + 1] = (follows_text and "\\par\\nobreak" or "") .. "\\begin{booktable}"
  lines[#lines + 1] = "\\begin{" .. environment .. "}" .. (unbroken and "" or "[l]")
    .. "{@{}" .. table.concat(specification) .. "@{}}"
  lines[#lines + 1] = "\\toprule"
  for _, row in ipairs(head) do lines[#lines + 1] = row_text(row, true) end
  lines[#lines + 1] = "\\midrule"
  if not unbroken then lines[#lines + 1] = "\\endhead" end
  for position, row in ipairs(body) do
    lines[#lines + 1] = row_text(row, false)
    if position < #body and widths then
      local keep = position == #body - 1 and "\\noalign{\\nobreak}" or "" -- no last row alone on a page
      lines[#lines + 1] = keep .. "\\tablerowskip" .. keep
    end
  end
  lines[#lines + 1] = "\\bottomrule"
  lines[#lines + 1] = "\\end{" .. environment .. "}"
  lines[#lines + 1] = "\\end{booktable}"
  return latex_block(table.concat(lines, "\n"))
end

---------------------------------------------------------------------------------------------------
-- Figures and code
---------------------------------------------------------------------------------------------------

local function first_image(figure)
  local image
  figure:walk({ Image = function(found) image = image or found end })
  return image
end

local function render_figure(figure)
  local image = first_image(figure)
  local name = image.src:match("([^/]+)%.svg$")
  local caption = finish_inlines(pandoc.utils.blocks_to_inlines(figure.caption.long))
  if is_html then
    local number = figure_numbers[name]
    caption:insert(1, pandoc.Space())
    caption:insert(1, pandoc.Span("Figure " .. number, { class = "number" }))
    local source = "figures/" .. name .. ".svg"
    return pandoc.Div({
      html_block('<figure id="fig-' .. name .. '"><a href="' .. source .. '">'),
      pandoc.Plain({ pandoc.Image(stringify(image.caption), source) }),
      html_block("</a><figcaption>"), pandoc.Plain(caption), html_block("</figcaption></figure>")
    })
  end
  return latex_block("\\bookfigure{" .. name .. "}{" .. to_latex(caption) .. "}")
end

local function render_code_block(block)
  if is_html then return block end
  local _, line_count = block.text:gsub("\n", "")
  local keep_together = line_count < 16 and ("\\ensurespace{\\dimexpr" .. (line_count + 3) .. "\\codelineheight\\relax}\n") or ""
  -- A key or a signature has no space to break at: such a block may break inside a word.
  local anywhere = block.text:find("%S" .. ("%S"):rep(LONGEST_CODE_WORD)) ~= nil
  local before, after = keep_together .. (anywhere and "\\longwordstrue\n" or ""), anywhere and "\\longwordsfalse" or ""
  local language = block.classes[1]
  if anywhere or language == nil or language == "text" then -- colours would keep it from breaking
    local escaped = block.text:gsub("[\\{}]", { ["\\"] = "\\textbackslash{}", ["{"] = "\\{", ["}"] = "\\}" })
    return { latex_block(before .. "\\begin{Shaded}\n\\begin{Highlighting}[]\n" .. escaped .. "\n\\end{Highlighting}\n\\end{Shaded}\n" .. after) }
  end
  if before == "" then return { block } end
  return { latex_block(before), block }
end

---------------------------------------------------------------------------------------------------
-- Callouts, asides, paragraphs
---------------------------------------------------------------------------------------------------

local render_blocks

-- "Core idea: The ladder." -> eyebrow "Core idea", title "The ladder".
local function split_title(strong)
  local content = strong.content
  for position, element in ipairs(content) do
    if element.t == "Str" and element.text:match(":$") and position <= 5 then
      local eyebrow = stringify(split_first(content, position)):gsub(":$", "")
      if not content[position + 1] then return eyebrow, pandoc.Inlines({}) end
      return eyebrow, without_prefix(content, position)
    end
  end
  return nil, content
end

local function trim_title(inlines)
  local last = inlines[#inlines]
  if last and last.t == "Str" then
    local trimmed = last.text:gsub("[%.:]$", "")
    if trimmed == "" then inlines:remove(#inlines) else inlines[#inlines] = pandoc.Str(trimmed) end
  end
  return inlines
end

-- The bold first line of a callout, when it stands on a line of its own.
local function take_title(blocks)
  local first = blocks[1]
  if not first or first.t ~= "Para" then return nil end
  local strong, separator = first.content[1], first.content[2]
  if not strong or strong.t ~= "Strong" or (separator and separator.t ~= "SoftBreak") then return nil end
  first.content:remove(1)
  if separator then first.content:remove(1) end
  if #first.content == 0 then blocks:remove(1) end
  local eyebrow, title = split_title(strong)
  if title[1] and title[1].t == "Str" and title[1].text:match("^%l") then
    title[1] = pandoc.Str((title[1].text:gsub("^%l", string.upper))) -- "The idea: weigh" -> "Weigh"
  end
  return trim_title(title), eyebrow
end

local function render_quote(quote)
  local first = quote.content[1]
  local kind = first and first.t == "Para" and first.content[1] and stringify(first.content[1]):match("^%[!(%u+)%]$")
  if not CALLOUTS[kind] then return quote end
  local blocks = quote.content
  first.content = without_prefix(first.content, 1)
  if first.content[1] and first.content[1].t == "SoftBreak" then first.content:remove(1) end
  if #first.content == 0 then blocks:remove(1) end
  local title, eyebrow = take_title(blocks)
  state.box_depth = state.box_depth + 1
  local body = render_blocks(blocks)
  state.box_depth = state.box_depth - 1
  if is_html then
    local result = pandoc.Blocks({})
    if eyebrow then result:insert(pandoc.Div({ pandoc.Plain(eyebrow) }, { class = "eyebrow" })) end
    if title and #title > 0 then result:insert(pandoc.Div({ pandoc.Plain(finish_inlines(title)) }, { class = "callout-title" })) end
    result:extend(body)
    return pandoc.Div(result, { class = "callout callout-" .. kind:lower() })
  end
  local environment = CALLOUTS[kind]
  local result = pandoc.Blocks({ latex_block("\\begin{" .. environment .. "}{" .. escape_latex(eyebrow or "") .. "}{"
    .. (title and to_latex(finish_inlines(title)) or "") .. "}") })
  result:extend(body)
  result:insert(latex_block("\\end{" .. environment .. "}"))
  return result
end

-- "**Worked example.** Suppose ..." opens with a run-in head; so does a line that is all bold.
local function is_run_in(paragraph)
  local lead = paragraph.content[1]
  if not lead or lead.t ~= "Strong" then return false end
  local text = stringify(lead)
  return text:match("[%.:!?%)]$") ~= nil or text:match("^Q:") ~= nil or #paragraph.content == 1
end

local function is_display(element)
  return element ~= nil and element.t == "Math" and element.mathtype == "DisplayMath"
end

-- A formula set off by blank lines still belongs to the sentence around it.
local function join_formulas(blocks)
  local result = pandoc.Blocks({})
  for _, block in ipairs(blocks) do
    local before = result[#result]
    if block.t == "Para" and before and before.t == "Para" then
      local first = block.content[1]
      local only_formula = #block.content == 1 and is_display(first)
      local goes_on = is_display(before.content[#before.content]) and first.t == "Str" and first.text:match("^%l")
      if only_formula or goes_on then
        before.content:insert(pandoc.SoftBreak())
        before.content:extend(block.content)
      else
        result:insert(block)
      end
    else
      result:insert(block)
    end
  end
  return result
end

-- Formulas and code typed flush left between "1." and "2." end one list and start another. They
-- belong to the step above them, so the pieces are put back into a single list.
local function join_steps(blocks)
  local result = pandoc.Blocks({})
  local last_list
  for _, block in ipairs(blocks) do
    if block.t == "OrderedList" and last_list and block.start == result[last_list].start + #result[last_list].content then
      local steps = result[last_list].content
      while #result > last_list do steps[#steps]:insert(result:remove(last_list + 1)) end
      steps:extend(block.content)
      result[last_list].content = steps
    elseif block.t == "Para" and is_display(block.content[1]) and last_list == #result and #result > 0 then
      local steps = result[last_list].content
      steps[#steps]:insert(block)
      result[last_list].content = steps
    else
      result:insert(block)
      if block.t == "OrderedList" then last_list = #result
      elseif block.t == "Header" or block.t == "Div" or block.t == "Figure" then last_list = nil end
    end
  end
  return result
end

local function render_paragraph(paragraph, previous)
  local run_in = is_run_in(paragraph) and not state.in_list
  local alone = run_in and #paragraph.content == 1
  local starts_with_formula = is_display(paragraph.content[1])
  local after_formula = previous and previous.t == "Para" and is_display(previous.last_inline)
  local content = finish_inlines(add_index_marks(paragraph.content))
  if is_html then
    paragraph.content = content
    if run_in then return pandoc.Div({ paragraph }, { class = "run-in" }) end
    return paragraph
  end
  if run_in then
    for position, element in ipairs(content) do
      if element.t == "Strong" then
        content[position] = latex("\\runin{" .. to_latex(element.content) .. "}")
        break
      end
    end
    content:insert(1, latex("\\runinskip "))
    if alone then content:insert(latex("\\nopagebreak")) end
  elseif starts_with_formula then
    content[1] = latex((content[1].text:gsub("^\\bookdisplay", "\\displayalone")))
  elseif not state.in_list and state.box_depth == 0 and (after_formula or not (previous and previous.t == "Para")) then
    content:insert(1, latex("\\noindent "))
  end
  local rendered = pandoc.Para(content)
  if alone then return { rendered, latex_block("\\afterheadline") } end
  return rendered
end

function render_blocks(blocks)
  local result = pandoc.Blocks({})
  local previous
  for _, block in ipairs(join_formulas(join_steps(blocks))) do
    local rendered
    local shape = { t = block.t, last_inline = (block.t == "Para" or block.t == "Plain") and block.content[#block.content] }
    if block.t == "Para" or block.t == "Plain" then
      rendered = render_paragraph(block, previous)
    elseif block.t == "BlockQuote" then rendered = render_quote(block)
    elseif block.t == "Figure" then rendered = render_figure(block)
    elseif block.t == "CodeBlock" then rendered = render_code_block(block)
    elseif block.t == "Table" then rendered = render_table(block, previous and previous.t == "Para")
    elseif block.t == "BulletList" or block.t == "OrderedList" then
      local outer = state.in_list
      state.in_list = true
      for position, item in ipairs(block.content) do block.content[position] = render_blocks(item) end
      state.in_list = outer
      rendered = block
    end
    rendered = rendered or block
    if pandoc.utils.type(rendered) == "Block" then result:insert(rendered) else result:extend(rendered) end
    previous = shape
  end
  return result
end

---------------------------------------------------------------------------------------------------
-- The document
---------------------------------------------------------------------------------------------------

local function collect_labels(blocks)
  local matter, chapter, figure_count = "front", "", 0
  for _, block in ipairs(blocks) do
    if block.t == "Header" then
      local heading = heading_kind(block, matter)
      matter = heading.matter or matter
      if heading.label then labels[heading.label] = true end
      if heading.kind == "chapter" or heading.kind == "opening" then
        chapter = heading.kind == "chapter" and heading.label or ""
        figure_count = 0
      end
    else
      pandoc.Blocks({ block }):walk({ Figure = function(figure)
        local image = first_image(figure)
        figure_count = figure_count + 1
        figure_numbers[image.src:match("([^/]+)%.svg$")] = chapter .. "." .. figure_count
      end })
    end
  end
end

function Pandoc(document)
  local metadata = document.meta
  load_index_terms(metadata["index-terms"] and stringify(metadata["index-terms"]))
  collect_labels(document.blocks)
  local matter, output, pending = "front", pandoc.Blocks({}), pandoc.Blocks({})
  local function flush()
    output:extend(render_blocks(pending))
    pending = pandoc.Blocks({})
  end
  for _, block in ipairs(document.blocks) do
    if block.t == "Header" then
      flush()
      local heading = heading_kind(block, matter)
      if is_latex and heading.matter and heading.matter ~= matter then
        if matter == "front" then output:insert(latex_block("\\mainmatter")) end
        if heading.matter == "back" then output:insert(latex_block("\\bookbackmatter")) end
      end
      matter = heading.matter or matter
      output:extend(render_heading(heading))
    else
      pending:insert(block)
    end
  end
  flush()
  document.blocks = output
  return document
end
