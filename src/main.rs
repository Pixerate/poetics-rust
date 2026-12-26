use poetics_rust::{NAME, PROTOCOL, VERSION, protocol::Request, respond};
use std::io::{Read, Write};
use std::process::exit;

const HELP: &str = "Usage: poetics-rust < request.json > response.json\n\nThe Rust adapter for Poetics. Poetics runs it: name it under \"adapters\" in .poetics/config.json.";

fn fail(message: &str) -> ! {
    eprintln!("poetics-{NAME}: {message}");
    exit(1)
}

fn answer() -> Result<(), String> {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).map_err(|error| format!("could not read the request: {error}"))?;
    let request: Request = serde_json::from_slice(&input).map_err(|error| format!("the request on stdin is not valid: {error}"))?;
    if request.protocol != PROTOCOL {
        return Err(format!("speaks protocol {PROTOCOL}, not {}", request.protocol));
    }
    let response = serde_json::to_vec(&respond(&request)).map_err(|error| error.to_string())?;
    std::io::stdout().write_all(&response).map_err(|error| format!("could not write the response: {error}"))
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => {}
        ["--version"] => return println!("{VERSION}"),
        ["--help" | "-h"] => return println!("{HELP}"),
        [unknown, ..] => fail(&format!("unknown argument {unknown}")),
    }
    // Deeply nested code is read by recursion, which the main thread's stack is too small for.
    let worker = std::thread::Builder::new().stack_size(512 << 20).spawn(answer).expect("a thread can start");
    match worker.join() {
        Ok(Ok(())) => {}
        Ok(Err(message)) => fail(&message),
        Err(_) => exit(101),
    }
}
