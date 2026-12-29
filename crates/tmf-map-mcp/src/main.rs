//! `opentmf-map-mcp <work folder> [--packs <folder>] [--client <program>]`: MCP server over stdin/stdout, one JSON-RPC message
//! per line. It writes only into the work folder and opens no connection.

mod calls;
mod game;
mod help;
mod own;
mod proof;
mod recipe;
mod tools;
mod view;

use std::io::{BufRead, Write};

use serde_json::{Value, json};

const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_MESSAGE: usize = 1024 * 1024;

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (mut folder, mut packs, mut client) = (None, None, None);
    while let Some(a) = args.next() {
        if a == "--packs" {
            packs = args.next().map(std::path::PathBuf::from);
        } else if a == "--client" {
            client = args.next().map(std::path::PathBuf::from);
        } else {
            folder = Some(std::path::PathBuf::from(a));
        }
    }
    if folder.as_ref().is_some_and(|f| f.as_os_str() == tools::LOADS) {
        std::process::exit(tools::loads_here(packs, client));
    }
    let Some(folder) = folder.filter(|f| f.is_dir()) else {
        eprintln!("usage: opentmf-map-mcp <existing work folder> [--packs <folder>] [--client <tmf-client-mods program>]");
        std::process::exit(2);
    };
    // Tracks with own blocks are none for the physics otherwise.
    tmf_track3d::pieces::physics::install();
    let mut server = tools::Server::new(folder, packs, client);
    let (pass, work) = std::sync::mpsc::sync_channel(16);
    std::thread::spawn(move || listen(&mut std::io::stdin().lock(), &say, &|m| pass.send(m).is_ok()));
    for m in work {
        calls::begin(m.get("id"));
        let answer = handle(&mut server, &m);
        // Nobody waits for the answer to a call that was given up.
        if !calls::given_up()
            && let Some(a) = answer
            && !say(&a)
        {
            return;
        }
    }
}

fn say(answer: &Value) -> bool {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{answer}").and_then(|()| out.flush()).is_ok()
}

/// Reads all messages, also during a long drive. What cannot wait for its end is answered here, the rest passed on.
fn listen(input: &mut impl BufRead, say: &dyn Fn(&Value) -> bool, pass: &dyn Fn(Value) -> bool) {
    loop {
        let m = match message(input) {
            Ok(None) | Err(_) => return,
            Ok(Some(None)) => Err(error(Value::Null, -32600, &format!("a message has at most {MAX_MESSAGE} bytes"))),
            Ok(Some(Some(line))) if line.iter().all(u8::is_ascii_whitespace) => continue,
            Ok(Some(Some(line))) => serde_json::from_slice::<Value>(&line).map_err(|e| error(Value::Null, -32700, &e.to_string())),
        };
        let m = match m {
            Ok(m) => m,
            Err(e) if say(&e) => continue,
            Err(_) => return,
        };
        let goes_on = match m.get("method").and_then(Value::as_str) {
            Some("ping") => m.get("id").is_none_or(|id| say(&json!({"jsonrpc": "2.0", "id": id, "result": {}}))),
            Some("notifications/cancelled") => {
                calls::give_up(m.get("params").and_then(|p| p.get("requestId")));
                true
            }
            _ => {
                calls::asked(m.get("id"));
                pass(m)
            }
        };
        if !goes_on {
            return;
        }
    }
}

/// The next line; the inner `None`: it was too long and is skipped.
fn message(input: &mut impl BufRead) -> std::io::Result<Option<Option<Vec<u8>>>> {
    let (mut line, mut long, mut any) = (Vec::new(), false, false);
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok(any.then_some((!long).then_some(line)));
        }
        any = true;
        let end = chunk.iter().position(|b| *b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        long |= line.len() + part.len() > MAX_MESSAGE;
        if !long {
            line.extend_from_slice(part);
        }
        let used = part.len() + usize::from(end.is_some());
        input.consume(used);
        if end.is_some() {
            return Ok(Some((!long).then_some(line)));
        }
    }
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn handle(server: &mut tools::Server, m: &Value) -> Option<Value> {
    let Some(method) = m.get("method").and_then(Value::as_str) else {
        // An answer to a request; this server sends none.
        let answer = m.get("result").is_some() || m.get("error").is_some();
        return (!answer).then(|| error(Value::Null, -32600, "no method"));
    };
    let id = m.get("id")?.clone();
    let params = m.get("params").unwrap_or(&Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = VERSIONS.iter().find(|v| **v == asked).unwrap_or(&VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "opentmf-map-mcp", "version": env!("CARGO_PKG_VERSION")},
                "instructions": tools::INSTRUCTIONS,
            })
        }
        "tools/list" => json!({"tools": tools::list()}),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            if !tools::list().as_array().is_some_and(|l| l.iter().any(|t| t["name"] == name)) {
                return Some(error(id, -32602, "there is no such tool"));
            }
            let args = params.get("arguments").unwrap_or(&Value::Null);
            // Damaged tracks reach code that was written for the game's own files.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| server.call(name, args)));
            match done.unwrap_or_else(|_| Err("the tool failed inside; nothing was finished".into())) {
                Ok(content) => json!({"content": content, "isError": false}),
                Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
            }
        }
        _ => return Some(error(id, -32601, "unknown method")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ping_is_answered_while_work_waits() {
        let (said, passed) = (std::cell::RefCell::new(Vec::new()), std::cell::RefCell::new(Vec::new()));
        let lines = [
            json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call"}).to_string(),
            json!({"jsonrpc": "2.0", "id": "p", "method": "ping"}).to_string(),
            "{".into(),
            json!([1]).to_string(),
        ];
        let say = |v: &Value| {
            said.borrow_mut().push(v.clone());
            true
        };
        let pass = |v: Value| {
            passed.borrow_mut().push(v);
            true
        };
        listen(&mut lines.join("\n").as_bytes(), &say, &pass);
        let said = said.borrow();
        assert_eq!((said[0]["id"].clone(), said[0]["result"].clone(), said[1]["error"]["code"].clone()), (json!("p"), json!({}), json!(-32700)));
        assert_eq!((said.len(), passed.borrow().len()), (2, 2));
    }
}
