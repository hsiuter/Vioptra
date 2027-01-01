//! Phone to virtual camera: opens the phone's lens only while an app uses the camera or someone
//! watches the preview, and reconnects by itself. `Control` is how a terminal or window steers it.
use crate::courier::Courier;
use crate::decode::{small_rgba, Codec, Decoder, Picture};
use crate::flow::Flow;
use crate::orient::{Turn, Turner};
use crate::{journal, pattern};
use crate::phone::{is_format_problem, Config, Device, Packet, Phone, Tools};
use crate::wifi::{self, same_model, Finder, Key, Paired};
use crate::{settings, AnyResult};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vioptra_ipc::{nv12_len, tick_ms, Producer};

/// Keeps the lens open across short gaps, such as an app switching resolution.
const IDLE: Duration = Duration::from_secs(5);
/// How long to wait for the phone to answer on the network.
const SEARCH: Duration = Duration::from_millis(400);

/// Which way to the phone may be used.
#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// The cable if there is one, else Wi-Fi.
    #[default]
    Auto,
    Usb,
    Wifi,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Options {
    pub way: Way,
    /// The model to use when there are several; empty for the first that is there.
    pub phone: String,
    pub camera: String,
    pub size: Option<(u32, u32)>,
    pub fps: u32,
    pub mbps: Option<u32>,
    pub gpu: bool,
    pub codec: Codec,
    pub turn: Turn,
}

impl Default for Options {
    fn default() -> Self {
        Self { way: Way::Auto, phone: String::new(), camera: "0".into(), size: None, fps: 30, mbps: None, gpu: true, codec: Codec::H264, turn: Turn::default() }
    }
}

impl Options {
    /// Follows what the app asked for unless a size was given.
    pub fn config(&self, asked_width: u32) -> Config {
        let (width, height) = self.size.unwrap_or(if asked_width > 1920 { (3840, 2160) } else { (1920, 1080) });
        self.with(Mode { width, height, fps: self.fps })
    }
    fn with(&self, m: Mode) -> Config {
        let usual = match (self.codec, m.width > 1920) {
            (Codec::H264, true) => 50,
            (Codec::H264, false) => 20,
            (Codec::Hevc, true) => 32,
            (Codec::Hevc, false) => 13,
        };
        let mbps = self.mbps.unwrap_or(usual);
        Config { camera: self.camera.clone(), width: m.width, height: m.height, fps: m.fps, mbps, codec: self.codec }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, serde::Serialize)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Mode {
    fn of(c: &Config) -> Self {
        Self { width: c.width, height: c.height, fps: c.fps }
    }
    /// The next best thing to try. Motion goes before 4K, which few apps use; 30 fps before 720p.
    fn lower(self) -> Option<Self> {
        match self {
            Mode { width: 1921.., fps, .. } => Some(Mode { width: 1920, height: 1080, fps }),
            Mode { fps: 31.., .. } => Some(Mode { fps: 30, ..self }),
            Mode { width: 1281.., fps, .. } => Some(Mode { width: 1280, height: 720, fps }),
            _ => None,
        }
    }
}

/// What turned out to work instead of a mode, for each phone and lens, until the program ends.
#[derive(Default)]
struct Lowered(HashMap<(String, String, Mode), Mode>);

impl Lowered {
    fn get(&self, phone: &str, camera: &str, wanted: Mode) -> Mode {
        self.0.get(&(phone.into(), camera.into(), wanted)).copied().unwrap_or(wanted)
    }
    /// After `tried` failed. False if nothing is left; then it starts over with what was wanted.
    fn next(&mut self, phone: &str, camera: &str, wanted: Mode, tried: Mode) -> bool {
        let key = (phone.into(), camera.into(), wanted);
        let lower = tried.lower();
        match lower {
            Some(m) => self.0.insert(key, m),
            None => self.0.remove(&key),
        };
        lower.is_some()
    }
}

struct Stats {
    since: Instant,
    last: Option<Instant>,
    packets: u32,
    pictures: u32,
    bytes: usize,
    work: Duration,
    worst_work: Duration,
    worst_gap: Duration,
}

impl Stats {
    fn new() -> Self {
        let z = Duration::ZERO;
        Self { since: Instant::now(), last: None, packets: 0, pictures: 0, bytes: 0, work: z, worst_work: z, worst_gap: z }
    }
    fn fps(&self) -> f64 {
        self.pictures as f64 / self.since.elapsed().as_secs_f64()
    }
    fn mbps(&self) -> f64 {
        self.bytes as f64 * 8e-6 / self.since.elapsed().as_secs_f64()
    }
    fn text(&self) -> String {
        let s = self.since.elapsed().as_secs_f64();
        format!(
            "{:5.1} fps in, {:5.1} fps out, {:4.1} Mb/s, decode+copy {:4.1} ms (worst {:4.1}), worst gap {:3} ms",
            self.packets as f64 / s, self.pictures as f64 / s, self.mbps(),
            self.work.as_secs_f64() * 1e3 / self.packets.max(1) as f64, self.worst_work.as_secs_f64() * 1e3,
            self.worst_gap.as_millis()
        )
    }
    fn restart(&mut self) {
        let last = self.last;
        *self = Self::new();
        self.last = last;
    }
}

/// What the streaming loop asks of its user.
trait Session {
    fn keep(&mut self) -> bool;
    fn show(&mut self, p: &Picture);
    /// Settings to send now, if any.
    fn change(&mut self) -> Option<String>;
    fn status(&mut self, s: String);
    fn info(&mut self, _lens: &str) {}
    fn stats(&mut self, s: &Stats);
    /// Wi-Fi is too slow for the wanted bitrate, or no longer.
    fn slow(&mut self, _is: bool) {}
    fn log(&mut self, s: &str);
}

/// Streams until `keep` says no or the connection breaks.
fn stream(phone: &Phone, cfg: &Config, set: &str, gpu: bool, every: Duration, on: &mut dyn Session) -> AnyResult<()> {
    let t = Instant::now();
    let mut s = phone.open(cfg, set)?;
    let mut dec = None;
    let mut flow = matches!(phone, Phone::Wifi(..)).then(|| Flow::new(cfg.mbps as f64));
    let (mut setup, mut first, mut stats) = (vec![], true, Stats::new());
    while on.keep() {
        if let Some(c) = on.change() {
            s.send(&c)?;
        }
        let mut data = match s.next_packet()? {
            Packet::Info(i) => {
                // Phone apps before 0.4.0 know only H.264 and do not mention it.
                let codec = if i.split(' ').any(|p| p == "codec=hevc") { Codec::Hevc } else { Codec::H264 };
                dec = Some(Decoder::new(codec, gpu)?);
                on.info(&i);
                on.log(&format!("lens: {i}"));
                if !i.contains("iso=") {
                    on.log("note: ISO, shutter, focus and white balance stay automatic at this frame rate on this phone; 30 fps allows setting them");
                }
                continue;
            }
            Packet::Status(s) => {
                on.status(s);
                continue;
            }
            Packet::Setup(d) => {
                setup = d;
                continue;
            }
            Packet::Frame(taken, d) => {
                if let Some((f, mbps)) = flow.as_mut().and_then(|f| f.picture(t.elapsed().as_secs_f64(), taken, d.len()).map(|r| (f, r))) {
                    s.send(&format!("bitrate={:.0}", mbps * 1e6))?;
                    on.slow(f.reduced());
                    on.log(&format!("bitrate now {mbps:.1} Mb/s"));
                }
                d
            }
        };
        let now = Instant::now();
        stats.packets += 1;
        stats.bytes += data.len();
        if let Some(l) = stats.last.replace(now) {
            stats.worst_gap = stats.worst_gap.max(now - l);
        }
        if !setup.is_empty() {
            setup.extend(data);
            data = std::mem::take(&mut setup);
        }
        let mut n = 0;
        let dec = dec.as_mut().ok_or("the phone sent a picture before saying what it is")?;
        dec.decode(&data, |p| {
            n += 1;
            on.show(p)
        })?;
        stats.pictures += n;
        let took = now.elapsed();
        stats.work += took;
        stats.worst_work = stats.worst_work.max(took);
        if first && n > 0 {
            first = false;
            on.log(&format!("first picture after {} ms, {} decoder, colour matrix {}", t.elapsed().as_millis(), if dec.on_gpu() { "GPU" } else { "CPU" }, dec.matrix()));
            stats = Stats::new();
        }
        if stats.since.elapsed() >= every {
            on.stats(&stats);
            stats.restart();
        }
    }
    Ok(())
}

/// Settings in force, newest value per control, so a reconnect restores them.
#[derive(Default)]
struct Kept(Vec<(String, String)>);

impl Kept {
    fn merge(&mut self, line: &str) {
        for (k, v) in line.split_whitespace().filter_map(|p| p.split_once('=')) {
            self.0.retain(|e| e.0 != k);
            self.0.push((k.into(), v.into()));
        }
    }
    fn line(&self) -> String {
        self.0.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    NoPhone,
    /// The phone is asking its owner to allow this computer.
    Unauthorized,
    /// Connected but not answering ADB.
    Offline,
    Idle,
    Opening,
    Live,
}

#[derive(Clone, Default, serde::Serialize)]
pub struct State {
    pub phase: Phase,
    pub paused: bool,
    /// Why the last attempt failed; empty while things work.
    pub error: String,
    pub phone: String,
    /// The phone was found over Wi-Fi rather than on a cable.
    pub wifi: bool,
    /// The version of the phone app, "old" before 0.3.0, or empty while unknown.
    pub app: String,
    /// The models that Wi-Fi can be used with; empty text for one not found since 0.4.0.
    pub paired: Vec<String>,
    /// Every phone there is to choose from: on a cable or paired.
    pub phones: Vec<String>,
    /// An app is reading the camera.
    pub in_use: bool,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub mbps: f64,
    /// This computer can decode HEVC.
    pub hevc: bool,
    /// The bitrate is lowered because Wi-Fi is slow.
    pub slow: bool,
    /// The phone cannot do the first, so the second is used.
    pub lowered: Option<(Mode, Mode)>,
    /// What the open lens can do and what the sensor uses, as the phone reports them.
    pub info: String,
    pub status: String,
}

/// A small RGBA copy of the newest picture.
#[derive(Default)]
struct Preview {
    seq: u64,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

const PREVIEW_W: u32 = 640;
const PREVIEW_EVERY: Duration = Duration::from_millis(50);

pub struct Control {
    options: Mutex<Options>,
    paired: Mutex<Vec<Paired>>,
    kept: Mutex<Kept>,
    pending: Mutex<Vec<String>>,
    state: Mutex<State>,
    preview: Mutex<Preview>,
    courier: Mutex<Courier>,
    watched: AtomicU64,
    paused: AtomicBool,
    stop: AtomicBool,
    log: Box<dyn Fn(&str) + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Control {
    pub fn new(options: Options, log: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self {
            options: Mutex::new(options), paired: Default::default(), kept: Default::default(), pending: Default::default(), state: Default::default(),
            preview: Default::default(), courier: Default::default(), watched: AtomicU64::new(0), paused: AtomicBool::new(false), stop: AtomicBool::new(false),
            log: Box::new(move |s| {
                journal::note(s);
                log(s)
            }),
        }
    }

    /// While paused, programs see a pause sign and the phone's camera is off.
    pub fn set_paused(&self, on: bool) {
        if self.paused.swap(on, Relaxed) != on {
            (self.log)(if on { "paused" } else { "resumed" });
        }
        self.update(|s| s.paused = on);
        if on {
            lock(&self.preview).rgba.clear();
        }
    }
    pub fn paused(&self) -> bool {
        self.paused.load(Relaxed)
    }

    /// The phone app was just installed from here, so it is as new as this program.
    pub fn app_installed(&self) {
        lock(&self.courier).installed();
    }

    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
    pub fn stopping(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn state(&self) -> State {
        State { app: lock(&self.courier).app(), ..lock(&self.state).clone() }
    }
    pub fn set_options(&self, o: Options) {
        *lock(&self.options) = o;
    }

    /// The phones to look for over Wi-Fi.
    pub fn set_paired(&self, list: Vec<Paired>) {
        self.update(|s| s.paired = list.iter().map(|p| p.name.clone()).collect());
        *lock(&self.paired) = list;
    }

    /// Changes the pairings, also on disk.
    pub fn edit_paired(&self, f: impl FnOnce(&mut Vec<Paired>)) -> AnyResult<()> {
        let mut list = lock(&self.paired).clone();
        f(&mut list);
        wifi::save(&list)?;
        self.set_paired(list);
        Ok(())
    }

    /// Applies `key=value` settings now, or when the camera next opens.
    pub fn set(&self, line: &str) {
        lock(&self.kept).merge(line);
        lock(&self.pending).push(line.into());
    }

    /// The newest preview as width, height (u32) and number (u64), little endian, then RGBA; empty
    /// if it is still number `seen`. Asking keeps the phone's camera on.
    pub fn preview(&self, seen: u64) -> Vec<u8> {
        self.watched.store(tick_ms(), Relaxed);
        let p = lock(&self.preview);
        if p.seq == seen || p.rgba.is_empty() {
            return vec![];
        }
        [&p.w.to_le_bytes()[..], &p.h.to_le_bytes(), &p.seq.to_le_bytes(), &p.rgba].concat()
    }

    fn watching(&self) -> bool {
        tick_ms().saturating_sub(self.watched.load(Relaxed)) < 1000
    }
    fn update(&self, f: impl FnOnce(&mut State)) {
        f(&mut lock(&self.state));
    }
    pub fn fail(&self, e: &str) {
        journal::note(&format!("error: {e}"));
        self.update(|s| s.error = e.into());
    }
}

struct Live<'a> {
    c: &'a Control,
    /// What the options ask for; the phone may have been asked for less.
    wanted: Config,
    /// How often the numbers were measured.
    measured: u32,
    /// The pairing in use, on Wi-Fi.
    key: Option<Key>,
    phone: String,
    p: &'a mut Producer,
    used: Instant,
    drawn: Option<Instant>,
    /// Reused for the next preview.
    spare: Vec<u8>,
    turner: Turner,
    /// Reused for pictures before turning.
    flat: Vec<u8>,
}

impl Session for Live<'_> {
    fn keep(&mut self) -> bool {
        let d = self.p.demand();
        if d.is_some() || self.c.watching() {
            self.used = Instant::now();
        }
        self.c.update(|s| s.in_use = d.is_some());
        let width = d.map_or(self.wanted.width, |d| d.width);
        let way = match lock(&self.c.options).way {
            Way::Auto => true,
            Way::Usb => self.key.is_none(),
            Way::Wifi => self.key.is_some(),
        };
        let paired = self.key.as_ref().is_none_or(|k| lock(&self.c.paired).iter().any(|p| p.key == *k));
        let chosen = lock(&self.c.options).phone.clone();
        let chosen = chosen.is_empty() || same_model(&chosen, &self.phone);
        way && paired && chosen && !self.c.paused() && !self.c.stopping() && self.used.elapsed() < IDLE && lock(&self.c.options).config(width) == self.wanted
    }
    fn show(&mut self, pic: &Picture) {
        if self.c.paused() {
            return; // not even one more picture
        }
        let draw = self.drawn.is_none_or(|t| self.c.watching() && t.elapsed() >= PREVIEW_EVERY);
        let (mut rgba, mut size) = (std::mem::take(&mut self.spare), (0, 0));
        let turn = lock(&self.c.options).turn;
        if !turn.none() {
            self.flat.resize(nv12_len(pic.w, pic.h), 0);
            pic.copy_to(&mut self.flat);
        }
        self.p.publish(pic.w, pic.h, |b| {
            if turn.none() {
                pic.copy_to(b);
            } else {
                self.turner.turn(&self.flat, b, pic.w as usize, pic.h as usize, turn);
            }
            if draw {
                size = small_rgba(b, pic.w, pic.h, PREVIEW_W, &mut rgba);
            }
        });
        if self.drawn.is_none() {
            self.c.update(|s| (s.phase, s.width, s.height, s.error) = (Phase::Live, pic.w, pic.h, String::new()));
        }
        if draw {
            self.drawn = Some(Instant::now());
            let mut p = lock(&self.c.preview);
            if self.c.paused() {
                return;
            }
            (p.w, p.h) = size;
            std::mem::swap(&mut p.rgba, &mut rgba);
            p.seq += 1;
        }
        self.spare = rgba;
    }
    fn change(&mut self) -> Option<String> {
        let all = std::mem::take(&mut *lock(&self.c.pending));
        (!all.is_empty()).then(|| {
            let mut k = Kept::default();
            all.iter().for_each(|l| k.merge(l));
            k.line()
        })
    }
    fn status(&mut self, s: String) {
        self.c.update(|t| t.status = s);
    }
    fn info(&mut self, lens: &str) {
        self.c.update(|t| t.info = lens.into());
    }
    fn stats(&mut self, s: &Stats) {
        self.c.update(|t| (t.fps, t.mbps) = (s.fps(), s.mbps()));
        self.measured += 1;
        if self.measured == 5 {
            self.log(&s.text()); // once it has settled
        }
    }
    fn slow(&mut self, is: bool) {
        self.c.update(|t| t.slow = is);
    }
    fn log(&mut self, s: &str) {
        (self.c.log)(s);
    }
}

/// Picks a phone and records what is connected.
fn find_phone<'a>(tools: &'a Tools, finder: &mut Finder, c: &Control) -> Option<Phone<'a>> {
    let devices = if lock(&c.options).way == Way::Wifi { vec![] } else { tools.devices().unwrap_or_default() };
    choose(tools, devices, finder, c)
}

fn choose<'a>(tools: &'a Tools, devices: Vec<Device>, finder: &mut Finder, c: &Control) -> Option<Phone<'a>> {
    let Options { way, phone: want, .. } = lock(&c.options).clone();
    let fits = |name: &str| want.is_empty() || same_model(name, &want);
    let list = if way == Way::Wifi { vec![] } else { devices };
    let cable = list.iter().find(|d| d.state == "device" && fits(&d.model));
    let all = lock(&c.paired).clone();
    let air = if cable.is_none() && way != Way::Usb {
        // One without a name may be the wanted one.
        let maybe: Vec<_> = all.iter().filter(|p| p.name.is_empty() || fits(&p.name)).cloned().collect();
        let keys: Vec<_> = maybe.iter().map(|p| p.key.clone()).collect();
        let found = finder.look(&keys, SEARCH);
        for (p, f) in maybe.iter().zip(&found) {
            if let (true, Some(f)) = (p.name.is_empty(), f) {
                let _ = c.edit_paired(|l| l.iter_mut().filter(|q| q.key == p.key).for_each(|q| q.name = f.model.clone()));
            }
        }
        keys.into_iter().zip(found).find_map(|(k, f)| f.filter(|f| fits(&f.model)).map(|f| (f, k)))
    } else {
        None
    };
    // A phone that has not allowed this computer yet does not tell its model.
    let shown = cable.or(list.iter().find(|d| d.model.is_empty() || fits(&d.model)));
    let mut phones: Vec<String> = lock(&c.paired).iter().map(|p| p.name.clone()).filter(|n| !n.is_empty()).collect();
    for d in list.iter().filter(|d| d.state == "device") {
        if !phones.iter().any(|p| same_model(p, &d.model)) {
            phones.push(d.model.clone());
        }
    }
    let phase = match shown.map(|d| d.state.as_str()) {
        _ if air.is_some() => Phase::Idle,
        Some("device") => Phase::Idle,
        Some("unauthorized") => Phase::Unauthorized,
        Some(_) => Phase::Offline,
        None => Phase::NoPhone,
    };
    let mut s = lock(&c.state);
    if s.phase != phase || s.wifi != air.is_some() {
        (c.log)(match phase {
            Phase::Unauthorized => "allow USB debugging on the phone's screen",
            Phase::Offline => "the phone is not answering; replug it",
            Phase::NoPhone => "waiting for a phone",
            _ if air.is_some() => "phone ready over Wi-Fi",
            _ => "phone ready",
        });
        s.error.clear();
    }
    s.phase = phase;
    s.wifi = air.is_some();
    s.phones = phones;
    if let Some((f, key)) = air {
        lock(&c.courier).visit(f.addr, &key);
        s.phone = f.model;
        return Some(Phone::Wifi(f.addr, key));
    }
    s.phone = shown.map(|d| if d.model.is_empty() { d.serial.clone() } else { d.model.clone() }).unwrap_or_default();
    let d = cable?;
    lock(&c.courier).visit_cable(tools, &d.serial);
    Some(Phone::Usb(tools, d.serial.clone()))
}

/// Runs until `Control::stop`.
pub fn run(c: &Control) -> AnyResult<()> {
    let tools = Tools::find()?;
    let (mut p, mut finder) = (Producer::create()?, Finder::default());
    let hevc = Codec::Hevc.works();
    c.update(|s| s.hevc = hevc);
    let mut looked: Option<Instant> = None;
    let mut lowered = Lowered::default();
    while !c.stopping() {
        let d = p.demand();
        c.update(|s| s.in_use = d.is_some());
        if c.paused() {
            if d.is_some() {
                p.publish(1920, 1080, |b| pattern::draw_pause(b, 1920, 1080));
            }
            // The window goes on showing which phones there are.
            if looked.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) {
                looked = Some(Instant::now());
                find_phone(&tools, &mut finder, c);
            }
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        let wanted = d.is_some() || c.watching();
        if !wanted && looked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        looked = Some(Instant::now());
        let phone = find_phone(&tools, &mut finder, c);
        let Some(phone) = phone.filter(|_| wanted) else {
            std::thread::sleep(Duration::from_millis(if wanted { 500 } else { 50 }));
            continue;
        };
        let options = lock(&c.options).clone();
        let wanted = options.config(d.map_or(0, |d| d.width));
        let name = c.state().phone;
        let (ask, mode) = (Mode::of(&wanted), lowered.get(&name, &wanted.camera, Mode::of(&wanted)));
        let codec = if hevc { options.codec } else { Codec::H264 };
        let cfg = Options { codec, ..options.clone() }.with(mode);
        (c.log)(&format!("opening camera {} at {}x{}, {} fps", cfg.camera, cfg.width, cfg.height, cfg.fps));
        c.update(|s| (s.phase, s.lowered) = (Phase::Opening, (mode != ask).then_some((ask, mode))));
        lock(&c.pending).clear();
        let set = lock(&c.kept).line();
        let key = if let Phone::Wifi(_, k) = &phone { Some(k.clone()) } else { None };
        let mut live = Live { c, wanted, measured: 0, key, phone: name.clone(), p: &mut p, used: Instant::now(), drawn: None, spare: vec![], turner: Turner::default(), flat: vec![] };
        let r = stream(&phone, &cfg, &set, options.gpu, Duration::from_secs(1), &mut live);
        c.update(|s| (s.phase, s.fps, s.slow, s.status) = (Phase::Idle, 0.0, false, String::new()));
        match r {
            Ok(()) => (c.log)("phone camera closed"),
            Err(e) if is_format_problem(&e.to_string()) => {
                (c.log)(&format!("the phone cannot do this: {e}"));
                if !lowered.next(&name, &cfg.camera, ask, mode) {
                    c.fail("the phone refused every size and frame rate");
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
            Err(e) => {
                (c.log)(&format!("lost the phone: {e}"));
                use std::io::ErrorKind::*;
                let kind = e.downcast_ref::<std::io::Error>().map(|e| e.kind());
                let silent = matches!(kind, Some(TimedOut | WouldBlock | ConnectionReset | ConnectionAborted | ConnectionRefused | UnexpectedEof));
                c.fail(&if silent { "the phone stopped answering".into() } else { e.to_string() });
                std::thread::sleep(Duration::from_millis(700));
            }
        }
    }
    Ok(())
}

/// Average Y, U and V of a picture, sampled sparsely.
fn average(p: &Picture, buf: &mut Vec<u8>) -> [f64; 3] {
    buf.resize(nv12_len(p.w, p.h), 0);
    p.copy_to(buf);
    let (y, uv) = buf.split_at(p.w as usize * p.h as usize);
    let mean = |it: &mut dyn Iterator<Item = &u8>| {
        let (s, n) = it.fold((0u64, 0u64), |(s, n), v| (s + *v as u64, n + 1));
        s as f64 / n.max(1) as f64
    };
    [mean(&mut y.iter().step_by(97)), mean(&mut uv.iter().step_by(94)), mean(&mut uv.iter().skip(1).step_by(94))]
}

struct Check {
    steps: std::vec::IntoIter<String>,
    each: Duration,
    now: String,
    since: Option<Instant>,
    next: Option<String>,
    status: String,
    mean: [f64; 3],
    buf: Vec<u8>,
}

impl Session for Check {
    fn keep(&mut self) -> bool {
        if self.since.is_none_or(|t| t.elapsed() < self.each) {
            return true;
        }
        let [y, u, v] = self.mean;
        println!("{:<28} Y {y:5.1} U {u:5.1} V {v:5.1} | {}", self.now, settings::describe(&self.status));
        let Some(s) = self.steps.next() else { return false };
        self.next = settings::parse(&s).map_err(|e| println!("{e}")).ok();
        self.now = s;
        self.since = Some(Instant::now());
        true
    }
    fn show(&mut self, p: &Picture) {
        self.since.get_or_insert_with(Instant::now);
        self.mean = average(p, &mut self.buf);
    }
    fn change(&mut self) -> Option<String> {
        self.next.take()
    }
    fn status(&mut self, s: String) {
        self.status = s;
    }
    fn stats(&mut self, s: &Stats) {
        println!("{}", s.text());
    }
    fn log(&mut self, s: &str) {
        println!("{s}");
    }
}

#[test]
fn the_chosen_phone_is_used() {
    let d = |serial: &str, state: &str, model: &str| Device { serial: serial.into(), state: state.into(), model: model.into() };
    let (tools, mut finder) = (Tools::new(Default::default()), Finder::default());
    let mut pick = |want: &str, devices: Vec<Device>| {
        let c = Control::new(Options { way: Way::Usb, phone: want.into(), ..Default::default() }, |_| {});
        c.set_paired(vec![]);
        let serial = match choose(&tools, devices, &mut finder, &c) {
            Some(Phone::Usb(_, s)) => s,
            _ => String::new(),
        };
        let s = c.state();
        (serial, s.phase, s.phones)
    };
    let two = || vec![d("1", "device", "SM-S9160"), d("2", "device", "Pixel-9")];
    let names = || vec!["SM-S9160".to_string(), "Pixel-9".into()];
    assert_eq!(pick("", two()), ("1".into(), Phase::Idle, names()));
    assert_eq!(pick("Pixel 9", two()), ("2".into(), Phase::Idle, names()));
    assert_eq!(pick("Xperia", two()), (String::new(), Phase::NoPhone, names()));
    // It may be the one that has not allowed this computer yet.
    assert_eq!(pick("Xperia", vec![d("3", "unauthorized", "")]), (String::new(), Phase::Unauthorized, vec![]));
}

#[test]
fn lower_modes_are_tried_and_remembered() {
    let m = |width, height, fps| Mode { width, height, fps };
    let (wanted, mut l, mut tried) = (m(3840, 2160, 60), Lowered::default(), vec![]);
    loop {
        tried.push(l.get("a", "0", wanted));
        if !l.next("a", "0", wanted, *tried.last().unwrap()) {
            break;
        }
    }
    assert_eq!(tried, [wanted, m(1920, 1080, 60), m(1920, 1080, 30), m(1280, 720, 30)]);
    assert_eq!(l.get("a", "0", wanted), wanted);
    assert!(l.next("a", "0", wanted, wanted));
    assert_eq!(l.get("a", "0", wanted), m(1920, 1080, 60));
    assert_eq!((l.get("b", "0", wanted), l.get("a", "1", wanted)), (wanted, wanted));
}

/// Measures the phone link alone, without the virtual camera, applying `steps` one after another.
/// Keeps no pictures.
pub fn check(o: &Options, paired: Vec<Paired>, steps: Vec<String>, seconds: f64) -> AnyResult<()> {
    let tools = Tools::find()?;
    let c = Control::new(o.clone(), |s| println!("{s}"));
    c.set_paired(paired);
    let mut finder = Finder::default();
    let phone = (0..10).find_map(|_| find_phone(&tools, &mut finder, &c)).ok_or("no usable phone")?;
    let cfg = o.config(0);
    let mut c = Check {
        steps: steps.into_iter(), each: Duration::from_secs_f64(seconds), now: "start (auto)".into(), since: None, next: None,
        status: String::new(), mean: [0.0; 3], buf: vec![],
    };
    stream(&phone, &cfg, "", o.gpu, Duration::from_secs(4), &mut c)
}
