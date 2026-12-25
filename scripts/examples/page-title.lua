-- Copy a link as [page title](link). Fetching the page needs permission in config.toml:
--
--   [scripts."page-title.lua"]
--   capabilities = ["net"]
local function clean(title)
  title = title:gsub("%s+", " "):match("^%s*(.-)%s*$")
  return (title:gsub("&quot;", '"'):gsub("&#39;", "'"):gsub("&lt;", "<"):gsub("&gt;", ">"):gsub("&amp;", "&"))
end

qlip.action {
  name  = "Markdown link with title",
  match = [[^https?://\S+$]],
  run   = function(e)
    -- The answer comes later; the popup does not wait for it.
    qlip.http.get(e.text, function(page, err)
      if not page or not page.ok then
        qlip.notify("Cannot fetch the page", err or ("HTTP " .. page.status))
        return
      end
      local title = page.body:match("<[Tt][Ii][Tt][Ll][Ee][^>]*>(.-)</")
      if not title then
        qlip.notify("The page has no title", e.text)
        return
      end
      qlip.set_clipboard("[" .. clean(title) .. "](" .. e.text .. ")")
      qlip.notify("Copied", clean(title))
    end)
  end,
}
