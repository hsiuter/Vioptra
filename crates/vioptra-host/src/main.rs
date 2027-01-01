
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
use vioptra_host::measure::{open_device, open_dll, Reader};
use vioptra_host::decode::Codec;
use vioptra_host::live::Way;
use vioptra_host::phone::Tools;
use vioptra_host::{live, pattern, settings, setup, wifi, AnyResult};
use vioptra_ipc::{tick_ms, Producer, CAMERA_NAME};

const HELP: &str = "\
vioptra install                 register the camera DLL (administrator)
vioptra uninstall               remove it (administrator)
vioptra run [options]           show the camera and feed it a test pattern until Ctrl+C
    --size 1920x1080 --fps 60 --seconds N
    --flap                   go silent for 5 s out of every 13, like an unplugged phone
vioptra phone [options]         show the camera and feed it from an Android phone
    --size 3840x2160 --fps 30 --mbps 20 --camera 0 --hevc --cpu --seconds N
    --set \"iso 400, shutter 1/100\"   starting settings; more can be typed while it runs
    --phone MODEL            which one, if there are several
    --usb | --wifi           use only this way; otherwise the cable if there is one
    --check                  only measure the phone link, N seconds per --set (default 6)
vioptra app                     put the Wi-Fi app on the phone that is plugged in
vioptra pair                    show the code for the phone app to scan, for Wi-Fi
vioptra probe [N]               read the installed camera like an app and measure its (first N) formats
vioptra selftest                test the freshly built DLL inside this process";

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> AnyResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    vioptra_host::init()?;
    match args.first().map(String::as_str) {
        Some("install") => setup::install(),
        Some("uninstall") => setup::uninstall(),
        Some("run") => camera(&args[1..]),
        Some("phone") => phone(&args[1..]),
        Some("app") => Ok(Tools::find()?.install_app("")?),
        Some("pair") => pair(),
        Some("probe") => probe(args.get(1).map_or(Ok(usize::MAX), |n| n.parse())?),
        Some("selftest") => selftest(),
        _ => {
            println!("{HELP}");
            Ok(())
        }
    }
}

struct Feed {
    w: u32,
    h: u32,
    fps: u32,
    flap: bool,
}

impl Feed {
    fn run(&self, stop: impl Fn() -> bool) -> AnyResult<()> {
        let mut p = Producer::create()?;
        let step = Duration::from_secs(1) / self.fps;
        let (start, mut due, mut seen) = (Instant::now(), Instant::now(), None);
        while !stop() {
            let quiet = self.flap && start.elapsed().as_secs() % 13 >= 8;
            if !quiet {
                p.publish(self.w, self.h, |b| pattern::draw(b, self.w as usize, self.h as usize, tick_ms()));
            }
            let d = p.demand();
            if d != seen {
                match d {
                    Some(d) => println!("in use: {}x{}@{}", d.width, d.height, d.fps),
                    None => println!("idle"),
                }
                seen = d;
            }
            due += step;
            match due.checked_duration_since(Instant::now()) {
                Some(t) => std::thread::sleep(t),
                None => due = Instant::now(),
            }
        }
        Ok(())
    }
}

fn camera(args: &[String]) -> AnyResult<()> {
    let mut feed = Feed { w: 1920, h: 1080, fps: 60, flap: false };
    let mut seconds = u64::MAX;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--size" => {
                let (w, h) = value()?.split_once('x').ok_or("--size looks like 1920x1080")?;
                (feed.w, feed.h) = (w.parse()?, h.parse()?);
            }
            "--fps" => feed.fps = value()?.parse::<u32>()?.clamp(1, 240),
            "--seconds" => seconds = value()?.parse()?,
            "--flap" => feed.flap = true,
            _ => return Err(format!("unknown option {a}\n{HELP}").into()),
        }
    }
    with_camera(seconds, |stop| feed.run(stop))
}

fn with_camera(seconds: u64, body: impl FnOnce(&dyn Fn() -> bool) -> AnyResult<()>) -> AnyResult<()> {
    vioptra_host::with_camera(|| {
        println!("camera \"{CAMERA_NAME}\" is on; Ctrl+C to stop");
        let start = Instant::now();
        body(&|| start.elapsed().as_secs() >= seconds)
    })
}

fn phone(args: &[String]) -> AnyResult<()> {
    let mut o = live::Options::default();
    let mut set = vec![];
    let (mut seconds, mut check) = (None::<f64>, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--size" => {
                let (w, h) = value()?.split_once('x').ok_or("--size looks like 1920x1080")?;
                o.size = Some((w.parse()?, h.parse()?));
            }
            "--fps" => o.fps = value()?.parse::<u32>()?.clamp(1, 120),
            "--mbps" => o.mbps = Some(value()?.parse::<u32>()?.clamp(1, 200)),
            "--phone" => o.phone = value()?.clone(),
            "--camera" => o.camera = value()?.clone(),
            "--seconds" => seconds = Some(value()?.parse()?),
            "--set" => set.push(value()?.clone()),
            "--hevc" => o.codec = Codec::Hevc,
            "--cpu" => o.gpu = false,
            "--usb" => o.way = Way::Usb,
            "--wifi" => o.way = Way::Wifi,
            "--check" => check = true,
            _ => return Err(format!("unknown option {a}\n{HELP}").into()),
        }
    }
    if check {
        return live::check(&o, wifi::load(), set, seconds.unwrap_or(6.0));
    }
    let c = Arc::new(live::Control::new(o, |s| println!("{s}")));
    c.set_paired(wifi::load());
    for s in &set {
        c.set(&settings::parse(s)?);
    }
    println!("the phone's camera turns on when an app opens {CAMERA_NAME}; type settings here:\n{}", settings::HELP);
    let typed = c.clone();
    std::thread::spawn(move || {
        for l in std::io::stdin().lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()) {
            if let "pause" | "resume" = l.trim() {
                typed.set_paused(l.trim() == "pause");
                continue;
            }
            if l.trim() != "show" {
                match settings::parse(&l) {
                    Ok(s) => typed.set(&s),
                    Err(e) => {
                        println!("{e}");
                        continue;
                    }
                }
                std::thread::sleep(Duration::from_millis(1100)); // until the sensor reports the change
            }
            if !typed.state().app.is_empty() {
                println!("phone app: {}", typed.state().app);
            }
            match typed.state().status.as_str() {
                "" => println!("the phone's camera is off; settings are kept for when it opens"),
                s => println!("{}", settings::describe(s)),
            }
        }
    });
    if let Some(s) = seconds {
        let c = c.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(s));
            c.stop();
        });
    }
    with_camera(u64::MAX, |_| live::run(&c))
}

fn pair() -> AnyResult<()> {
    let key = wifi::Key::new()?;
    let q = qrcodegen::QrCode::encode_text(&key.code(), qrcodegen::QrCodeEcc::Medium)?;
    for y in (-2..q.size() + 2).step_by(2) {
        let dark = |x, y| (0..q.size()).contains(&y) && q.get_module(x, y);
        println!("{}", (-2..q.size() + 2).map(|x| match (dark(x, y), dark(x, y + 1)) {
            (false, false) => '█',
            (false, true) => '▀',
            (true, false) => '▄',
            (true, true) => ' ',
        }).collect::<String>());
    }
    println!("{}\nscan this in the Vioptra app; waiting 5 minutes", key.code());
    let start = Instant::now();
    let f = wifi::pair(&key, || start.elapsed().as_secs() < 300).ok_or("no phone scanned the code")?;
    let mut list = wifi::load();
    wifi::add(&mut list, wifi::Paired { key, name: f.model.clone() });
    wifi::save(&list)?;
    println!("paired with {}", f.model);
    Ok(())
}

fn probe(formats: usize) -> AnyResult<()> {
    let source = open_device()?.ok_or("camera not found; is `vioptra run` active?")?;
    let reader = Reader::new(source)?;
    for t in reader.formats().iter().take(formats) {
        println!("{}", reader.measure(t, Duration::from_secs(4))?);
    }
    Ok(())
}

fn selftest() -> AnyResult<()> {
    let dll = setup::built_dll()?;
    let time = Duration::from_millis(1200);
    let mut bad = vec![];

    println!("-- no producer: standby picture");
    let reader = Reader::new(open_dll(&dll)?)?;
    let formats = reader.formats();
    let r = reader.measure(&formats[0], time)?;
    println!("{r}");
    if r.live != 0 || (r.fps - 30.0).abs() > 2.0 {
        bad.push("standby");
    }

    println!("-- producer 1920x1080@60 appears while the camera is open");
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let feeder = std::thread::spawn(move || {
        Feed { w: 1920, h: 1080, fps: 60, flap: false }.run(|| s2.load(Relaxed)).map_err(|e| e.to_string())
    });
    std::thread::sleep(Duration::from_millis(300)); // the first measurement starts with a warm-up
    for t in &formats {
        let r = reader.measure(t, time)?;
        println!("{r}");
        let want: f64 = r.format.rsplit('@').next().unwrap_or("0").parse()?;
        if (r.fps - want).abs() > want * 0.05 || r.live != r.frames {
            bad.push("live");
        }
    }

    println!("-- producer stops: back to standby without losing the camera");
    stop.store(true, Relaxed);
    feeder.join().map_err(|_| "feeder panicked")??;
    std::thread::sleep(Duration::from_millis(1200));
    let r = reader.measure(&formats[0], time)?;
    println!("{r}");
    if r.live != 0 {
        bad.push("recovery");
    }
    if bad.is_empty() {
        println!("selftest passed");
        Ok(())
    } else {
        Err(format!("selftest failed: {bad:?}").into())
    }
}
