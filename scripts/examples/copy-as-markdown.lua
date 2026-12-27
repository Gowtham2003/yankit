-- Turn text copied from a web page or document into Markdown, with its links,
-- headings, lists, tables and code.

local entities = { amp = "&", lt = "<", gt = ">", quot = '"', apos = "'", nbsp = " ", ndash = "–", mdash = "—",
  hellip = "…", lsquo = "‘", rsquo = "’", ldquo = "“", rdquo = "”", bull = "•", middot = "·", copy = "©" }
local function decode(s)
  s = s:gsub("&(#?)([%w]+);", function(num, name)
    if num == "" then return entities[name] end
    local n = name:match("^[xX]") and tonumber(name:sub(2), 16) or tonumber(name)
    n = n and math.tointeger(n)
    if n and n > 0 and n <= 0x10FFFF then return n == 160 and " " or utf8.char(n) end
  end)
  return (s:gsub("\u{a0}", " "))
end

local function attribute(tag, name)
  local v = tag:match("%s" .. name .. '%s*=%s*"([^"]*)"') or tag:match("%s" .. name .. "%s*=%s*'([^']*)'")
  return v and decode(v)
end

-- Lines wanted before and after these elements.
local blocks = { p = 2, h1 = 2, h2 = 2, h3 = 2, h4 = 2, h5 = 2, h6 = 2, blockquote = 2, pre = 2, table = 2, figure = 2,
  dl = 2, div = 1, section = 1, article = 1, header = 1, footer = 1, main = 1, dt = 1, dd = 1, figcaption = 1, tr = 1 }
local skipped = { head = true, style = true, script = true, title = true, template = true }
local wrap = { b = "**", strong = "**", i = "*", em = "*", s = "~~", del = "~~", code = "`" }

local function markdown(html)
  html = html:gsub("<!%-%-.-%-%->", "")
  local out = {}          -- the innermost buffer; links, bold text and table cells get their own
  local open = {}         -- those, outermost first: {tag, buffer around it, ...}
  local lists = {}        -- open lists: {ordered, count, width}
  local tables = {}
  local pending, started, space = 0, false, true
  local marker, quote, pre = nil, 0, nil
  local quoted = 0        -- `quote` at the last text

  local function lines(n) pending = math.max(pending, n) end
  -- What every line starts with inside quotes and lists.
  local function margin(first)
    local indent = 0
    for i, l in ipairs(lists) do
      if i < #lists or not first then indent = indent + l.width end
    end
    return ("> "):rep(quote) .. (" "):rep(indent)
  end
  local function add(s)
    if pending > 0 or not started then
      if started then
        out[#out + 1] = ("\n" .. (">"):rep(math.min(quote, quoted))):rep(pending - 1) .. "\n"
      end
      out[#out + 1] = margin(marker and marker:sub(1, 1) ~= "#")
      pending, started, quoted = 0, true, quote
    end
    if marker then out[#out + 1], marker = marker, nil end
    out[#out + 1] = s
    space = s:find("%s$") ~= nil
  end
  local function text(s)
    s = decode(s)
    if pre then
      pre[#pre + 1] = s
      return
    end
    s = s:gsub("%s+", " ")
    if space or pending > 0 or not started then s = s:gsub("^ ", "") end
    if s == "" then return end
    if not (open[#open] and open[#open].tag == "code") then s = s:gsub("[\\*`%[%]<]", "\\%0") end
    add(s)
  end
  local function push(tag, extra)
    open[#open + 1] = { tag = tag, around = out, extra = extra, space = space }
    out = {}
  end
  -- Close `tag`; returns its content without outer spaces, and those spaces.
  local function pop(tag)
    if not open[#open] or open[#open].tag ~= tag then return end
    local o, s = table.remove(open), table.concat(out)
    out = o.around
    local before, body, after = s:match("^(%s*)(.-)(%s*)$")
    return body, before, after, o
  end

  local function start(tag, all)
    if blocks[tag] then lines(marker and 1 or blocks[tag]) end
    if tag == "br" then
      lines(1)
    elseif tag == "hr" then
      lines(2) add("---") lines(2)
    elseif tag:match("^h[1-6]$") then
      marker = ("#"):rep(tonumber(tag:sub(2))) .. " "
    elseif tag == "blockquote" then
      quote = quote + 1
    elseif tag == "ul" or tag == "ol" then
      lines(#lists > 0 and 1 or 2)
      lists[#lists + 1] = { ordered = tag == "ol", count = (tonumber(attribute(all, "start")) or 1) - 1, width = 2 }
    elseif tag == "li" then
      lines(1)
      local l = lists[#lists]
      if l then
        l.count = l.count + 1
        marker = l.ordered and ("%d. "):format(l.count) or "- "
        l.width = #marker
      end
    elseif tag == "pre" then
      pre = {}
    elseif tag == "img" then
      local src = attribute(all, "src")
      if src and not src:match("^data:") then add("![" .. (attribute(all, "alt") or "") .. "](" .. src .. ")") end
    elseif tag == "a" then
      local href = attribute(all, "href")
      push(tag, href and href:match("^%a[%w+.-]*:") and not href:match("^javascript:") and href)
    elseif wrap[tag] then
      -- Google Docs wraps everything in <b style="font-weight:normal">.
      push(tag, not (attribute(all, "style") or ""):match("font%-weight:%s*normal") and wrap[tag])
    elseif tag == "table" then
      tables[#tables + 1] = {}
    elseif tag == "tr" and tables[#tables] then
      table.insert(tables[#tables], {})
    elseif (tag == "td" or tag == "th") and tables[#tables] then
      push("cell", { pending, started, lists, quote })
      pending, started, lists, quote = 0, false, {}, 0
    end
  end

  local function finish(tag)
    if tag == "a" or wrap[tag] then
      local body, before, after, o = pop(tag)
      if not body then return end
      local mark = o.extra
      if mark and body ~= "" and not body:find("\n") then
        body = tag == "a" and "[" .. body .. "](" .. mark .. ")" or mark .. body .. mark
      end
      out[#out + 1] = before .. body .. after
    elseif tag == "blockquote" then
      quote = math.max(0, quote - 1)
    elseif tag == "ul" or tag == "ol" then
      table.remove(lists)
      marker = nil
      lines(#lists > 0 and 1 or 2)
    elseif tag == "li" then
      marker = nil
      lines(1)
    elseif tag == "pre" and pre then
      local code = table.concat(pre):gsub("^\n", ""):gsub("%s+$", "")
      pre = nil
      add((("```\n" .. code .. "\n```"):gsub("\n", "\n" .. margin())))
    elseif tag == "td" or tag == "th" then
      local body, _, _, o = pop("cell")
      if not body then return end
      pending, started, lists, quote = table.unpack(o.extra)
      marker = nil
      local rows = tables[#tables]
      if #rows == 0 then rows[1] = {} end
      table.insert(rows[#rows], (body:gsub("%s*\n%s*", " "):gsub("|", "\\|")))
    elseif tag == "table" and tables[#tables] then
      local rows, columns = table.remove(tables), 0
      for _, r in ipairs(rows) do columns = math.max(columns, #r) end
      local first = true
      for _, r in ipairs(rows) do
        if #r > 0 then
          for i = #r + 1, columns do r[i] = "" end
          lines(first and 2 or 1)
          add("| " .. table.concat(r, " | ") .. " |")
          if first then lines(1) add("|" .. (" --- |"):rep(columns)) end
          first = false
        end
      end
    end
    if tag:match("^h[1-6]$") then marker = nil end
    if blocks[tag] then lines(tag == "p" and #lists > 0 and 1 or blocks[tag]) end
  end

  local pos, skip = 1, nil
  while true do
    local a = html:find("<", pos, true)
    if not skip then text(html:sub(pos, (a or #html + 1) - 1)) end
    if not a then break end
    -- The tag ends at a ">" outside quotes.
    local b = a
    repeat
      b = html:find(">", b + 1, true)
    until not b or select(2, html:sub(a, b):gsub('"', "")) % 2 == 0
    if not b then break end
    local all = html:sub(a + 1, b - 1)
    local slash, tag = all:match("^(/?)(%a[%w]*)")
    pos = b + 1
    if tag then
      tag = tag:lower()
      if skip then
        if slash == "/" and tag == skip then skip = nil end
      elseif skipped[tag] then
        if slash == "" then skip = tag end
      elseif pre and tag ~= "pre" then
        if tag == "br" then pre[#pre + 1] = "\n" end
      elseif slash == "/" then
        finish(tag)
      else
        start(tag, all)
      end
    end
  end
  while #open > 0 do -- unclosed elements
    local rest = table.concat(out)
    out = table.remove(open).around
    out[#out + 1] = rest
  end
  return (table.concat(out):gsub("[ \t]+\n", "\n"):gsub("%s+$", ""))
end

yankit.action {
  name  = "Copy as Markdown",
  match = function(e) return e:get("text/html") end,
  run   = function(e) yankit.set_clipboard(markdown(e:get("text/html"))) end,
}
