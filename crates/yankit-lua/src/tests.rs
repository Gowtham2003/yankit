use super::*;

fn quiet(dir: &Path) -> Options {
    Options { dir: dir.to_owned(), data_dir: None, capabilities: BTreeMap::new(), host: Arc::new(|_| {}) }
}

fn engine(scripts: &[(&str, &str)]) -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    for (name, code) in scripts {
        std::fs::write(dir.path().join(name), code).unwrap();
    }
    let e = Engine::new(quiet(dir.path()));
    (dir, e)
}

fn text(kind: Kind, t: &str) -> Entry {
    Entry { kind, text: Some(t.into()), ..Entry::empty() }
}

fn names(list: Vec<ActionInfo>) -> Vec<String> {
    list.into_iter().map(|a| a.name).collect()
}

#[tokio::test]
async fn capture_hooks_change_and_drop() {
    let (_d, e) = engine(&[
        ("a.lua", r#"yankit.on("capture", function(e) if e.text == "secret" then return yankit.DROP end e.text = e.text .. "1" end)"#),
        ("b.lua", r#"yankit.on("capture", function(e) e.text = e.text .. "2" return e end)"#),
        ("c.txt", "not lua"),
    ]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await.0, Verdict::Replace("x12".into()), "in file order");
    assert_eq!(e.capture(text(Kind::Text, "secret")).await.0, Verdict::Drop);
    assert_eq!(e.status().await.len(), 2);
}

#[tokio::test]
async fn actions_match_and_run() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"
        yankit.action { name = "re", match = [[^\d+$]], run = function(e) yankit.set_clipboard(e.text .. "!") end }
        yankit.action { name = "fn", match = function(e) return e.text:find("4") end, run = function() end }
        yankit.action { name = "img", kinds = {"image"}, run = function() error("boom") end }
        "#,
    )]);
    assert_eq!(names(e.actions(text(Kind::Text, "42")).await), ["re", "fn"]);
    assert_eq!(names(e.actions(text(Kind::Text, "x")).await), [""; 0]);
    let image = Entry { kind: Kind::Image, ..Entry::empty() };
    assert_eq!(names(e.actions(image.clone()).await), ["img"]);
    assert_eq!(e.run("lua:a.lua:re", text(Kind::Text, "42")).await, Ok(Some("42!".into())));
    assert_eq!(e.run("lua:a.lua:fn", text(Kind::Text, "42")).await, Ok(None));
    assert!(e.run("lua:a.lua:re", text(Kind::Text, "x")).await.unwrap_err().contains("does not apply"));
    let err = e.run("lua:a.lua:img", image).await.unwrap_err();
    assert!(err.contains("a.lua:4: boom") && !err.contains("traceback"), "{err}");
    assert!(e.run("lua:a.lua:nope", text(Kind::Text, "x")).await.is_err());
}

#[tokio::test]
async fn a_broken_script_does_not_affect_others() {
    let (_d, e) = engine(&[
        ("a.lua", "yankit.on('capture', function() return yankit.DROP end) this is not lua"),
        ("b.lua", "yankit.on('nope', function() end)"),
        ("c.lua", "x = 1 yankit.on('capture', function(e) e.text = 'ok' end)"),
        ("d.lua", "assert(x == nil, 'globals are shared') yankit.action{ name = 'late', run = function() yankit.on('capture', print) end }"),
    ]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await.0, Verdict::Replace("ok".into()));
    let s = e.status().await;
    assert!(s[0].error.as_ref().unwrap().contains("a.lua:1"), "{:?}", s[0]);
    assert!(s[1].error.as_ref().unwrap().contains("unknown event"));
    assert_eq!((s[2].error.as_ref(), s[2].capture_hooks), (None, 1));
    assert_eq!(s[3].error, None);
    assert!(e.run("lua:d.lua:late", text(Kind::Text, "x")).await.unwrap_err().contains("while the script loads"));
}

#[tokio::test]
async fn the_sandbox_has_no_way_out() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"for _, n in ipairs{"io", "os", "debug", "package", "require", "load", "loadfile", "dofile"} do
             assert(_G[n] == nil, n)
           end
           assert(string.dump == nil)"#,
    )]);
    assert_eq!(e.status().await[0].error, None);
}

#[tokio::test]
async fn runaway_code_is_stopped() {
    let (_d, e) = engine(&[
        ("a.lua", "yankit.on('capture', function() while true do end end)"),
        ("b.lua", "yankit.on('capture', function() local t = {} while true do t[#t + 1] = ('x'):rep(1e6) .. #t end end)"),
        ("c.lua", "yankit.on('capture', function() coroutine.wrap(function() while true do end end)() end)"),
        ("d.lua", "while true do end"),
        ("e.lua", "yankit.on('capture', function(e) e.text = 'ok' end)"),
    ]);
    for _ in 0..MAX_STRIKES {
        assert_eq!(e.capture(text(Kind::Text, "x")).await.0, Verdict::Replace("ok".into()));
    }
    let s = e.status().await;
    for s in &s[..3] {
        assert!(s.error.as_ref().unwrap().contains("turned off") && s.capture_hooks == 0, "{s:?}");
    }
    assert!(s[3].error.as_ref().unwrap().contains("out of time"), "{:?}", s[3]);
    let start = Instant::now();
    e.capture(text(Kind::Text, "x")).await;
    assert!(start.elapsed() < Duration::from_millis(50), "disabled hooks cost nothing");
}

#[tokio::test]
async fn a_hung_script_is_replaced() {
    // A pattern that backtracks for ages inside one C call: no Lua hook fires.
    // It ends eventually, so the abandoned thread does too.
    let slow = "local s = ('a'):rep(2500); s:find('.-.-b')";
    let (_d, e) = engine(&[
        ("a.lua", &format!("yankit.on('capture', function() {slow} end)")),
        ("b.lua", "yankit.on('capture', function(e) if e.text == 'token' then return yankit.DROP end end)"),
    ]);
    let start = Instant::now();
    let (x, y) = tokio::join!(e.capture(text(Kind::Text, "token")), e.capture(text(Kind::Text, "x")));
    assert_eq!((x.0, y.0), (Verdict::Drop, Verdict::Keep), "other scripts' hooks still run");
    assert!(start.elapsed() < HANG * 2, "{:?}", start.elapsed());
    let s = e.status().await;
    assert!(s[0].error.as_ref().unwrap().contains("did not stop"), "{:?}", s[0]);
    assert_eq!(s[1].error, None);
}

#[tokio::test]
async fn a_script_recovers_from_running_out_of_memory() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"yankit.on("capture", function(e)
             if e.text == "big" then
               local t = {}
               for i = 1, 100 do t[i] = ("x"):rep(1 << 20) .. i end
             end
             e.text = "ok"
           end)"#,
    )]);
    assert_eq!(e.capture(text(Kind::Text, "big")).await.0, Verdict::Keep);
    assert_eq!(e.capture(text(Kind::Text, "x")).await.0, Verdict::Replace("ok".into()));
    assert_eq!(e.status().await[0].error, None);
}

/// CPU time used so far by threads named `yankit-lua` in this process.
fn lua_cpu_ticks() -> u64 {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("stat")).ok())
        .filter(|s| s.contains("(yankit-lua)"))
        .map(|s| s.rsplit(')').next().unwrap().split_whitespace().nth(11).unwrap().parse::<u64>().unwrap())
        .sum()
}

/// Runs in its own process (see below), where no other test uses the CPU.
#[tokio::test]
#[ignore = "run by code_that_catches_the_timeout_is_put_to_sleep"]
async fn catches_the_timeout() {
    let (_d, e) = engine(&[
        ("a.lua", "yankit.on('capture', function() while true do pcall(function() while true do end end) end end)"),
        ("b.lua", "yankit.on('capture', function(e) e.text = 'ok' end)"),
    ]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await.0, Verdict::Replace("ok".into()));
    assert!(e.status().await[0].error.as_ref().unwrap().contains("did not stop"));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let before = lua_cpu_ticks();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let used = lua_cpu_ticks() - before;
    assert!(used <= 5, "the abandoned thread still used {used} ticks of about 50");
}

#[test]
fn code_that_catches_the_timeout_is_put_to_sleep() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "tests::catches_the_timeout"])
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && log.contains("1 passed"), "{log}");
}

#[tokio::test]
async fn json_round_trip() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"local v = yankit.json.decode('{"a":[1,2],"b":null}')
           assert(v.a[2] == 2 and v.b == yankit.json.null)
           assert(yankit.json.encode({1, "x"}) == '[1,"x"]')
           assert(not pcall(yankit.json.decode, "{"))
           local t = {} t.t = t
           assert(not pcall(yankit.json.encode, t))"#,
    )]);
    assert_eq!(e.status().await[0].error, None);
}

#[tokio::test]
async fn examples_work() {
    let data = tempfile::tempdir().unwrap();
    let e = Engine::new(Options { data_dir: Some(data.path().to_owned()), ..quiet(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/examples"))) });
    let s = e.status().await;
    assert!(s.len() >= 4 && s.iter().all(|s| s.error.is_none()), "{s:?}");
    assert_eq!(
        e.capture(text(Kind::Url, "https://a.org/?utm_source=x&b=1")).await.0,
        Verdict::Replace("https://a.org/?b=1".into())
    );
    assert_eq!(e.capture(text(Kind::Text, " ghp_abcDEF123\n")).await.0, Verdict::Drop);
    assert_eq!(e.capture(text(Kind::Text, "about ghp_ tokens")).await.0, Verdict::Keep);
    assert_eq!(e.capture(Entry { kind: Kind::Image, ..Entry::empty() }).await.0, Verdict::Keep);
    let json = text(Kind::Code, r#"{"b":1,"a":2}"#);
    assert_eq!(names(e.actions(json.clone()).await), ["Pretty-print JSON", "Add to notes"]);
    assert_eq!(e.run("lua:json.lua:Pretty-print JSON", json).await, Ok(Some("{\n  \"b\": 1,\n  \"a\": 2\n}".into())));
    assert_eq!(e.capture(text(Kind::Url, "https://www.github.com/a/b")).await.1, ["github"]);
    let url = text(Kind::Url, "https://kde.org/x");
    assert_eq!(
        e.run("lua:markdown-link.lua:Markdown link", url).await,
        Ok(Some("[kde.org](https://kde.org/x)".into()))
    );
}

type Asked = Arc<Mutex<Vec<Request>>>;

/// An engine that records what scripts ask for, with data kept in `data`.
fn recording(dir: &Path, data: &Path, capabilities: &[Capability]) -> (Asked, Engine) {
    let asked = Asked::default();
    let log = Arc::clone(&asked);
    let e = Engine::new(Options {
        dir: dir.to_owned(),
        data_dir: Some(data.to_owned()),
        capabilities: BTreeMap::from([("a.lua".to_owned(), capabilities.to_vec())]),
        host: Arc::new(move |r| {
            if !matches!(r, Request::StatusChanged) {
                log.lock().unwrap().push(r);
            }
        }),
    });
    (asked, e)
}

fn script(code: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.lua"), code).unwrap();
    dir
}

/// Texts copied so far, taken out of `asked`.
fn copies(asked: &Asked) -> Vec<String> {
    let copied = |r| if let Request::Copy(c) = r { Some(String::from_utf8(c.0[0].1.clone()).unwrap()) } else { None };
    std::mem::take(&mut *asked.lock().unwrap()).into_iter().filter_map(copied).collect()
}

#[tokio::test]
async fn capabilities_are_needed() {
    let dir = script(
        r#"
        yankit.action { name = "spawn", run = function() yankit.spawn({"true"}) end }
        yankit.action { name = "http", run = function() yankit.http.get("https://kde.org", function() end) end }
        "#,
    );
    let data = tempfile::tempdir().unwrap();
    for (allowed, spawn, http) in
        [(&[][..], false, false), (&[Capability::Exec], true, false), (&[Capability::Net], false, true)]
    {
        let (asked, e) = recording(dir.path(), data.path(), allowed);
        for (name, ok) in [("spawn", spawn), ("http", http)] {
            let r = e.run(&format!("lua:a.lua:{name}"), text(Kind::Text, "x")).await;
            assert_eq!(r.is_ok(), ok, "{name} with {allowed:?}: {r:?}");
            if let Err(e) = r {
                assert!(e.contains("[scripts.\"a.lua\"]"), "says how to allow it: {e}");
            }
        }
        assert_eq!(asked.lock().unwrap().len(), allowed.len(), "nothing is asked for without permission");
    }
}

#[tokio::test]
async fn callbacks_get_answers() {
    let dir = script(
        r#"
        yankit.action { name = "go", run = function(e)
          yankit.spawn({"cat", "-n", input = e.text}, function(r, err)
            yankit.set_clipboard(err and "error: " .. err or r.code .. " " .. tostring(r.ok) .. " " .. r.stdout)
          end)
        end }
        yankit.action { name = "bad", run = function() yankit.spawn({}) end }
        "#,
    );
    let data = tempfile::tempdir().unwrap();
    let (asked, e) = recording(dir.path(), data.path(), &[Capability::Exec]);
    let go = || e.run("lua:a.lua:go", text(Kind::Text, "in"));
    assert!(e.run("lua:a.lua:bad", text(Kind::Text, "x")).await.is_err());

    assert_eq!(go().await, Ok(None));
    let Some(Request::Spawn { argv, input, reply: Some(reply) }) = asked.lock().unwrap().pop() else { panic!() };
    assert_eq!((argv, input.as_deref()), (vec!["cat".to_owned(), "-n".into()], Some(&b"in"[..])));
    reply.send(Ok(Response::Exit { code: Some(0), stdout: "out".into(), stderr: String::new() }));
    e.status().await; // the callback ran before this answer
    assert_eq!(copies(&asked), ["0 true out"]);

    // A dropped request still answers, so scripts never wait forever.
    go().await.unwrap();
    drop(asked.lock().unwrap().pop());
    e.status().await;
    assert_eq!(copies(&asked), ["error: cancelled"]);

    // Unanswered requests are limited.
    for _ in 0..16 {
        go().await.unwrap();
    }
    assert!(go().await.unwrap_err().contains("still waiting"));
}

#[tokio::test]
async fn events_and_timers() {
    let dir = script(
        r#"
        yankit.on("startup", function() yankit.set_clipboard("started") end)
        yankit.on("activate", function(e) yankit.set_clipboard("used " .. e.text) end)
        yankit.on("capture", function() yankit.set_clipboard("not allowed here") end)
        yankit.every(1, function() yankit.set_clipboard("tick") end)
        yankit.every(1, function() error("broken timer") end)
        "#,
    );
    let data = tempfile::tempdir().unwrap();
    let (asked, e) = recording(dir.path(), data.path(), &[]);
    e.activated(text(Kind::Text, "it"));
    assert_eq!(e.capture(text(Kind::Text, "x")).await.0, Verdict::Keep);
    assert_eq!(e.status().await[0].timers, 2);
    assert_eq!(copies(&asked), ["started", "used it"]);
    tokio::time::sleep(Duration::from_millis(3600)).await;
    let s = e.status().await;
    assert_eq!(s[0].timers, 1, "the broken one is turned off");
    assert!(s[0].error.as_ref().unwrap().contains("broken timer"));
    let told = asked.lock().unwrap().iter().filter(|r| matches!(r, Request::Notify { .. })).count();
    assert_eq!(told, 1, "the user is told once");
    assert_eq!(copies(&asked), ["tick"; 3]);
}

#[tokio::test]
async fn status_changes_are_announced_once() {
    let dir = script("yankit.on('capture', function(e) if e.text == 'bad' then error('x') end end)");
    let changes = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let n = Arc::clone(&changes);
    let e = Engine::new(Options {
        host: Arc::new(move |r| {
            if matches!(r, Request::StatusChanged) {
                n.fetch_add(1, Ordering::Relaxed);
            }
        }),
        ..quiet(dir.path())
    });
    for (t, want) in [("ok", 1), ("bad", 1), ("bad", 1), ("bad", 2), ("bad", 2)] {
        e.capture(text(Kind::Text, t)).await;
        assert_eq!(changes.load(Ordering::Relaxed), want);
    }
}

#[tokio::test]
async fn notifications_are_limited() {
    let dir = script("yankit.on('startup', function() for i = 1, 50 do yankit.notify('n' .. i) end end)");
    let data = tempfile::tempdir().unwrap();
    let (asked, e) = recording(dir.path(), data.path(), &[]);
    e.status().await;
    assert_eq!(asked.lock().unwrap().len(), 10);
}

#[tokio::test]
async fn stored_values_survive() {
    let dir = script(
        r#"
        yankit.action { name = "add", run = function(e)
          local list = yankit.store.get("list") or {}
          list[#list + 1] = e.text
          yankit.store.set("list", list)
          yankit.set_clipboard(table.concat(list, ","))
        end }
        yankit.action { name = "clear", run = function() yankit.store.set("list", nil) end }
        yankit.action { name = "big", run = function() yankit.store.set("big", ("x"):rep(2 << 20)) end }
        "#,
    );
    let data = tempfile::tempdir().unwrap();
    for want in ["a", "a,a"] {
        let (_, e) = recording(dir.path(), data.path(), &[]);
        assert_eq!(e.run("lua:a.lua:add", text(Kind::Text, "a")).await, Ok(Some(want.into())));
    }
    let (_, e) = recording(dir.path(), data.path(), &[]);
    assert!(e.run("lua:a.lua:big", text(Kind::Text, "a")).await.unwrap_err().contains("more than"));
    e.run("lua:a.lua:clear", text(Kind::Text, "a")).await.unwrap();
    assert_eq!(e.run("lua:a.lua:add", text(Kind::Text, "b")).await, Ok(Some("b".into())));

    // A damaged file is reported, not replaced.
    std::fs::write(data.path().join("a.lua.json"), "{oops").unwrap();
    let (_, e) = recording(dir.path(), data.path(), &[]);
    assert!(e.run("lua:a.lua:add", text(Kind::Text, "a")).await.is_err());
    assert_eq!(std::fs::read_to_string(data.path().join("a.lua.json")).unwrap(), "{oops");
}

#[tokio::test]
async fn page_title_example() {
    let dir = script(include_str!("../../../scripts/examples/page-title.lua"));
    let data = tempfile::tempdir().unwrap();
    let (asked, e) = recording(dir.path(), data.path(), &[Capability::Net]);
    e.run("lua:a.lua:Markdown link with title", text(Kind::Url, "https://kde.org")).await.unwrap();
    let Some(Request::Http { url, reply, .. }) = asked.lock().unwrap().pop() else { panic!() };
    assert_eq!(url, "https://kde.org");
    reply.send(Ok(Response::Http { status: 200, body: "<title>\n KDE &amp; you </title>".into() }));
    e.status().await;
    assert_eq!(copies(&asked), ["[KDE & you](https://kde.org)"]);
}

#[tokio::test]
async fn tags_from_hooks_and_actions() {
    let dir = script(
        r##"
        yankit.on("capture", function(e) e:tag("#Work Stuff") e:tag("work stuff") e:tag("b") end)
        yankit.on("capture", function(e) if e.text == "bad" then e:tag("lost") e:tag("  ") end end)
        yankit.on("activate", function(e) e:tag("used") end)
        yankit.action { name = "tag", run = function(e) e:tag("old") e:tag("new") end }
        "##,
    );
    let data = tempfile::tempdir().unwrap();
    let (asked, e) = recording(dir.path(), data.path(), &[]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await, (Verdict::Keep, vec!["work-stuff".into(), "b".into()]));
    // A failing hook changes nothing.
    assert_eq!(e.capture(text(Kind::Text, "bad")).await.1, ["work-stuff", "b"]);
    assert!(asked.lock().unwrap().is_empty(), "new entries have no id to tag");
    let stored = Entry { id: Some(7), tags: vec!["old".into()], ..text(Kind::Text, "x") };
    e.run("lua:a.lua:tag", stored.clone()).await.unwrap();
    e.activated(stored);
    e.status().await;
    let tagged: Vec<_> = std::mem::take(&mut *asked.lock().unwrap())
        .into_iter()
        .map(|r| if let Request::Tag { id, tag } = r { (id, tag) } else { panic!() })
        .collect();
    assert_eq!(tagged, [(7, "new".to_owned()), (7, "used".to_owned())]);
}

/// An entry with this data, by MIME type.
fn with_data(kind: Kind, t: Option<&str>, reps: &[(&str, &[u8])]) -> Entry {
    let mimes: Vec<String> = reps.iter().map(|(m, _)| m.to_string()).collect();
    let data: BTreeMap<String, Vec<u8>> = reps.iter().map(|(m, d)| (m.to_string(), d.to_vec())).collect();
    let known = mimes.clone();
    let data = Data::new(move |m| Ok(find_mime(&known, m).map(|m| data[m].clone())));
    Entry { kind, text: t.map(str::to_owned), mimes, data, ..Entry::empty() }
}

#[tokio::test]
async fn formats_are_read_and_written() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"
        yankit.on("capture", function(e) if e:get("text/html") then e:tag("html") end end)
        yankit.action { name = "copy", run = function(e)
          assert(e:get("text/rtf") == nil and e:get("TEXT/HTML") and e:get("image/*") == "\0\xff" and e:looks_like("json") == false)
          yankit.set_clipboard { ["text/html"] = "<b>x</b>", ["text/plain"] = "x", ["image/png"] = e:get("image/png") }
        end }
        yankit.action { name = "bad", run = function(e) yankit.set_clipboard { html = "x" } end }
        yankit.action { name = "empty", run = function(e) yankit.set_clipboard {} end }
        "#,
    )]);
    let entry = with_data(Kind::Text, Some("x"), &[("text/html;charset=utf-8", b"<i>x</i>"), ("image/png", b"\0\xff")]);
    assert_eq!(e.capture(entry.clone()).await.1, ["html"]);
    let want = Clip(vec![
        ("text/plain;charset=utf-8".into(), b"x".to_vec()),
        ("image/png".into(), b"\0\xff".to_vec()),
        ("text/html".into(), b"<b>x</b>".to_vec()),
    ]);
    assert_eq!(e.run("lua:a.lua:copy", entry.clone()).await, Ok(Some(want)));
    assert!(e.run("lua:a.lua:bad", entry.clone()).await.unwrap_err().contains("not a MIME type"));
    assert!(e.run("lua:a.lua:empty", entry).await.is_err());
}

#[tokio::test]
async fn files_stay_in_their_folder() {
    let dir = script(
        r#"
        yankit.action { name = "go", run = function()
          assert(yankit.fs.read("a") == nil and #yankit.fs.list() == 1) -- "link"
          yankit.fs.write("a", "1\0") yankit.fs.append("a", "2") yankit.fs.write("b", "")
          assert(yankit.fs.read("a") == "1\0002")
          assert(table.concat(yankit.fs.list(), ",") == "a,b,link" and yankit.fs.remove("b") and not yankit.fs.remove("b"))
          for _, name in ipairs { "", ".", "..", "../x", "/etc/passwd", "x/y", ".hidden", "nul\0" } do
            for _, f in pairs(yankit.fs) do
              if f ~= yankit.fs.list then assert(not pcall(f, name, "x"), name) end
            end
          end
          assert(not pcall(yankit.fs.read, "link") and not pcall(yankit.fs.append, "link", "x") and not pcall(yankit.fs.write, "link", "x"))
          local big = ("x"):rep(20 << 20)
          yankit.fs.write("big", big) yankit.fs.write("big", big) yankit.fs.append("big", big) yankit.fs.append("big", big)
          assert(not pcall(yankit.fs.append, "big", big))
          yankit.set_clipboard(yankit.fs.path("a"))
        end }
        "#,
    );
    let data = tempfile::tempdir().unwrap();
    let folder = data.path().join("a.lua.files");
    let (_, e) = recording(dir.path(), data.path(), &[Capability::Exec, Capability::Net]);
    assert!(e.run("lua:a.lua:go", text(Kind::Text, "x")).await.unwrap_err().contains("not allowed"));
    assert!(!folder.exists());

    let secret = data.path().join("secret");
    std::fs::write(&secret, "s").unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::os::unix::fs::symlink(&secret, folder.join("link")).unwrap();
    let (_, e) = recording(dir.path(), data.path(), &[Capability::Fs]);
    let want = folder.join("a").to_string_lossy().into_owned();
    let r = e.run("lua:a.lua:go", text(Kind::Text, "x")).await;
    assert_eq!(r, Ok(Some(want.as_str().into())));
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "s");
}

#[tokio::test]
async fn markdown_example() {
    let dir = script(include_str!("../../../scripts/examples/copy-as-markdown.lua"));
    let data = tempfile::tempdir().unwrap();
    let (_, e) = recording(dir.path(), data.path(), &[]);
    let id = "lua:a.lua:Copy as Markdown";
    let convert = async |html: &str| {
        let r = e.run(id, with_data(Kind::Text, Some("x"), &[("text/html", html.as_bytes())])).await;
        String::from_utf8(r.unwrap().unwrap().0.remove(0).1).unwrap()
    };
    assert!(e.actions(text(Kind::Text, "x")).await.is_empty(), "only offered if there is HTML");
    let html = r##"<html><head><style>p > a { color: red }</style></head><body><!--StartFragment-->
        <h2>Title</h2><p>Some <b>bold </b>and <em>nice</em>
        text &amp; a <a href="https://kde.org/?a=1&amp;b=2" title="a > b">link</a>, 2*3 <a href="#x">here</a>&#8230;</p>
        <ul><li>one</li><li><p>two</p><ol start="3"><li>x</li><li>y <code>a*b</code></li></ol></li><li>three</li></ul>
        <blockquote><p>q1</p><p>q2</p></blockquote>
        <pre><code>if a &lt; b:<br>  go()
</code></pre>
        <table><tbody><tr><th>A</th><th>B</th></tr><tr><td>1|2</td><td><b>x</b><br>y</td></tr><tr><td>z</td></tr></tbody></table>
        <p>line<br>break <img src="https://a.b/c.png" alt="pic"></p><!--EndFragment--></body></html>"##;
    let want = r##"## Title

Some **bold** and *nice* text & a [link](https://kde.org/?a=1&b=2), 2\*3 here…

- one
- two
  3. x
  4. y `a*b`
- three

> q1
>
> q2

```
if a < b:
  go()
```

| A | B |
| --- | --- |
| 1\|2 | **x** y |
| z |  |

line
break ![pic](https://a.b/c.png)"##;
    let got = convert(html).await;
    assert_eq!(got, want, "got:\n{got}");
    // Google Docs, and text without any structure.
    assert_eq!(convert("<b style=\"font-weight:normal;\"><p><span>a</span></p><p>b</p></b>").await, "a\n\nb");
    assert_eq!(convert("just <span>te</span>xt").await, "just text");
    let nested = "<ol><li>run<pre>a\n\nb</pre>then</li></ol><blockquote><pre>c\nd</pre></blockquote>";
    assert_eq!(convert(nested).await, "1. run\n\n   ```\n   a\n\n   b\n   ```\n\n   then\n\n> ```\n> c\n> d\n> ```");
    // Broken HTML ends too.
    assert_eq!(convert("<b>a <a href='https://x.y'>b</td></ul> <i").await, "a b");
    let long = convert(&"<p>Some <b>bold</b> text with a <a href=\"https://kde.org\">link</a>.</p>".repeat(1500)).await;
    assert_eq!(long.lines().count(), 2999);
}
