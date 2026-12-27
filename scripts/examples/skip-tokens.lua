-- Never save things that look like access tokens or private keys.
local patterns = {
  "^gh[pousr]_%w+$",          -- GitHub
  "^github_pat_[%w_]+$",
  "^glpat%-[%w_%-]+$",        -- GitLab
  "^xox[abprs]%-[%w%-]+$",    -- Slack
  "^AKIA%w+$",                -- AWS access key ID
  "^%-%-%-%-%-BEGIN [%u ]*PRIVATE KEY%-%-%-%-%-",
}

yankit.on("capture", function(e)
  if not e.text then return end
  local text = e.text:match("^%s*(.-)%s*$")
  for _, p in ipairs(patterns) do
    if text:find(p) then
      yankit.log.info("not saving something that looks like a secret")
      return yankit.DROP
    end
  end
end)
