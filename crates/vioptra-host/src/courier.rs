//! Learns the version of the phone app and tells it ours, so that both can say when the app is too
//! old. By USB it asks Android instead, so the app need not run. Runs beside the video, which never
//! waits for it.
use crate::phone::Tools;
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

#[derive(Clone, PartialEq)]
enum Place {
    Air(SocketAddr, Key),
    /// The serial number.
    Cable(String),
}

#[derive(Default)]
pub struct Courier {
    shared: Arc<Shared>,
    visited: Option<(Instant, Place)>,
}

impl Courier {
    pub fn app(&self) -> String {
        self.shared.app.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// After the app was installed from here.
    pub fn installed(&self) {
        *self.shared.app.lock().unwrap_or_else(|e| e.into_inner()) = VERSION.into();
    }

    /// Call whenever the phone is seen on the network.
    pub fn visit(&mut self, addr: SocketAddr, key: &Key) {
        let key = key.clone();
        self.ask(Place::Air(addr, key.clone()), move |known| match wifi::app_version(addr, &key) {
            Some(v) if v == known => known, // it has heard from us already
            Some(v) => match wifi::connect(addr, &key).and_then(|mut l| tell(&mut l)) {
                Ok(()) => {
                    journal::note(&format!("phone app {v}"));
                    v
                }
                Err(e) => {
                    journal::note(&format!("phone app {v}, telling it our version failed: {e}"));
                    String::new() // so that the next visit tries again
                }
            },
            None if known.is_empty() => {
                journal::note("the phone app does not tell its version, so it is older than 0.3.0");
                OLD.into()
            }
            None => known,
        });
    }

    /// Call whenever the phone is seen on a cable. Without the app there is nothing to update.
    pub fn visit_cable(&mut self, tools: &Tools, serial: &str) {
        let ask = tools.app_version(serial);
        self.ask(Place::Cable(serial.into()), move |known| {
            let v = ask().unwrap_or_default();
            if v != known {
                journal::note(&format!("phone app {}", if v.is_empty() { "not installed" } else { &v }));
            }
            v
        });
    }

    /// Runs `find`, which gets the version known so far, unless that was done here a moment ago.
    fn ask(&mut self, place: Place, find: impl FnOnce(String) -> String + Send + 'static) {
        let same = self.visited.as_ref().is_some_and(|v| v.1 == place);
        if self.shared.busy.load(Relaxed) || (same && self.visited.as_ref().is_some_and(|v| v.0.elapsed() < EVERY)) {
            return;
        }
        let known = if same { self.app() } else { String::new() };
        self.visited = Some((Instant::now(), place));
        self.shared.busy.store(true, Relaxed);
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let app = find(known);
            *shared.app.lock().unwrap_or_else(|e| e.into_inner()) = app;
            shared.busy.store(false, Relaxed);
        });
    }
}

fn tell(link: &mut (impl Read + Write)) -> Result<()> {
    link.write_all(format!("pc={VERSION}\n").as_bytes())?;
    link.flush()?;
    let mut b = [0; 3];
    link.read_exact(&mut b)?;
    if &b == b"ok\n" { Ok(()) } else { Err(Error::other("unexpected answer")) }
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
    fn the_phone_has_to_confirm() {
        let meet = |says: &'static [u8]| {
            let mut p = Phone(Cursor::new(says), vec![]);
            (tell(&mut p).is_ok(), String::from_utf8(p.1).unwrap())
        };
        let hello = format!("pc={VERSION}\n");
        assert_eq!(meet(b"ok\n"), (true, hello.clone()));
        assert_eq!(meet(b"no\n"), (false, hello.clone()));
        assert_eq!(meet(b""), (false, hello));
    }
}
