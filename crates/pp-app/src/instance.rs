//! Single-instance guard for the GUI. The owner lock (`owner.lock`) is the authority: whoever holds it is THE
//! instance. A second launch pings the first over a unix socket ("show your window") and exits.
use crate::backend::data_dir;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static SHOW: AtomicBool = AtomicBool::new(false);

pub fn sock_path() -> PathBuf {
    data_dir().join("ui.sock")
}

/// Called by the instance that holds the lock. Failure is non-fatal (the second launch still exits; it just
/// cannot raise the window).
pub fn listen() {
    let p = sock_path();
    let _ = std::fs::remove_file(&p); // safe: we hold the owner lock, so any socket here is stale
    match UnixListener::bind(&p) {
        Ok(l) => {
            std::thread::spawn(move || {
                for s in l.incoming().flatten() {
                    let mut s = s;
                    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut buf = [0u8; 16];
                    if s.read(&mut buf)
                        .is_ok_and(|n| buf[..n].starts_with(b"show"))
                    {
                        SHOW.store(true, Ordering::SeqCst);
                    }
                }
            });
        }
        Err(e) => eprintln!(
            "note: could not open {} ({e}); a second launch will not be able to raise this window",
            p.display()
        ),
    }
}

/// True if the running instance acknowledged the request.
pub fn ping_existing() -> bool {
    UnixStream::connect(sock_path())
        .and_then(|mut s| s.write_all(b"show\n"))
        .is_ok()
}

/// Consumed by the UI loop.
pub fn take_show_request() -> bool {
    SHOW.swap(false, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_reaches_the_listener_and_is_consumed_once() {
        let d = std::env::temp_dir().join(format!("pp-inst-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::env::set_var("PP_DATA_DIR", &d);
        assert!(!ping_existing(), "no listener yet");
        listen();
        assert!(ping_existing());
        for _ in 0..50 {
            if take_show_request() {
                assert!(!take_show_request(), "consumed once");
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("show request never arrived");
    }
}
