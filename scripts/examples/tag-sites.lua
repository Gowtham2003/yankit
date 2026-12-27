-- Tag copied links by site, so "#github" in the search finds them.
local sites = { ["github.com"] = "github", ["youtube.com"] = "video", ["youtu.be"] = "video" }

yankit.on("capture", function(e)
  if e.kind ~= "url" then return end
  local url = yankit.url.parse(e.text)
  local tag = url and url.host and sites[url.host:gsub("^www%.", "")]
  if tag then e:tag(tag) end
end)
