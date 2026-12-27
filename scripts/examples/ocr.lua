-- Copy the text in an image, such as a screenshot. Needs tesseract, and
-- permission to run it (Settings → Scripts, or in config.toml):
--
--   [scripts."ocr.lua"]
--   capabilities = ["exec"]
yankit.action {
  name  = "Copy text from image",
  kinds = {"image"},
  run   = function(e)
    yankit.spawn({"tesseract", "-", "-", input = e:get("image/*")}, function(r, err)
      local text = r and r.ok and r.stdout:match("^%s*(.-)%s*$") or ""
      if text ~= "" then
        yankit.set_clipboard(text)
        yankit.notify("Copied the text", text)
      elseif r and r.ok then
        yankit.notify("No text found in the image")
      else
        yankit.notify("Cannot read the image", err or r.stderr)
      end
    end)
  end,
}
