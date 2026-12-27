-- Timers and saved data: every hour, say how much you copied.
yankit.on("capture", function()
  yankit.store.set("copies", (yankit.store.get("copies") or 0) + 1)
end)

yankit.every(3600, function()
  local n = yankit.store.get("copies") or 0
  if n > 0 then
    yankit.notify("Time for a break?", "You copied " .. n .. " things in the last hour.")
    yankit.store.set("copies", 0)
  end
end)
