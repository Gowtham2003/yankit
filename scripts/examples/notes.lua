-- Collect copies in a file: ~/.local/share/yankit/scripts/notes.lua.files/notes.md
-- Needs permission to keep files (Settings → Scripts, or in config.toml):
--
--   [scripts."notes.lua"]
--   capabilities = ["fs"]
yankit.action {
  name = "Add to notes",
  run  = function(e)
    local source = e.source_url and "\n\n— " .. e.source_url or ""
    yankit.fs.append("notes.md", e.text .. source .. "\n\n---\n\n")
    yankit.notify("Added to your notes", yankit.fs.path("notes.md"))
  end,
}
