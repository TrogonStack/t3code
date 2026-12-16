use std::net::SocketAddr;
use tokio::net::TcpStream;

pub(super) async fn is_current_user(client: &TcpStream) -> bool {
    let (Ok(peer), Ok(listener)) = (client.peer_addr(), client.local_addr()) else {
        return false;
    };
    if !peer.ip().is_loopback() {
        return false;
    }

    #[cfg(target_os = "macos")]
    let owner = {
        let Ok(output) = tokio::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", &format!("-iTCP@{peer}"), "-F", "un"])
            .kill_on_drop(true)
            .output()
            .await
        else {
            return false;
        };
        if !output.status.success() {
            return false;
        }
        lsof_owner(&String::from_utf8_lossy(&output.stdout), peer, listener)
    };

    #[cfg(target_os = "linux")]
    let owner = tokio::task::spawn_blocking(move || {
        ["/proc/net/tcp", "/proc/net/tcp6"]
            .into_iter()
            .find_map(|path| proc_owner(&std::fs::read_to_string(path).ok()?, peer, listener))
    })
    .await
    .ok()
    .flatten();

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let owner = None;

    // SAFETY: getuid has no arguments or preconditions.
    owner == Some(unsafe { libc::getuid() })
}

#[cfg(any(target_os = "macos", test))]
fn lsof_owner(output: &str, peer: SocketAddr, listener: SocketAddr) -> Option<u32> {
    let wanted = format!("n{peer}->{listener}");
    let mut user = None;
    for line in output.lines() {
        if line.starts_with('p') {
            user = None;
        } else if let Some(uid) = line.strip_prefix('u') {
            user = uid.parse().ok();
        } else if line == wanted {
            return user;
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
fn proc_owner(table: &str, peer: SocketAddr, listener: SocketAddr) -> Option<u32> {
    // Even an IPv4 listener can receive a connection from a dual-stack client. The
    // kernel prints each 32-bit word of the address in native byte order.
    fn endpoints(addr: SocketAddr) -> Option<[String; 2]> {
        let SocketAddr::V4(addr) = addr else {
            return None;
        };
        let v4 = u32::from_ne_bytes(addr.ip().octets());
        let suffix = format!("{v4:08X}:{:04X}", addr.port());
        let prefix = u32::from_ne_bytes([0, 0, 0xff, 0xff]);
        Some([
            suffix.clone(),
            format!("0000000000000000{prefix:08X}{suffix}"),
        ])
    }
    let locals = endpoints(peer)?;
    let remotes = endpoints(listener)?;
    table.lines().skip(1).find_map(|line| {
        let mut fields = line.split_whitespace().skip(1);
        let local = fields.next()?;
        let remote = fields.next()?;
        if fields.next()? != "01"
            || !(0..2).any(|idx| locals[idx] == local && remotes[idx] == remote)
        {
            return None;
        }
        fields.nth(3)?.parse().ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsof_requires_the_exact_client_socket_and_its_own_process_uid() {
        let peer = "127.0.0.1:7000".parse().unwrap();
        let listener = "127.0.0.1:8000".parse().unwrap();
        let records = format!("p1\nu130\nn{listener}->{peer}\np2\nu111\nn{peer}->{listener}");
        assert_eq!(lsof_owner(&records, peer, listener), Some(111));
        assert_eq!(
            lsof_owner(&records.replace("u111", ""), peer, listener),
            None
        );
        assert_eq!(
            lsof_owner(&records.replace("7000", "7001"), peer, listener),
            None
        );
    }

    #[test]
    #[cfg(target_endian = "little")]
    fn linux_requires_an_established_client_row_including_ipv4_mapped_tcp6() {
        let peer = "127.0.0.1:7000".parse().unwrap();
        let listener = "127.0.0.1:8000".parse().unwrap();
        for prefix in ["", "0000000000000000FFFF0000"] {
            let records = format!(
                "header\n0: {prefix}0100007F:1F40 {prefix}0100007F:1B58 01 0 0 0 130 0\n\
                1: {prefix}0100007F:1B58 {prefix}0100007F:1F40 01 0 0 0 111 0"
            );
            assert_eq!(proc_owner(&records, peer, listener), Some(111));
            assert_eq!(
                proc_owner(&records.replace(" 01 ", " 06 "), peer, listener),
                None
            );
            assert_eq!(
                proc_owner(&records.replace("1F40", "1F41"), peer, listener),
                None
            );
        }
    }
}
