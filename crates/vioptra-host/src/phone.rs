//! Talks to the phone and exchanges video and settings over one connection. By USB it starts our
//! camera program there over ADB, sent each time so that versions match; by Wi-Fi it uses the app.
use crate::decode::Codec;
use crate::journal;
use crate::wifi::{self, Key};
use std::io::{BufRead, BufReader, Error, Read, Result, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

const REMOTE: &str = "/data/local/tmp/vioptra-server.jar";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SERVER: &[u8] = include_bytes!(env!("VIOPTRA_SERVER"));
const APP: &[u8] = include_bytes!(env!("VIOPTRA_APP"));
const MAX_PACKET: usize = 32 << 20;

pub struct Tools {
    dir: PathBuf,
    jar: PathBuf,
}

fn command(exe: PathBuf) -> Command {
    let mut c = Command::new(exe);
    c.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    c
}

impl Tools {
    /// Prefers the adb shipped next to this program, then one on PATH.
    pub fn find() -> Result<Self> {
        let own = std::env::current_exe()?.with_file_name("adb");
        let dir = std::iter::once(own)
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()))
            .find(|d| d.join("adb.exe").exists())
            .ok_or(Error::other("adb not found"))?;
        let tools = Self::new(dir);
        // The daemon would inherit our pipes and keep them open, so start it without any.
        command(tools.dir.join("adb.exe")).arg("start-server").stdout(Stdio::null()).stderr(Stdio::null()).status()?;
        Ok(tools)
    }

    /// Each has its own file, as it deletes that when it is done.
    pub(crate) fn new(dir: PathBuf) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("vioptra-server-{}-{}.jar", std::process::id(), NEXT.fetch_add(1, Relaxed));
        Self { dir, jar: std::env::temp_dir().join(name) }
    }

    /// The program for the phone, as a file. Written again if something cleaned it away, since
    /// Vioptra may run for weeks.
    fn server(&self) -> Result<&Path> {
        if !std::fs::metadata(&self.jar).is_ok_and(|m| m.len() == SERVER.len() as u64) {
            std::fs::write(&self.jar, SERVER)?;
        }
        Ok(&self.jar)
    }

    fn adb(&self, serial: &str) -> Command {
        let mut c = command(self.dir.join("adb.exe"));
        c.args(["-s", serial]);
        c
    }

    fn adb_run(&self, serial: &str, args: &[&str]) -> Result<String> {
        let o = self.adb(serial).args(args).output()?;
        if !o.status.success() {
            return Err(Error::other(format!("adb {}: {}", args[0], String::from_utf8_lossy(&o.stderr).trim())));
        }
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    /// Puts the Wi-Fi app on the phone that is plugged in, or updates it; on `want` if there are several.
    pub fn install_app(&self, want: &str) -> Result<()> {
        let ready: Vec<_> = self.devices()?.into_iter().filter(|d| d.state == "device").collect();
        let ready = ready.iter().find(|d| wifi::same_model(&d.model, want)).or(ready.first()).ok_or(Error::other("no phone on USB"))?;
        let apk = self.jar.with_extension("apk");
        std::fs::write(&apk, APP)?;
        let r = self.adb_run(&ready.serial, &["install", "-r", &apk.to_string_lossy()]);
        let _ = std::fs::remove_file(&apk);
        r.map(|_| ())
    }

    /// Finds the version of the installed phone app when called; None without the app.
    pub fn app_version(&self, serial: &str) -> impl FnOnce() -> Option<String> + Send + 'static {
        let mut c = self.adb(serial);
        c.args(["shell", "dumpsys", "package", "dev.vioptra.app"]);
        move || version_name(&String::from_utf8_lossy(&c.output().ok()?.stdout))
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let o = command(self.dir.join("adb.exe")).args(["devices", "-l"]).output()?;
        let list = parse_devices(&String::from_utf8_lossy(&o.stdout));
        list.iter().for_each(|d| journal::hide(&d.serial, "<phone>"));
        Ok(list)
    }
}

impl Drop for Tools {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.jar);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub serial: String,
    /// "device" when usable.
    pub state: String,
    pub model: String,
}

fn version_name(dump: &str) -> Option<String> {
    let v = dump.lines().find_map(|l| l.trim().strip_prefix("versionName="))?;
    wifi::is_version(v).then(|| v.into())
}

fn parse_devices(text: &str) -> Vec<Device> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let (serial, state) = (w.next()?.to_string(), w.next()?.to_string());
            let model = w.find_map(|p| p.strip_prefix("model:")).unwrap_or_default().replace('_', "-");
            Some(Device { serial, state, model })
        })
        .collect()
}

#[derive(Clone, PartialEq, Debug)]
pub struct Config {
    pub camera: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub mbps: u32,
    /// What to ask for; the phone says in its first packet what it uses.
    pub codec: Codec,
}

impl Config {
    fn args(&self) -> Vec<String> {
        let mut v = vec![
            format!("camera={}", self.camera),
            format!("width={}", self.width),
            format!("height={}", self.height),
            format!("fps={}", self.fps),
            format!("bitrate={}", self.mbps * 1_000_000),
        ];
        if self.codec == Codec::Hevc {
            v.push("codec=hevc".into());
        }
        v
    }
}

/// Whether the phone failed because of the size or frame rate, so that a lower one may work.
pub fn is_format_problem(error: &str) -> bool {
    // The rest is how the phone app of 0.2.0 and earlier says it.
    error.starts_with("unsupported format: ")
        || error == "the camera rejected this size and frame rate"
        || error.starts_with("camera setup: java.lang.IllegalArgumentException")
        || error.contains("does not support high speed video")
        || (error.starts_with("camera ") && error.contains(" cannot do "))
}

#[derive(Debug, PartialEq)]
pub enum Packet {
    /// What the lens can do, once at the start.
    Info(String),
    /// Decoder parameters, to be fed together with the next frame.
    Setup(Vec<u8>),
    /// When it was taken, in seconds on the phone's clock, and the encoded picture.
    Frame(f64, Vec<u8>),
    /// The settings the sensor really used, twice a second.
    Status(String),
}

pub fn read_packet(r: &mut impl Read) -> Result<Packet> {
    let mut h = [0u8; 12];
    r.read_exact(&mut h)?;
    let len = u32::from_be_bytes([h[8], h[9], h[10], h[11]]) as usize;
    if len == 0 || len > MAX_PACKET {
        return Err(Error::other(format!("bad packet length {len}")));
    }
    let mut data = vec![0; len];
    r.read_exact(&mut data)?;
    let text = |d: Vec<u8>| String::from_utf8_lossy(&d).into_owned();
    match h[0] {
        0 => Ok(Packet::Info(text(data))),
        1 => Ok(Packet::Setup(data)),
        2 => Ok(Packet::Frame((u64::from_be_bytes(std::array::from_fn(|i| h[i])) & 0xFF_FFFF_FFFF_FFFF) as f64 * 1e-6, data)),
        3 => Ok(Packet::Status(text(data))),
        4 => Err(Error::other(text(data))), // why the phone gives up
        t => Err(Error::other(format!("unknown packet type {t}"))),
    }
}

/// A phone that can be opened.
pub enum Phone<'a> {
    Usb(&'a Tools, String),
    Wifi(SocketAddr, Key),
}

trait Link: Read + Write {}
impl<T: Read + Write> Link for T {}

/// The program running on the phone and the port that leads to it. Dropped after the connection.
struct Usb<'a> {
    tools: &'a Tools,
    serial: String,
    port: u16,
    server: Option<Child>,
}

pub struct Stream<'a> {
    link: Box<dyn Link>,
    /// When the phone last heard from us; only Wi-Fi needs such signs of life.
    beat: Option<Instant>,
    _usb: Option<Usb<'a>>,
}

fn greeted(link: &mut impl Read) -> Result<()> {
    let mut hello = [0; 5];
    link.read_exact(&mut hello)?;
    if &hello == b"VIOP1" { Ok(()) } else { Err(Error::other("the phone app and this program do not fit together; update both")) }
}

impl<'a> Phone<'a> {
    pub fn open(&self, cfg: &Config, settings: &str) -> Result<Stream<'a>> {
        match self {
            Phone::Usb(tools, serial) => Stream::usb(tools, serial, cfg, settings),
            Phone::Wifi(addr, key) => {
                let mut link = wifi::connect(*addr, key)?;
                link.write_all(format!("{} {settings}\n", cfg.args().join(" ")).as_bytes())?;
                link.flush()?;
                greeted(&mut link)?;
                Ok(Stream { link: Box::new(link), beat: Some(Instant::now()), _usb: None })
            }
        }
    }
}

impl<'a> Stream<'a> {
    fn usb(tools: &'a Tools, serial: &str, cfg: &Config, settings: &str) -> Result<Self> {
        tools.adb_run(serial, &["push", &tools.server()?.to_string_lossy(), REMOTE])?;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let scid = (nanos ^ std::process::id() << 12) & 0x7FFF_FFFF;
        let port = tools.adb_run(serial, &["forward", "tcp:0", &format!("localabstract:vioptra_{scid:08x}")])?;
        let port = port.parse().map_err(|_| Error::other(format!("adb forward returned {port:?}")))?;
        // From here on Drop cleans up whatever was started.
        let mut usb = Usb { tools, serial: serial.into(), port, server: None };
        let mut child = tools.adb(serial)
            .args(["shell", &format!("CLASSPATH={REMOTE}"), "app_process", "/", "vioptra.Server"])
            .arg(format!("socket=vioptra_{scid:08x}"))
            .args(cfg.args())
            .args(settings.split_whitespace())
            .arg("2>&1") // for the phone's shell
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                for l in BufReader::new(out).lines().map_while(Result::ok) {
                    println!("[phone] {}", l.trim());
                    journal::note(&format!("[phone] {}", l.trim()));
                }
            });
        }
        usb.server = Some(child);
        // adb accepts at once; the server is ready when its greeting byte arrives.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if usb.server.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(Some(_)))) {
                return Err(Error::other("the phone refused to start the camera"));
            }
            let mut sock = TcpStream::connect(("127.0.0.1", port))?;
            sock.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut first = [0];
            if sock.peek(&mut first).is_ok_and(|n| n == 1) {
                greeted(&mut sock)?;
                sock.set_nodelay(true)?;
                sock.set_read_timeout(Some(Duration::from_secs(3)))?;
                return Ok(Self { link: Box::new(sock), beat: None, _usb: Some(usb) });
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(Error::other("the phone's camera server did not answer"))
    }

    pub fn send(&mut self, settings: &str) -> Result<()> {
        self.beat = self.beat.map(|_| Instant::now());
        self.link.write_all(format!("{settings}\n").as_bytes())?;
        self.link.flush()
    }

    pub fn next_packet(&mut self) -> Result<Packet> {
        if self.beat.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) {
            self.send("")?;
        }
        read_packet(&mut self.link)
    }
}

impl Drop for Usb<'_> {
    fn drop(&mut self) {
        if let Some(mut c) = self.server.take() {
            // Losing its socket makes the server release the camera and exit by itself.
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(2) && matches!(c.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = self.tools.adb_run(&self.serial, &["forward", "--remove", &format!("tcp:{}", self.port)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_parsed() {
        let packet = |t: u8, len: u32, d: &[u8]| [&[t, 0, 0, 0, 0, 0, 0, 9][..], &len.to_be_bytes(), d].concat();
        let b = [packet(0, 1, b"a"), packet(1, 2, &[1, 2]), packet(2, 1, &[7]), packet(3, 1, b"b")].concat();
        let r = &mut &b[..];
        assert_eq!(read_packet(r).unwrap(), Packet::Info("a".into()));
        assert_eq!(read_packet(r).unwrap(), Packet::Setup(vec![1, 2]));
        assert_eq!(read_packet(r).unwrap(), Packet::Frame(9e-6, vec![7]));
        assert_eq!(read_packet(r).unwrap(), Packet::Status("b".into()));
        assert!(read_packet(r).is_err());
        assert!(read_packet(&mut &packet(9, 1, &[0])[..]).is_err());
        assert!(read_packet(&mut &packet(2, 0xFF00_0000, &[])[..]).is_err());
    }

    #[test]
    fn format_problems_are_told_apart() {
        for e in ["unsupported format: camera 0 cannot do 3840x2160 at 60 fps", "camera 1 cannot do 1920x1080 at 60 fps", "the camera rejected this size and frame rate"] {
            assert!(is_format_problem(e), "{e}");
        }
        for e in ["another app is using the camera", "camera error 4", "camera setup: java.lang.IllegalStateException: closed", "the phone stopped answering"] {
            assert!(!is_format_problem(e), "{e}");
        }
    }

    #[test]
    fn the_server_file_survives_other_users_and_cleaning() {
        let (a, b) = (Tools::new(PathBuf::new()), Tools::new(PathBuf::new()));
        let file = a.server().unwrap().to_path_buf();
        b.server().unwrap();
        drop(b);
        assert!(file.exists());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(std::fs::read(a.server().unwrap()).unwrap(), SERVER);
        drop(a);
        assert!(!file.exists());
    }

    #[test]
    fn app_version_is_found() {
        let dump = "Packages:\n  Package [dev.vioptra.app] (1):\n    versionCode=3 minSdk=31\r\n    versionName=0.3.0\r\n";
        assert_eq!(version_name(dump).as_deref(), Some("0.3.0"));
        assert_eq!(version_name("Unable to find package: dev.vioptra.app"), None);
    }

    #[test]
    fn device_list_is_parsed() {
        let d = parse_devices("List of devices attached\nABC   device product:x model:SM_S9160 device:dm2q\r\nXYZ  unauthorized transport_id:1\r\n\r\n");
        let one = |serial: &str, state: &str, model: &str| Device { serial: serial.into(), state: state.into(), model: model.into() };
        assert_eq!(d, [one("ABC", "device", "SM-S9160"), one("XYZ", "unauthorized", "")]);
    }
}
