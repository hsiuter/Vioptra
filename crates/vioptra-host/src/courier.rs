//! Tells the phone app which version this computer has, and brings it the app that fits. The phone
//! installs it only when its owner agrees. Runs beside the video, which never waits for it.
use crate::phone::APP;
use crate::wifi::{self, Key};
use crate::{journal, VERSION};
use std::io::{Error, Read, Result, Write};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(20);

/// What a phone app says that cannot tell its version, so before 0.3.0.
pub const OLD: &str = "old";

#[derive(Default)]
struct Shared {
    /// The version of the phone app; empty while unknown.
    app: Mutex<String>,
    busy: AtomicBool,
}

#[derive(Default)]
pub struct Courier {
    shared: Arc<Shared>,
    visited: Option<(Instant, SocketAddr, Key)>,
}

impl Courier {
    pub fn app(&self) -> String {
        self.shared.app.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Call whenever the phone is seen on the network.
    pub fn visit(&mut self, addr: SocketAddr, key: &Key) {
        let same = self.visited.as_ref().is_some_and(|v| v.1 == addr && v.2 == *key);
        if self.shared.busy.load(Relaxed) || (same && self.visited.as_ref().is_some_and(|v| v.0.elapsed() < EVERY)) {
            return;
        }
        let known = if same { self.app() } else { String::new() };
        self.visited = Some((Instant::now(), addr, key.clone()));
        self.shared.busy.store(true, Relaxed);
        let (shared, key) = (self.shared.clone(), key.clone());
        std::thread::spawn(move || {
            let app = match wifi::app_version(addr, &key) {
                Some(v) if v == known => known, // it has heard from us already
                Some(v) => match wifi::connect(addr, &key).and_then(|mut l| offer(&mut l, APP)) {
                    Ok(sent) => {
                        journal::note(&format!("phone app {v}{}", if sent { ", update delivered" } else { "" }));
                        v
                    }
                    Err(e) => {
                        journal::note(&format!("phone app {v}, offering an update failed: {e}"));
                        String::new() // so that the next visit tries again
                    }
                },
                None if known.is_empty() => {
                    journal::note("the phone app does not tell its version, so it is older than 0.3.0");
                    OLD.into()
                }
                None => known,
            };
            *shared.app.lock().unwrap_or_else(|e| e.into_inner()) = app;
            shared.busy.store(false, Relaxed);
        });
    }
}

fn line(link: &mut impl Read) -> Result<String> {
    let (mut s, mut b) = (vec![], [0]);
    while s.len() < 200 {
        link.read_exact(&mut b)?;
        if b[0] == b'\n' {
            return Ok(String::from_utf8_lossy(&s).into_owned());
        }
        s.push(b[0]);
    }
    Err(Error::other("unexpected answer"))
}

/// Returns whether the phone wanted the app and has received it.
fn offer(link: &mut (impl Read + Write), apk: &[u8]) -> Result<bool> {
    link.write_all(format!("pc={VERSION} apk={}\n", apk.len()).as_bytes())?;
    link.flush()?;
    if !line(link)?.split(' ').any(|w| w == "want=1") {
        return Ok(false);
    }
    link.write_all(apk)?;
    link.flush()?;
    if line(link)? == "ok" { Ok(true) } else { Err(Error::other("unexpected answer")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Phone(Cursor<&'static [u8]>, Vec<u8>);
    impl Read for Phone {
        fn read(&mut self, b: &mut [u8]) -> Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Phone {
        fn write(&mut self, b: &[u8]) -> Result<usize> {
            self.1.extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_app_is_only_sent_when_wanted() {
        let meet = |says: &'static [u8]| {
            let mut p = Phone(Cursor::new(says), vec![]);
            (offer(&mut p, b"APK").ok(), String::from_utf8(p.1).unwrap())
        };
        let hello = format!("pc={VERSION} apk=3\n");
        assert_eq!(meet(b"app=9.9.9 want=0\n"), (Some(false), hello.clone()));
        assert_eq!(meet(b"app=0.1.0 want=1\nok\n"), (Some(true), format!("{hello}APK")));
        assert_eq!(meet(b"app=0.1.0 want=1\n"), (None, format!("{hello}APK")));
        assert_eq!(meet(b""), (None, hello));
    }
}
