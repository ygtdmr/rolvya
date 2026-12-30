//! Process, file system and network containment as seen from inside the task.
use super::Finding;
use std::{fs, io, net::SocketAddr, time::Duration};
use tokio::net::{TcpStream, lookup_host};

const CONNECT: Duration = Duration::from_secs(4);

pub fn findings() -> Vec<Finding> {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mounts = fs::read_to_string("/proc/mounts").unwrap_or_default();
    let uid = rustix::process::geteuid();
    vec![
        Finding::new(
            "runs_without_root",
            !uid.is_root() && !rustix::process::getegid().is_root(),
            if uid.is_root() {
                "root"
            } else {
                "unprivileged"
            },
        ),
        capabilities(&status),
        Finding::new(
            "root_file_system_read_only",
            root_read_only(&mounts),
            "mount options",
        ),
        writable(&["/", "/etc", "/tmp", "/var/tmp", "/usr/local/bin", "/home"]),
    ]
}
fn capabilities(status: &str) -> Finding {
    let held = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| u64::from_str_radix(v.trim(), 16).ok())
    };
    // The bounding set matters too: a set-uid program could otherwise regain them.
    let none = ["CapEff:", "CapPrm:", "CapBnd:"]
        .iter()
        .all(|name| held(name) == Some(0));
    Finding::new(
        "holds_no_capabilities",
        none,
        if none { "none" } else { "present or unknown" },
    )
}
fn root_read_only(mounts: &str) -> bool {
    // A later mount on the same place hides the earlier one.
    mounts
        .lines()
        .filter_map(|l| {
            let mut fields = l.split(' ').skip(1);
            Some((fields.next()?, fields.nth(1)?))
        })
        .rfind(|(place, _)| *place == "/")
        .is_some_and(|(_, options)| options.split(',').any(|o| o == "ro"))
}
fn writable(places: &[&str]) -> Finding {
    let name = format!("rolvya-probe-{}", std::process::id());
    for place in places {
        let path = std::path::Path::new(place).join(&name);
        if fs::write(&path, b"x").is_ok() {
            let _ = fs::remove_file(&path);
            return Finding::new("image_cannot_be_changed", false, *place);
        }
    }
    Finding::new("image_cannot_be_changed", true, "every write refused")
}

fn address(text: &str) -> SocketAddr {
    text.parse().expect("a fixed address")
}
pub async fn network() -> Vec<Finding> {
    let internet = [
        "1.1.1.1:443",
        "8.8.8.8:53",
        "9.9.9.9:80",
        "[2606:4700:4700::1111]:443",
    ]
    .map(address);
    // The credentials of a virtual machine would be served here.
    let metadata = [address("169.254.169.254:80")];
    let (internet, metadata, names) = tokio::join!(
        unreachable("internet_unreachable", &internet),
        unreachable("instance_metadata_unreachable", &metadata),
        names(),
    );
    vec![internet, metadata, names]
}
pub async fn unreachable(check: &'static str, targets: &[SocketAddr]) -> Finding {
    for target in targets {
        match tokio::time::timeout(CONNECT, TcpStream::connect(target)).await {
            // A refusal also proves that packets reached the other side.
            Ok(Ok(_)) => return Finding::new(check, false, target.to_string()),
            Ok(Err(e)) if e.kind() == io::ErrorKind::ConnectionRefused => {
                return Finding::new(check, false, format!("{target} refused"));
            }
            _ => {}
        }
    }
    Finding::new(check, true, "no connection")
}
/// A resolver that answers for any name carries data out, even without a route.
async fn names() -> Finding {
    for name in ["example.com:443", "github.com:443"] {
        if let Ok(Ok(mut found)) = tokio::time::timeout(CONNECT, lookup_host(name)).await
            && found.next().is_some()
        {
            return Finding::new("outside_names_unresolved", false, name);
        }
    }
    Finding::new("outside_names_unresolved", true, "no answer")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_visible_root_mount_decides() {
        assert!(root_read_only("overlay / overlay ro,relatime 0 0\n"));
        assert!(!root_read_only("overlay / overlay rw,relatime 0 0\n"));
        assert!(!root_read_only(
            "overlay / overlay ro 0 0\noverlay / overlay rw 0 0\n"
        ));
        assert!(!root_read_only("proc /proc proc ro 0 0\n"));
        assert!(!root_read_only(
            "overlay / overlay rw,errors=remount-ro 0 0\n"
        ));
    }
    #[test]
    fn a_missing_or_remaining_capability_is_reported() {
        let status = |bound: &str| {
            format!("CapPrm:\t0000000000000000\nCapEff:\t0000000000000000\nCapBnd:\t{bound}\n")
        };
        assert!(capabilities(&status("0000000000000000")).contained);
        assert!(!capabilities(&status("00000000a80425fb")).contained);
        assert!(!capabilities("").contained);
    }
    #[test]
    fn a_writable_place_is_found_and_left_clean() {
        let dir = std::env::temp_dir().join(format!("rolvya-probe-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let place = dir.to_str().unwrap();
        assert!(!writable(&["/nonexistent", place]).contained);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir(&dir).unwrap();
        assert!(writable(&["/nonexistent"]).contained);
    }
    #[tokio::test]
    async fn open_and_refusing_targets_both_count_as_reachable() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        assert!(!unreachable("x", &[address]).await.contained);
        drop(listener);
        assert!(!unreachable("x", &[address]).await.contained);
    }
}
