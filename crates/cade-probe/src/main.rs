//! Phase 0 probe — what does the game's `cade_api` server on :4341 speak?
//!
//! This settles the open risk in `FINDINGS.md`. `AoE2DE_s.exe` embeds a pinned
//! CaptureAge certificate (`CN=ca-game-api`) but no private key, which hints
//! the cert belongs to their cloud service rather than this local server — but
//! a hint is not proof, and if the local server turns out to demand a
//! CaptureAge-issued client certificate then the whole gRPC-client approach is
//! dead and we fall back to parsing `.aoe2record` ourselves.
//!
//! The trick that avoids implementing TLS: send the HTTP/2 cleartext
//! connection preface. A real h2c server replies with its own SETTINGS frame.
//! A TLS server cannot parse the preface as a ClientHello, so it replies with
//! an alert record (content type 0x15) or hangs up. Those are trivially
//! distinguishable from each other.
//!
//!   cade-probe [host:port]      default 127.0.0.1:4341

#![forbid(unsafe_code)]

use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::process::ExitCode;
use std::time::Duration;

/// RFC 9113 §3.4. Sent by a client to open a cleartext HTTP/2 connection.
const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const READ_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug)]
enum Verdict {
    NotListening(String),
    Cleartext { frame_type: u8, bytes: Vec<u8> },
    Tls { content_type: u8, bytes: Vec<u8> },
    Http1(String),
    SilentClose,
    Unknown(Vec<u8>),
}

fn main() -> ExitCode {
    let target = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:4341".to_owned());
    println!("probing {target}\n");

    let verdict = probe(&target);
    report(&verdict, &target);

    match verdict {
        Verdict::Cleartext { .. } => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

fn probe(target: &str) -> Verdict {
    let addr = match target.to_socket_addrs().map(|mut a| a.next()) {
        Ok(Some(a)) => a,
        Ok(None) => return Verdict::NotListening("no address resolved".to_owned()),
        Err(e) => return Verdict::NotListening(format!("resolve failed: {e}")),
    };

    let mut stream = match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
        Ok(s) => s,
        Err(e) => return Verdict::NotListening(e.to_string()),
    };
    println!("tcp connect: ok");

    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_nodelay(true);

    // Preface followed by an empty SETTINGS frame, which is what a real h2c
    // client sends and what the server is waiting for before it replies.
    let mut hello = H2_PREFACE.to_vec();
    hello.extend_from_slice(&[0, 0, 0, 0x04, 0x00, 0, 0, 0, 0]);
    if let Err(e) = stream.write_all(&hello) {
        return Verdict::NotListening(format!("write failed: {e}"));
    }
    let _ = stream.flush();

    let mut buf = vec![0u8; 4096];
    let n = match stream.read(&mut buf) {
        Ok(n) => n,
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock
            || e.kind() == std::io::ErrorKind::TimedOut =>
        {
            return Verdict::SilentClose;
        }
        Err(e) => return Verdict::NotListening(format!("read failed: {e}")),
    };
    if n == 0 {
        return Verdict::SilentClose;
    }
    let got = buf[..n].to_vec();
    classify(got)
}

fn classify(got: Vec<u8>) -> Verdict {
    // TLS record: content type, then version 0x03 0x01..0x04.
    if got.len() >= 3 && matches!(got[0], 0x14..=0x18) && got[1] == 0x03 && got[2] <= 0x04 {
        return Verdict::Tls { content_type: got[0], bytes: got };
    }
    if got.starts_with(b"HTTP/1") {
        let line = String::from_utf8_lossy(&got)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        return Verdict::Http1(line);
    }
    // HTTP/2 frame header: 3-byte length, type, flags, 4-byte stream id.
    if got.len() >= 9 {
        let len = u32::from_be_bytes([0, got[0], got[1], got[2]]);
        let frame_type = got[3];
        if frame_type <= 0x09 && len as usize <= got.len() + 16_384 {
            return Verdict::Cleartext { frame_type, bytes: got };
        }
    }
    Verdict::Unknown(got)
}

fn report(verdict: &Verdict, target: &str) {
    let host = target.split(':').next().unwrap_or("127.0.0.1");
    match verdict {
        Verdict::NotListening(why) => {
            println!("VERDICT: nothing listening on {target}\n  {why}");
            println!(
                "\nThe game may not be running, may not have reached a state where it \
                 starts the\nApi server, or may have failed to bind. Check the game log for:\n  \
                 \"Failed to start CaptureAge Api server. Is something already running on port 4341?\""
            );
        }
        Verdict::Cleartext { frame_type, bytes } => {
            let name = match frame_type {
                0x04 => "SETTINGS",
                0x07 => "GOAWAY",
                other => return println!("VERDICT: HTTP/2 frame type {other:#x} (unexpected)"),
            };
            println!("first response frame: {name} ({frame_type:#x})");
            println!("{}", hexdump(bytes, 64));
            if *frame_type == 0x04 {
                println!("\nVERDICT: cleartext HTTP/2 (h2c). No TLS, no client cert.");
                println!("  -> The gRPC-client approach is viable. Proceed to Phase 1.");
            } else {
                println!("\nVERDICT: HTTP/2 but the server refused the connection immediately.");
            }
        }
        Verdict::Tls { content_type, bytes } => {
            let kind = match content_type {
                0x15 => "alert (it rejected our non-TLS preface, as expected)",
                0x16 => "handshake",
                other => &format!("content type {other:#x}"),
            };
            println!("got a TLS record: {kind}");
            println!("{}", hexdump(bytes, 64));
            println!("\nVERDICT: the server speaks TLS.");
            println!(
                "  -> Next question is whether it demands a *client* certificate.\n     \
                 Run this and look for \"Acceptable client certificate CA names\":\n\n       \
                 openssl s_client -connect {host}:4341 -alpn h2 -showcerts </dev/null\n\n     \
                 If it requests a cert issued by \"CaptureAge Root Certificate\", we are\n     \
                 blocked on this route — see the mTLS branch in FINDINGS.md."
            );
        }
        Verdict::Http1(line) => {
            println!("VERDICT: HTTP/1.x server, not gRPC: {line}");
        }
        Verdict::SilentClose => {
            println!("VERDICT: connected, but the server sent nothing and did not respond.");
            println!(
                "  -> Consistent with a TLS server that dropped our invalid ClientHello.\n     \
                 Confirm with:\n\n       \
                 openssl s_client -connect {host}:4341 -alpn h2 -showcerts </dev/null"
            );
        }
        Verdict::Unknown(bytes) => {
            println!("VERDICT: unrecognised response.");
            println!("{}", hexdump(bytes, 128));
        }
    }
}

fn hexdump(bytes: &[u8], max: usize) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for (i, chunk) in bytes.iter().take(max).collect::<Vec<_>>().chunks(16).enumerate() {
        let _ = write!(out, "  {:04x}  ", i * 16);
        for b in chunk {
            let _ = write!(out, "{b:02x} ");
        }
        for _ in chunk.len()..16 {
            out.push_str("   ");
        }
        out.push(' ');
        for b in chunk {
            out.push(if b.is_ascii_graphic() || **b == b' ' { **b as char } else { '.' });
        }
        out.push('\n');
    }
    if bytes.len() > max {
        let _ = writeln!(out, "  ... {} more bytes", bytes.len() - max);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_settings_frame_as_cleartext() {
        // Empty SETTINGS on stream 0.
        let got = vec![0, 0, 0, 0x04, 0x00, 0, 0, 0, 0];
        assert!(matches!(
            classify(got),
            Verdict::Cleartext { frame_type: 0x04, .. }
        ));
    }

    #[test]
    fn detects_tls_alert() {
        // Alert record, TLS 1.2, length 2, fatal/handshake_failure.
        let got = vec![0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28];
        assert!(matches!(classify(got), Verdict::Tls { content_type: 0x15, .. }));
    }

    #[test]
    fn detects_tls_handshake_record() {
        let got = vec![0x16, 0x03, 0x03, 0x00, 0x40];
        assert!(matches!(classify(got), Verdict::Tls { content_type: 0x16, .. }));
    }

    #[test]
    fn detects_http1() {
        let got = b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec();
        assert!(matches!(classify(got), Verdict::Http1(_)));
    }

    #[test]
    fn a_settings_frame_is_not_mistaken_for_tls() {
        // Guard the ordering of the checks: SETTINGS begins 00 00 00, which
        // must not trip the TLS version test.
        let got = vec![0, 0, 0, 0x04, 0x00, 0, 0, 0, 0];
        assert!(!matches!(classify(got), Verdict::Tls { .. }));
    }

    #[test]
    fn garbage_is_unknown() {
        let got = vec![0xde, 0xad, 0xbe, 0xef, 0x99, 0x99, 0x99, 0x99, 0x99];
        assert!(matches!(classify(got), Verdict::Unknown(_)));
    }
}
