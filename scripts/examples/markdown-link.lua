-- Turn a copied link into a Markdown link named after its site.
qlip.action {
  name  = "Markdown link",
  match = [[^https?://\S+$]],   -- a regex works too
  run   = function(e)
    local url = qlip.url.parse(e.text)
    qlip.set_clipboard("[" .. url.host .. "](" .. e.text .. ")")
  end,
}
