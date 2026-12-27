-- Copy a link as [page title](link). Fetching the page needs permission in config.toml:
--
--   [scripts."page-title.lua"]
--   capabilities = ["net"]
local function clean(title)
  title = title:gsub("%s+", " "):match("^%s*(.-)%s*$")
  return (title:gsub("&quot;", '"'):gsub("&#39;", "'"):gsub("&lt;", "<"):gsub("&gt;", ">"):gsub("&amp;", "&"))
end

yankit.action {
  name  = "Markdown link with title",
  match = [[^https?://\S+$]],
  run   = function(e)
    -- The answer comes later; the popup does not wait for it.
    yankit.http.get(e.text, function(page, err)
      if not page or not page.ok then
        yankit.notify("Cannot fetch the page", err or ("HTTP " .. page.status))
        return
      end
      local title = page.body:match("<[Tt][Ii][Tt][Ll][Ee][^>]*>(.-)</")
      if not title then
        yankit.notify("The page has no title", e.text)
        return
      end
      yankit.set_clipboard("[" .. clean(title) .. "](" .. e.text .. ")")
      yankit.notify("Copied", clean(title))
    end)
  end,
}
