-- Actions for JSON (Ctrl+O in the popup or the manager).
yankit.action {
  name  = "Pretty-print JSON",
  match = function(e) return e:looks_like("json") end,
  run   = function(e) yankit.set_clipboard(yankit.json.pretty(e.text)) end,
}
