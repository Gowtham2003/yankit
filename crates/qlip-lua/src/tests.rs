use super::*;

fn engine(scripts: &[(&str, &str)]) -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    for (name, code) in scripts {
        std::fs::write(dir.path().join(name), code).unwrap();
    }
    let e = Engine::new(dir.path());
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
        ("a.lua", r#"qlip.on("capture", function(e) if e.text == "secret" then return qlip.DROP end e.text = e.text .. "1" end)"#),
        ("b.lua", r#"qlip.on("capture", function(e) e.text = e.text .. "2" return e end)"#),
        ("c.txt", "not lua"),
    ]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await, Verdict::Replace("x12".into()), "in file order");
    assert_eq!(e.capture(text(Kind::Text, "secret")).await, Verdict::Drop);
    assert_eq!(e.status().await.len(), 2);
}

#[tokio::test]
async fn actions_match_and_run() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"
        qlip.action { name = "re", match = [[^\d+$]], run = function(e) qlip.set_clipboard(e.text .. "!") end }
        qlip.action { name = "fn", match = function(e) return e.text:find("4") end, run = function() end }
        qlip.action { name = "img", kinds = {"image"}, run = function() error("boom") end }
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
        ("a.lua", "qlip.on('capture', function() return qlip.DROP end) this is not lua"),
        ("b.lua", "qlip.on('nope', function() end)"),
        ("c.lua", "x = 1 qlip.on('capture', function(e) e.text = 'ok' end)"),
        ("d.lua", "assert(x == nil, 'globals are shared') qlip.action{ name = 'late', run = function() qlip.on('capture', print) end }"),
    ]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await, Verdict::Replace("ok".into()));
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
        ("a.lua", "qlip.on('capture', function() while true do end end)"),
        ("b.lua", "qlip.on('capture', function() local t = {} while true do t[#t + 1] = ('x'):rep(1e6) .. #t end end)"),
        ("c.lua", "qlip.on('capture', function() coroutine.wrap(function() while true do end end)() end)"),
        ("d.lua", "while true do end"),
        ("e.lua", "qlip.on('capture', function(e) e.text = 'ok' end)"),
    ]);
    for _ in 0..MAX_STRIKES {
        assert_eq!(e.capture(text(Kind::Text, "x")).await, Verdict::Replace("ok".into()));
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
        ("a.lua", &format!("qlip.on('capture', function() {slow} end)")),
        ("b.lua", "qlip.on('capture', function(e) if e.text == 'token' then return qlip.DROP end end)"),
    ]);
    let start = Instant::now();
    let (x, y) = tokio::join!(e.capture(text(Kind::Text, "token")), e.capture(text(Kind::Text, "x")));
    assert_eq!((x, y), (Verdict::Drop, Verdict::Keep), "other scripts' hooks still run");
    assert!(start.elapsed() < HANG * 2, "{:?}", start.elapsed());
    let s = e.status().await;
    assert!(s[0].error.as_ref().unwrap().contains("did not stop"), "{:?}", s[0]);
    assert_eq!(s[1].error, None);
}

#[tokio::test]
async fn a_script_recovers_from_running_out_of_memory() {
    let (_d, e) = engine(&[(
        "a.lua",
        r#"qlip.on("capture", function(e)
             if e.text == "big" then
               local t = {}
               for i = 1, 100 do t[i] = ("x"):rep(1 << 20) .. i end
             end
             e.text = "ok"
           end)"#,
    )]);
    assert_eq!(e.capture(text(Kind::Text, "big")).await, Verdict::Keep);
    assert_eq!(e.capture(text(Kind::Text, "x")).await, Verdict::Replace("ok".into()));
    assert_eq!(e.status().await[0].error, None);
}

/// CPU time used so far by threads named `qlip-lua` in this process.
fn lua_cpu_ticks() -> u64 {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("stat")).ok())
        .filter(|s| s.contains("(qlip-lua)"))
        .map(|s| s.rsplit(')').next().unwrap().split_whitespace().nth(11).unwrap().parse::<u64>().unwrap())
        .sum()
}

/// Runs in its own process (see below), where no other test uses the CPU.
#[tokio::test]
#[ignore = "run by code_that_catches_the_timeout_is_put_to_sleep"]
async fn catches_the_timeout() {
    let (_d, e) = engine(&[
        ("a.lua", "qlip.on('capture', function() while true do pcall(function() while true do end end) end end)"),
        ("b.lua", "qlip.on('capture', function(e) e.text = 'ok' end)"),
    ]);
    assert_eq!(e.capture(text(Kind::Text, "x")).await, Verdict::Replace("ok".into()));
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
        r#"local v = qlip.json.decode('{"a":[1,2],"b":null}')
           assert(v.a[2] == 2 and v.b == qlip.json.null)
           assert(qlip.json.encode({1, "x"}) == '[1,"x"]')
           assert(not pcall(qlip.json.decode, "{"))
           local t = {} t.t = t
           assert(not pcall(qlip.json.encode, t))"#,
    )]);
    assert_eq!(e.status().await[0].error, None);
}

#[tokio::test]
async fn examples_work() {
    let e = Engine::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/examples"));
    let s = e.status().await;
    assert!(s.len() >= 4 && s.iter().all(|s| s.error.is_none()), "{s:?}");
    assert_eq!(
        e.capture(text(Kind::Url, "https://a.org/?utm_source=x&b=1")).await,
        Verdict::Replace("https://a.org/?b=1".into())
    );
    assert_eq!(e.capture(text(Kind::Text, " ghp_abcDEF123\n")).await, Verdict::Drop);
    assert_eq!(e.capture(text(Kind::Text, "about ghp_ tokens")).await, Verdict::Keep);
    assert_eq!(e.capture(Entry { kind: Kind::Image, ..Entry::empty() }).await, Verdict::Keep);
    let json = text(Kind::Code, r#"{"b":1,"a":2}"#);
    assert_eq!(names(e.actions(json.clone()).await), ["Pretty-print JSON"]);
    assert_eq!(e.run("lua:json.lua:Pretty-print JSON", json).await, Ok(Some("{\n  \"b\": 1,\n  \"a\": 2\n}".into())));
    let url = text(Kind::Url, "https://kde.org/x");
    assert_eq!(
        e.run("lua:markdown-link.lua:Markdown link", url).await,
        Ok(Some("[kde.org](https://kde.org/x)".into()))
    );
}
