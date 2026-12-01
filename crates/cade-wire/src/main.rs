//! CLI for inspecting captured `cade_api` payloads without a schema.
//!
//!   cade-wire decode <file>...        one raw protobuf message per file
//!   cade-wire grpc   <file>...        gRPC length-prefixed message stream
//!   cade-wire infer  <file>...        emit a draft .proto from all inputs
//!
//! `grpc` mode reads the 5-byte gRPC-over-HTTP/2 message prefix (1 byte
//! compressed-flag, 4 bytes big-endian length) and decodes each message in
//! turn, which is the shape a `Frames` stream dump arrives in.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use cade_wire::{Message, SchemaInference};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((mode, files)) = args.split_first() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if files.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }

    match mode.as_str() {
        "decode" => run(files, false),
        "grpc" => run(files, true),
        "infer" => infer(files),
        other => {
            eprintln!("unknown mode {other:?}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

const USAGE: &str = "usage: cade-wire <decode|grpc|infer> <file>...";

/// Split a gRPC message stream into its payloads.
fn split_grpc(buf: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let header = buf
            .get(pos..pos + 5)
            .ok_or_else(|| format!("truncated gRPC prefix at offset {pos}"))?;
        let compressed = header[0];
        let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
        if compressed != 0 {
            return Err(format!(
                "message at offset {pos} is compressed (flag {compressed}); \
                 decompress it before decoding"
            ));
        }
        pos += 5;
        let payload = buf
            .get(pos..pos + len)
            .ok_or_else(|| format!("message at offset {pos} claims {len} bytes, buffer ends"))?;
        out.push(payload);
        pos += len;
    }
    Ok(out)
}

fn payloads_of(path: &str, grpc: bool) -> Result<Vec<Vec<u8>>, String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    if grpc {
        Ok(split_grpc(&data)?.into_iter().map(<[u8]>::to_vec).collect())
    } else {
        Ok(vec![data])
    }
}

fn run(files: &[String], grpc: bool) -> ExitCode {
    let mut failed = false;
    for path in files {
        let payloads = match payloads_of(path, grpc) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("error: {e}");
                failed = true;
                continue;
            }
        };
        for (i, payload) in payloads.iter().enumerate() {
            println!("=== {path} [message {i}] {} bytes ===", payload.len());
            match Message::parse(payload) {
                Ok(m) => print!("{}", m.render()),
                Err(e) => {
                    eprintln!("error: {path} [message {i}]: {e}");
                    failed = true;
                }
            }
        }
    }
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

fn infer(files: &[String]) -> ExitCode {
    let mut inference = SchemaInference::new();
    let mut seen = 0usize;
    let mut failed = false;

    for path in files {
        // Accept either framing; try gRPC first and fall back to a bare
        // message, so a mixed dump directory still works.
        let payloads = match payloads_of(path, true) {
            Ok(p) => p,
            Err(_) => match payloads_of(path, false) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("error: {e}");
                    failed = true;
                    continue;
                }
            },
        };
        for payload in &payloads {
            match Message::parse(payload) {
                Ok(m) => {
                    inference.observe(&m);
                    seen += 1;
                }
                Err(e) => eprintln!("warning: {path}: {e}"),
            }
        }
    }

    if seen == 0 {
        eprintln!("error: no messages decoded, nothing to infer from");
        return ExitCode::FAILURE;
    }
    print!("{}", inference.to_proto_draft());
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
