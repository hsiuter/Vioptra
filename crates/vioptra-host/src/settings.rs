//! Camera settings as people type them ("shutter 1/100", "focus 20cm") and as the phone wants them.

pub const HELP: &str = "\
iso 50..3200 | auto        shutter 1/100 | 10ms | auto     ev -2..2 (automatic exposure only)
focus 20cm | inf | auto    wb 5000 | lock | auto           zoom 0.6..10     torch on | off
point 0.5/0.3 | off        focus on this spot of the unturned picture, 0/0 = top left
auto = everything automatic                                show = what the camera uses now";

/// Turns one or more comma-separated commands into the phone's `key=value` line.
pub fn parse(text: &str) -> Result<String, String> {
    text.split(',').map(one).collect::<Result<Vec<_>, _>>().map(|v| v.join(" "))
}

fn one(text: &str) -> Result<String, String> {
    let t = text.trim().to_lowercase();
    let (key, value) = t.split_once([' ', '=']).map_or((t.as_str(), ""), |(k, v)| (k, v.trim()));
    let bad = || format!("cannot read \"{}\"; try:\n{HELP}", text.trim());
    let number = |v: &str| v.parse::<f64>().ok().filter(|n| n.is_finite());
    let positive = |v: &str| number(v).filter(|n| *n > 0.0);
    let value = match (key, value) {
        ("auto", "") => return Ok("iso=auto shutter=auto focus=auto point=off wb=auto ev=auto".into()),
        ("iso" | "shutter" | "focus" | "wb" | "ev", "auto") | ("wb", "lock") => value.to_string(),
        ("iso", v) => positive(v).ok_or_else(bad)?.round().to_string(),
        ("shutter", v) => {
            let seconds = match (v.split_once('/'), v.strip_suffix("ms")) {
                (Some((a, b)), _) => positive(a).zip(positive(b)).map(|(a, b)| a / b),
                (_, Some(ms)) => positive(ms.trim()).map(|n| n / 1000.0),
                _ => None,
            };
            (seconds.ok_or_else(bad)? * 1e9).round().to_string()
        }
        // The lens counts in dioptres: 1 / metres, 0 = infinity.
        ("focus", "inf") => "0".into(),
        ("focus", v) => {
            let m = match (v.strip_suffix("cm"), v.strip_suffix('m')) {
                (Some(cm), _) => positive(cm.trim()).map(|n| n / 100.0),
                (_, Some(m)) => positive(m.trim()),
                _ => None,
            };
            format!("{:.3}", 1.0 / m.ok_or_else(bad)?)
        }
        ("wb", v) => positive(v.trim_end_matches('k')).ok_or_else(bad)?.round().to_string(),
        ("ev", v) => number(v).ok_or_else(bad)?.to_string(),
        ("zoom", v) => positive(v.trim_end_matches('x')).ok_or_else(bad)?.to_string(),
        ("point", v) if is_point(v) => v.into(),
        ("torch", "on") => "1".into(),
        ("torch", "off") => "0".into(),
        _ => return Err(bad()),
    };
    Ok(format!("{key}={value}"))
}

/// "off", or how far right and down in the lens's own picture, from 0 to 1.
fn is_point(v: &str) -> bool {
    let part = |s: &str| s.parse::<f64>().is_ok_and(|n| (0.0..=1.0).contains(&n));
    v == "off" || v.split_once('/').is_some_and(|(x, y)| part(x) && part(y))
}

/// Whether a raw `key=value` from the window may be sent to the phone.
pub fn valid(key: &str, value: &str) -> bool {
    let number = value.parse::<f64>().is_ok_and(|n| n.is_finite());
    match key {
        "iso" | "shutter" | "focus" | "ev" | "zoom" => value == "auto" || number,
        "wb" => value == "auto" || value == "lock" || number,
        "point" => is_point(value),
        "torch" => value == "0" || value == "1",
        _ => false,
    }
}

fn get<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|p| p.split_once('=').filter(|(k, _)| *k == key)).map(|(_, v)| v)
}

/// The phone's status line in words.
pub fn describe(status: &str) -> String {
    let num = |k| get(status, k).and_then(|v| v.parse::<f64>().ok());
    let mode = |k, manual| if get(status, k) == Some(manual) { "manual" } else { "auto" };
    let shutter = num("shutter_ns").filter(|n| *n > 0.0).map_or("?".into(), |n| format!("1/{:.0}", 1e9 / n));
    let focus = match num("focus") {
        Some(d) if d <= 0.101 => "inf".into(),
        Some(d) => format!("{:.0}cm", 100.0 / d),
        None => "?".into(),
    };
    format!(
        "iso {} shutter {} ({}) | focus {} ({}) | white balance {} (gains {}) | zoom {}",
        get(status, "iso").unwrap_or("?"), shutter, mode("ae", "0"), focus, mode("af", "0"),
        mode("awb", "0"), get(status, "gains").unwrap_or("?"), get(status, "zoom").unwrap_or("?")
    )
}

#[test]
fn raw_settings_are_checked() {
    assert!(valid("iso", "400") && valid("wb", "lock") && valid("ev", "-1.5") && valid("torch", "1") && valid("point", "0.5/1") && valid("point", "off"));
    for (k, v) in [("iso", "4 x=1"), ("iso", "inf"), ("iso", "1\n"), ("camera", "1"), ("torch", "auto"), ("focus", ""), ("point", "1.1/0"), ("point", "0.5"), ("point", "0.5/0 x=1")] {
        assert!(!valid(k, v), "{k}={v}");
    }
}

#[test]
fn commands_become_settings() {
    for (typed, sent) in [
        ("iso 400", "iso=400"), ("shutter 1/100", "shutter=10000000"), ("Shutter=10ms", "shutter=10000000"),
        ("focus 20cm", "focus=5.000"), ("focus 2m", "focus=0.500"), ("focus inf", "focus=0"), ("wb 5000K", "wb=5000"),
        ("wb lock", "wb=lock"), ("ev -1.5", "ev=-1.5"), ("torch on", "torch=1"), ("iso 100, zoom 2x", "iso=100 zoom=2"),
        ("auto", "iso=auto shutter=auto focus=auto point=off wb=auto ev=auto"), ("point 0.5/0.3", "point=0.5/0.3"),
    ] {
        assert_eq!(parse(typed).as_deref(), Ok(sent), "{typed}");
    }
    for wrong in ["", "iso", "iso -5", "iso abc", "shutter 1/0", "shutter 5", "focus 0cm", "zoom nan", "iso 1 x=2", "lens 3"] {
        assert!(parse(wrong).is_err(), "{wrong}");
    }
}
