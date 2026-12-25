-- Save links without tracking parameters (utm_*, fbclid, gclid, …).
--
-- This changes what qlip saves. The clipboard itself keeps the original until
-- you copy the clean link from the history.
qlip.on("capture", function(e)
  if e.kind == "url" then
    e.text = qlip.url.strip_tracking(e.text)
  end
end)
