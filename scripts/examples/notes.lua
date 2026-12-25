-- Collect copies in a file: ~/.local/share/qlip/scripts/notes.lua.files/notes.md
-- Needs permission to keep files (Settings → Scripts, or in config.toml):
--
--   [scripts."notes.lua"]
--   capabilities = ["fs"]
qlip.action {
  name = "Add to notes",
  run  = function(e)
    local source = e.source_url and "\n\n— " .. e.source_url or ""
    qlip.fs.append("notes.md", e.text .. source .. "\n\n---\n\n")
    qlip.notify("Added to your notes", qlip.fs.path("notes.md"))
  end,
}
