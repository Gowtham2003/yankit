-- Timers and saved data: every hour, say how much you copied.
qlip.on("capture", function()
  qlip.store.set("copies", (qlip.store.get("copies") or 0) + 1)
end)

qlip.every(3600, function()
  local n = qlip.store.get("copies") or 0
  if n > 0 then
    qlip.notify("Time for a break?", "You copied " .. n .. " things in the last hour.")
    qlip.store.set("copies", 0)
  end
end)
