//! The recent events of this run, for problem reports. Kept in memory only, and without what
//! identifies someone: phone serial numbers, network addresses and the user's folder name.
use std::collections::VecDeque;
use std::net::Ipv4Addr;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

const MOST: usize = 200;
/// A repeat of one of this many newest events is counted instead of listed again, so that a program
/// retrying for hours does not push out how it began.
const NEAR: usize = 8;

struct Event {
    first: f64,
    last: f64,
    times: u32,
    text: String,
}

struct Journal {
    start: Option<Instant>,
    events: VecDeque<Event>,
    hidden: Vec<(String, &'static str)>,
}

static JOURNAL: Mutex<Journal> = Mutex::new(Journal { start: None, events: VecDeque::new(), hidden: vec![] });

fn journal() -> MutexGuard<'static, Journal> {
    JOURNAL.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn note(text: &str) {
    let mut j = journal();
    let at = j.start.get_or_insert_with(Instant::now).elapsed().as_secs_f64();
    j.add(at, text);
}

/// Replaces `secret` in everything `text` returns.
pub fn hide(secret: &str, name: &'static str) {
    let mut j = journal();
    if !secret.is_empty() && !j.hidden.iter().any(|h| h.0 == secret) {
        j.hidden.push((secret.into(), name));
    }
}

/// `head` followed by the events, oldest first, all cleaned.
pub fn report(head: &str) -> String {
    for (var, name) in [("TEMP", "<temp>"), ("USERPROFILE", "<home>")] {
        hide(&std::env::var(var).unwrap_or_default(), name);
    }
    let j = journal();
    let now = j.start.map_or(0.0, |s| s.elapsed().as_secs_f64());
    format!("{}\nEvents (seconds since the start; now {now:.0}):\n{}", j.clean(head), j.clean(&j.lines()))
}

impl Journal {
    fn add(&mut self, at: f64, text: &str) {
        let text = text.trim();
        if let Some(e) = self.events.iter_mut().rev().take(NEAR).find(|e| e.text == text) {
            e.last = at;
            e.times += 1;
            return;
        }
        if self.events.len() == MOST {
            self.events.pop_front();
        }
        self.events.push_back(Event { first: at, last: at, times: 1, text: text.into() });
    }

    fn lines(&self) -> String {
        let line = |e: &Event| match e.times {
            1 => format!("{:8.1}  {}\n", e.first, e.text),
            n => format!("{:8.1}  {} ({n} times, last at {:.1})\n", e.first, e.text, e.last),
        };
        self.events.iter().map(line).collect()
    }

    fn clean(&self, text: &str) -> String {
        let mut hidden: Vec<_> = self.hidden.iter().collect();
        hidden.sort_by_key(|h| std::cmp::Reverse(h.0.len())); // one may contain another
        let text = hidden.iter().fold(text.to_string(), |t, (secret, name)| t.replace(secret, name));
        let mut out = String::new();
        for part in text.split_inclusive(|c: char| !(c.is_ascii_digit() || c == '.')) {
            let number = part.trim_end_matches(|c: char| !c.is_ascii_digit());
            if number.parse::<Ipv4Addr>().is_ok() {
                out.push_str("<address>");
                out.push_str(&part[number.len()..]);
            } else {
                out.push_str(part);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Journal {
        Journal { start: None, events: VecDeque::new(), hidden: vec![] }
    }

    #[test]
    fn retries_are_counted_and_old_events_dropped() {
        let mut j = empty();
        j.add(0.0, "start");
        for i in 0..1000 {
            j.add(i as f64, "opening");
            j.add(i as f64, "lost\n");
        }
        assert_eq!(j.lines(), "     0.0  start\n     0.0  opening (1000 times, last at 999.0)\n     0.0  lost (1000 times, last at 999.0)\n");
        for i in 0..1000 {
            j.add(0.0, &i.to_string());
        }
        assert_eq!((j.events.len(), j.events[0].text.as_str()), (MOST, "800"));
    }

    #[test]
    fn private_things_are_hidden() {
        let mut j = empty();
        j.hidden = vec![("C:\\Users\\ann".into(), "<home>"), ("C:\\Users\\ann\\Temp".into(), "<temp>"), ("R5CABC".into(), "<phone>")];
        assert_eq!(
            j.clean("adb: device 'R5CABC' not found, C:\\Users\\ann\\Temp\\a.jar C:\\Users\\ann\\b 192.168.1.20:5555, from 10.0.0.7. 29.9 fps 1.2.3"),
            "adb: device '<phone>' not found, <temp>\\a.jar <home>\\b <address>:5555, from <address>. 29.9 fps 1.2.3"
        );
    }
}
