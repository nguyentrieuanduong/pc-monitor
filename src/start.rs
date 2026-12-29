//! The start command and what it prints.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

pub const USAGE: &str = "Usage: pc-monitor.exe [--port 8088 | 127.0.0.1:8088]";

/// The address to listen on, or `None` if the command is not understood.
pub fn address(args: &[String]) -> Option<String> {
    match args {
        [] => Some("0.0.0.0:8088".into()),
        [option, port] if option == "--port" => {
            let port = port.parse::<u16>().ok().filter(|&p| p > 0)?;
            Some(format!("0.0.0.0:{port}"))
        }
        [address] if address.contains(':') => Some(address.clone()),
        _ => None,
    }
}

/// What to open in a browser. `lan` is this PC's address on the home network.
pub fn announcement(listening: SocketAddr, lan: Option<IpAddr>) -> String {
    let url = |ip| format!("http://{}\n", SocketAddr::new(ip, listening.port()));
    let mut text = String::from("PC monitor is running. Press Ctrl+C to stop it.\n");
    if listening.ip().is_unspecified() {
        text += &format!("  This PC:       {}", url(Ipv4Addr::LOCALHOST.into()));
        if let Some(ip) = lan {
            text += &format!("  Your network:  {}", url(ip));
        }
    } else {
        text += &format!("  Open:  {}", url(listening.ip()));
    }
    text
}

/// This PC's address on the network it uses for outside connections. Nothing is sent:
/// connecting a UDP socket only makes Windows choose a network. The target is a
/// documentation address that belongs to nobody.
pub fn lan_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|a| a.ip())
}

#[cfg(test)]
mod tests {
    use super::{address, announcement};

    fn parse(args: &[&str]) -> Option<String> {
        address(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn without_arguments_the_usual_port_is_open_to_the_network() {
        assert_eq!(parse(&[]).as_deref(), Some("0.0.0.0:8088"));
    }

    #[test]
    fn a_port_can_be_chosen() {
        assert_eq!(parse(&["--port", "9000"]).as_deref(), Some("0.0.0.0:9000"));
    }

    #[test]
    fn a_full_address_still_works() {
        assert_eq!(parse(&["127.0.0.1:18800"]).as_deref(), Some("127.0.0.1:18800"));
        assert_eq!(parse(&["localhost:9000"]).as_deref(), Some("localhost:9000"));
    }

    #[test]
    fn mistakes_are_refused() {
        for args in [&["--port"][..], &["--port", "0"], &["--port", "65536"], &["--port", "abc"], &["--port", "-1"], &["9000"], &["--help"], &["--port", "9000", "extra"], &[""]] {
            assert_eq!(parse(args), None, "{args:?}");
        }
    }

    #[test]
    fn any_input_gives_an_address_or_a_refusal() {
        let words = ["--port", "-", ":", "::", "0", "8088", "65535", "65536", "+80", " 80", "99999999999999999999", "é", "[::]:80", "a:b", ""];
        let mut seed = 7u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as usize
        };
        for _ in 0..20_000 {
            let args: Vec<String> = (0..next() % 4).map(|_| (0..next() % 3).map(|_| words[next() % words.len()]).collect()).collect();
            if let Some(address) = address(&args) {
                assert!(address.contains(':'), "{args:?} gave {address}");
                if args.first().is_some_and(|a| a == "--port") {
                    let port = address.strip_prefix("0.0.0.0:").unwrap();
                    assert!(port.parse::<u16>().unwrap() > 0 && port.bytes().all(|b| b.is_ascii_digit()), "{args:?} gave {address}");
                }
            }
        }
    }

    #[test]
    fn both_addresses_are_printed_when_open_to_the_network() {
        let text = announcement("0.0.0.0:9000".parse().unwrap(), Some("192.168.1.50".parse().unwrap()));
        assert!(text.contains("http://127.0.0.1:9000\n") && text.contains("http://192.168.1.50:9000\n") && text.contains("Ctrl+C"), "{text}");
    }

    #[test]
    fn without_a_network_only_this_pc_is_printed() {
        let text = announcement("0.0.0.0:9000".parse().unwrap(), None);
        assert!(text.contains("http://127.0.0.1:9000\n") && text.matches("http://").count() == 1, "{text}");
    }

    #[test]
    fn a_chosen_address_is_the_only_one_printed() {
        let text = announcement("127.0.0.1:9000".parse().unwrap(), Some("192.168.1.50".parse().unwrap()));
        assert!(text.contains("http://127.0.0.1:9000\n") && text.matches("http://").count() == 1, "{text}");
        assert!(announcement("[::1]:9000".parse().unwrap(), None).contains("http://[::1]:9000\n"));
    }
}
