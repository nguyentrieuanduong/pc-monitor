//! The small part of HTTP this program needs.

pub const MAX_REQUEST: usize = 4096;

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Request {
    Incomplete,
    Page,
    Script,
    Style,
    Stream,
    NotFound,
    MethodNotAllowed,
    Bad,
}

pub fn parse(bytes: &[u8]) -> Request {
    if !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
        return if bytes.len() < MAX_REQUEST { Request::Incomplete } else { Request::Bad };
    }
    let line = bytes.split(|&b| b == b'\r').next().unwrap_or_default();
    let mut words = line.split(|&b| b == b' ');
    let (Some(method), Some(path), Some(version), None) = (words.next(), words.next(), words.next(), words.next())
    else {
        return Request::Bad;
    };
    if !version.starts_with(b"HTTP/1.") || !method.iter().all(u8::is_ascii_uppercase) {
        return Request::Bad;
    }
    if method != b"GET" {
        return Request::MethodNotAllowed;
    }
    match path {
        b"/" => Request::Page,
        b"/app.js" => Request::Script,
        b"/style.css" => Request::Style,
        b"/stream" => Request::Stream,
        _ => Request::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_paths_are_routed() {
        assert_eq!(parse(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n"), Request::Page);
        assert_eq!(parse(b"GET /app.js HTTP/1.1\r\n\r\n"), Request::Script);
        assert_eq!(parse(b"GET /style.css HTTP/1.1\r\n\r\n"), Request::Style);
        assert_eq!(parse(b"GET /stream HTTP/1.1\r\n\r\n"), Request::Stream);
    }

    #[test]
    fn unknown_paths_and_methods_are_refused() {
        assert_eq!(parse(b"GET /../secret HTTP/1.1\r\n\r\n"), Request::NotFound);
        assert_eq!(parse(b"POST / HTTP/1.1\r\n\r\n"), Request::MethodNotAllowed);
        assert_eq!(parse(b"hello\r\n\r\n"), Request::Bad);
        assert_eq!(parse(b"\xff\xfe / HTTP/1.1\r\n\r\n"), Request::Bad);
    }

    #[test]
    fn unfinished_requests_wait_until_the_size_cap() {
        assert_eq!(parse(b""), Request::Incomplete);
        assert_eq!(parse(b"GET / HTTP/1.1\r\nHost:"), Request::Incomplete);
        assert_eq!(parse(&[b'a'; MAX_REQUEST]), Request::Bad);
    }

    #[test]
    fn generated_input_never_panics_and_only_exact_requests_are_served() {
        let pieces: [&[u8]; 12] = [
            b"GET", b"POST", b" ", b"/", b"/stream", b"/app.js", b" HTTP/1.1", b"\r\n", b"\r\n\r\n", b"\xff", b"\0", b"x",
        ];
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |limit: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % limit as u64) as usize
        };
        for _ in 0..200_000 {
            let mut input = Vec::new();
            for _ in 0..next(10) {
                input.extend_from_slice(pieces[next(pieces.len())]);
            }
            let served = match parse(&input) {
                Request::Page => "GET / HTTP/1.",
                Request::Script => "GET /app.js HTTP/1.",
                Request::Style => "GET /style.css HTTP/1.",
                Request::Stream => "GET /stream HTTP/1.",
                _ => continue,
            };
            assert!(input.starts_with(served.as_bytes()), "{input:?}");
            assert!(input.windows(4).any(|w| w == b"\r\n\r\n"), "{input:?}");
        }
    }
}
