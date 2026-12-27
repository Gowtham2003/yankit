//! `yankit … | head -1`: the reader may go away at any time.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};

/// Run `yankit args` against a daemon that gives `result` to every request.
fn run(args: &[&str], result: &'static str, stdout: Stdio) -> std::process::Output {
    let socket = std::env::temp_dir().join(format!("yankit-pipe-{}-{}.sock", std::process::id(), args.join("-")));
    let listener = UnixListener::bind(&socket).unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        for line in BufReader::new(stream.try_clone().unwrap()).lines() {
            let request: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            writeln!(stream, r#"{{"jsonrpc":"2.0","id":{},"result":{result}}}"#, request["id"]).unwrap();
        }
    });
    let mut yankit = Command::new(env!("CARGO_BIN_EXE_yankit"));
    let out = yankit.args(args).env("YANKIT_SOCKET", &socket).stdout(stdout).stderr(Stdio::piped()).spawn().unwrap().wait_with_output();
    std::fs::remove_file(&socket).unwrap();
    out.unwrap()
}

#[test]
fn a_reader_that_is_gone_is_no_crash() {
    const TAGS: &str = r#"{"tags":[{"name":"work","count":2},{"name":"home","count":1}]}"#;
    let out = run(&["tags"], TAGS, Stdio::piped());
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("work"), "{out:?}");

    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let out = run(&["tags"], TAGS, writer.into());
    assert_eq!((out.status.code(), &*String::from_utf8_lossy(&out.stderr)), (Some(141), ""));
}
