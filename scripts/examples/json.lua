-- Actions for JSON (Ctrl+O in the popup or the manager).
qlip.action {
  name  = "Pretty-print JSON",
  match = function(e) return e:looks_like("json") end,
  run   = function(e) qlip.set_clipboard(qlip.json.pretty(e.text)) end,
}
