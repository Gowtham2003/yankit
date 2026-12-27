-- Turn a copied link into a Markdown link named after its site.
yankit.action {
  name  = "Markdown link",
  match = [[^https?://\S+$]],   -- a regex works too
  run   = function(e)
    local url = yankit.url.parse(e.text)
    yankit.set_clipboard("[" .. url.host .. "](" .. e.text .. ")")
  end,
}
