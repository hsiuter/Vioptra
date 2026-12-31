//! Phone to virtual camera: opens the phone's lens only while an app uses the camera or someone
//! watches the preview, and reconnects by itself. `Control` is how a terminal or window steers it.
use crate::decode::{small_rgba, Decoder, Picture};
use crate::phone::{Config, Packet, Stream, Tools};
use crate::{settings, AnyResult};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use vioptra_ipc::{nv12_len, tick_ms, Producer};

/// Keeps the lens open across short gaps, such as an app switching resolution.
const IDLE: Duration = Duration::from_secs(5);

#[derive(Clone, PartialEq, Debug)]
pub struct Options {
    pub camera: String,
    pub size: Option<(u32, u32)>,
    pub fps: u32,
    pub mbps: Option<u32>,
    pub gpu: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { camera: "0".into(), size: None, fps: 30, mbps: None, gpu: true }
    }
}

impl Options {
    /// Follows what the app asked for unless a size was given.
    pub fn config(&self, asked_width: u32) -> Config {
        let (width, height) = self.size.unwrap_or(if asked_width > 1920 { (3840, 2160) } else { (1920, 1080) });
        let mbps = self.mbps.unwrap_or(if width > 1920 { 50 } else { 20 });
        Config { camera: self.camera.clone(), width, height, fps: self.fps, mbps }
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
    fn text(&self) -> String {
        let s = self.since.elapsed().as_secs_f64();
        format!(
            "{:5.1} fps in, {:5.1} fps out, {:4.1} Mb/s, decode+copy {:4.1} ms (worst {:4.1}), worst gap {:3} ms",
            self.packets as f64 / s, self.pictures as f64 / s, self.bytes as f64 * 8e-6 / s,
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
    fn log(&mut self, s: &str);
}

/// Streams until `keep` says no or the connection breaks.
fn stream(tools: &Tools, serial: &str, cfg: &Config, set: &str, gpu: bool, every: Duration, on: &mut dyn Session) -> AnyResult<()> {
    let t = Instant::now();
    let mut s = Stream::open(tools, serial, cfg, set)?;
    let mut dec = Decoder::new(gpu)?;
    let (mut setup, mut first, mut stats) = (vec![], true, Stats::new());
    while on.keep() {
        if let Some(c) = on.change() {
            s.send(&c)?;
        }
        let mut data = match s.next_packet()? {
            Packet::Info(i) => {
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
            Packet::Frame(d) => d,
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
    /// Why the last attempt failed; empty while things work.
    pub error: String,
    pub phone: String,
    /// An app is reading the camera.
    pub in_use: bool,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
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
    kept: Mutex<Kept>,
    pending: Mutex<Vec<String>>,
    state: Mutex<State>,
    preview: Mutex<Preview>,
    watched: AtomicU64,
    stop: AtomicBool,
    log: Box<dyn Fn(&str) + Send + Sync>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Control {
    pub fn new(options: Options, log: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self {
            options: Mutex::new(options), kept: Default::default(), pending: Default::default(), state: Default::default(),
            preview: Default::default(), watched: AtomicU64::new(0), stop: AtomicBool::new(false), log: Box::new(log),
        }
    }

    pub fn stop(&self) {
        self.stop.store(true, Relaxed);
    }
    pub fn stopping(&self) -> bool {
        self.stop.load(Relaxed)
    }
    pub fn state(&self) -> State {
        lock(&self.state).clone()
    }
    pub fn set_options(&self, o: Options) {
        *lock(&self.options) = o;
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
        self.update(|s| s.error = e.into());
    }
}

struct Live<'a> {
    c: &'a Control,
    cfg: Config,
    p: &'a mut Producer,
    used: Instant,
    drawn: Option<Instant>,
    /// Reused for the next preview.
    spare: Vec<u8>,
}

impl Session for Live<'_> {
    fn keep(&mut self) -> bool {
        let d = self.p.demand();
        if d.is_some() || self.c.watching() {
            self.used = Instant::now();
        }
        self.c.update(|s| s.in_use = d.is_some());
        let width = d.map_or(self.cfg.width, |d| d.width);
        !self.c.stopping() && self.used.elapsed() < IDLE && lock(&self.c.options).config(width) == self.cfg
    }
    fn show(&mut self, pic: &Picture) {
        let draw = self.drawn.is_none_or(|t| self.c.watching() && t.elapsed() >= PREVIEW_EVERY);
        let (mut rgba, mut size) = (std::mem::take(&mut self.spare), (0, 0));
        self.p.publish(pic.w, pic.h, |b| {
            pic.copy_to(b);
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
        self.c.update(|t| t.fps = s.fps());
    }
    fn log(&mut self, s: &str) {
        (self.c.log)(s);
    }
}

/// Picks a phone and records what is connected.
fn find_phone(tools: &Tools, c: &Control) -> Option<String> {
    let list = tools.devices().unwrap_or_default();
    let ready = list.iter().find(|d| d.state == "device");
    let shown = ready.or(list.first());
    let phase = match shown.map(|d| d.state.as_str()) {
        Some("device") => Phase::Idle,
        Some("unauthorized") => Phase::Unauthorized,
        Some(_) => Phase::Offline,
        None => Phase::NoPhone,
    };
    let mut s = lock(&c.state);
    if s.phase != phase {
        (c.log)(match phase {
            Phase::Unauthorized => "allow USB debugging on the phone's screen",
            Phase::Offline => "the phone is not answering; replug it",
            Phase::NoPhone => "waiting for a phone with USB debugging on",
            _ => "phone ready",
        });
        s.error.clear();
    }
    s.phase = phase;
    s.phone = shown.map(|d| if d.model.is_empty() { d.serial.clone() } else { d.model.clone() }).unwrap_or_default();
    ready.map(|d| d.serial.clone())
}

/// Runs until `Control::stop`.
pub fn run(c: &Control) -> AnyResult<()> {
    let tools = Tools::find()?;
    let mut p = Producer::create()?;
    let mut looked: Option<Instant> = None;
    while !c.stopping() {
        let d = p.demand();
        c.update(|s| s.in_use = d.is_some());
        let wanted = d.is_some() || c.watching();
        if !wanted && looked.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        looked = Some(Instant::now());
        let serial = find_phone(&tools, c);
        let Some(serial) = serial.filter(|_| wanted) else {
            std::thread::sleep(Duration::from_millis(if wanted { 500 } else { 50 }));
            continue;
        };
        let cfg = lock(&c.options).config(d.map_or(0, |d| d.width));
        (c.log)(&format!("opening camera {} at {}x{}, {} fps", cfg.camera, cfg.width, cfg.height, cfg.fps));
        c.update(|s| s.phase = Phase::Opening);
        lock(&c.pending).clear();
        let set = lock(&c.kept).line();
        let gpu = lock(&c.options).gpu;
        let mut live = Live { c, cfg: cfg.clone(), p: &mut p, used: Instant::now(), drawn: None, spare: vec![] };
        let r = stream(&tools, &serial, &cfg, &set, gpu, Duration::from_secs(1), &mut live);
        c.update(|s| (s.phase, s.fps, s.status) = (Phase::Idle, 0.0, String::new()));
        match r {
            Ok(()) => (c.log)("phone camera closed"),
            Err(e) => {
                (c.log)(&format!("lost the phone: {e}"));
                c.fail(&e.to_string());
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

/// Measures the phone link alone, without the virtual camera, applying `steps` one after another.
/// Keeps no pictures.
pub fn check(o: &Options, steps: Vec<String>, seconds: f64) -> AnyResult<()> {
    let tools = Tools::find()?;
    let serial = tools.devices()?.into_iter().find(|d| d.state == "device").ok_or("no usable phone")?.serial;
    let cfg = o.config(0);
    let mut c = Check {
        steps: steps.into_iter(), each: Duration::from_secs_f64(seconds), now: "start (auto)".into(), since: None, next: None,
        status: String::new(), mean: [0.0; 3], buf: vec![],
    };
    stream(&tools, &serial, &cfg, "", o.gpu, Duration::from_secs(4), &mut c)
}
