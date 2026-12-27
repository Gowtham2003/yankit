-- Play YouTube links in mpv. Running programs needs permission in config.toml:
--
--   [scripts."open-in-mpv.lua"]
--   capabilities = ["exec"]
yankit.action {
  name  = "Open in mpv",
  match = [[^https?://(www\.)?(youtube\.com|youtu\.be)/]],
  run   = function(e) yankit.spawn({"mpv", "--", e.text}) end,
}
