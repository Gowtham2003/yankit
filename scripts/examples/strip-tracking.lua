-- Save links without tracking parameters (utm_*, fbclid, gclid, …).
--
-- This changes what yankit saves. The clipboard itself keeps the original until
-- you copy the clean link from the history.
yankit.on("capture", function(e)
  if e.kind == "url" then
    e.text = yankit.url.strip_tracking(e.text)
  end
end)
