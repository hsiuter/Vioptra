//! Fits the bitrate to the Wi-Fi. When pictures are sent faster than the network carries them they
//! queue up and arrive later and later; lowering the bitrate keeps the delay short instead.
use std::collections::VecDeque;

/// Even the quickest picture of the last `WINDOW` being this late means a queue, not a hiccup.
const LATE: f64 = 0.1;
const CALM: f64 = 0.05;
const WINDOW: f64 = 0.5;
const LOWEST: f64 = 2.0;
/// Calm seconds before trying a higher bitrate; doubles whenever that turns out too high.
const PATIENCE: f64 = 4.0;
const STEP: f64 = 1.15;

/// Times in seconds, rates in Mb/s.
pub struct Flow {
    max: f64,
    rate: f64,
    /// Arrival, delay and size of recent pictures. Phone and PC clocks differ, so only changes of
    /// the delay mean something.
    recent: VecDeque<(f64, f64, usize)>,
    /// Smallest delay of this and the previous quarter minute; forgets, as clocks drift.
    least: [f64; 2],
    turn: f64,
    changed: f64,
    late_then: f64,
    raised: f64,
    calm: Option<f64>,
    patience: f64,
    /// Factor of the next raise; grows while raising goes well.
    step: f64,
}

impl Flow {
    pub fn new(max: f64) -> Self {
        let never = f64::NEG_INFINITY;
        Self {
            max, rate: max, recent: VecDeque::new(), least: [f64::INFINITY; 2], turn: never, changed: never,
            late_then: 0.0, raised: never, calm: None, patience: PATIENCE, step: STEP,
        }
    }

    pub fn reduced(&self) -> bool {
        self.rate < self.max
    }

    /// Notes a picture taken at `taken` (phone clock) that arrived at `now`. Returns a new bitrate
    /// when it should change.
    pub fn picture(&mut self, now: f64, taken: f64, bytes: usize) -> Option<f64> {
        let delay = now - taken;
        if now - self.turn > 15.0 {
            self.least = [delay, self.least[0]];
            self.turn = now;
        }
        self.least[0] = self.least[0].min(delay);
        self.recent.push_back((now, delay, bytes));
        while self.recent.front().is_some_and(|p| now - p.0 > WINDOW) {
            self.recent.pop_front();
        }
        let span = now - self.recent[0].0;
        if self.recent.len() < 3 || span < WINDOW * 0.8 {
            return None;
        }
        let late = self.recent.iter().map(|p| p.1).fold(f64::INFINITY, f64::min) - self.least[0].min(self.least[1]);
        let since = now - self.changed;
        if late > LATE {
            self.calm = None;
            let draining = late < self.late_then - 0.15 * since;
            // What was already on its way when the bitrate last fell still arrives late.
            if since < (1.0 + self.late_then).min(3.0) {
                self.late_then = self.late_then.max(late);
                return None;
            }
            if draining {
                return None;
            }
            if now - self.raised < self.patience * 1.5 {
                self.patience = (self.patience * 2.0).min(60.0);
            }
            let carried = self.recent.iter().skip(1).map(|p| p.2).sum::<usize>() as f64 * 8e-6 / span;
            self.late_then = late;
            self.step = STEP;
            return self.change(now, (self.rate * 0.7).min(carried * 0.75));
        }
        if late > CALM || !self.reduced() {
            self.calm = None;
            return None;
        }
        let calm = *self.calm.get_or_insert(now);
        if now - calm < self.patience || since < self.patience {
            return None;
        }
        if self.raised > self.changed - 0.001 {
            // The last raise went well.
            self.patience = (self.patience / 2.0).max(PATIENCE);
            self.step = (self.step * STEP).min(1.6);
        }
        self.raised = now;
        self.late_then = 0.0;
        self.calm = None;
        self.change(now, self.rate * self.step)
    }

    fn change(&mut self, now: f64, rate: f64) -> Option<f64> {
        let rate = rate.clamp(LOWEST.min(self.max), self.max);
        let new = rate != self.rate;
        (self.rate, self.changed) = (rate, now);
        if !self.reduced() {
            self.patience = PATIENCE;
        }
        new.then_some(rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays 30 pictures a second through a link that carries `mbps(t)`; returns (time, delay beyond
    /// the usual 10 ms, bitrate) per picture. `hiccup(t)` holds single pictures back.
    fn play(seconds: f64, max: f64, mbps: impl Fn(f64) -> f64, hiccup: impl Fn(u32) -> f64) -> Vec<(f64, f64, f64)> {
        let (mut flow, mut free, mut rate, mut out) = (Flow::new(max), 0.0f64, max, vec![]);
        let mut news: VecDeque<(f64, f64)> = VecDeque::new();
        for n in 0..(seconds * 30.0) as u32 {
            let taken = n as f64 / 30.0;
            while news.front().is_some_and(|c| c.0 <= taken) {
                rate = news.pop_front().unwrap().1;
            }
            // Encoders overshoot a little.
            let bytes = rate * 1.1e6 / 8.0 / 30.0;
            free = free.max(taken) + bytes * 8e-6 / mbps(taken);
            free = free.max(taken + hiccup(n));
            let now = free + 0.01;
            if let Some(r) = flow.picture(now, taken - 5000.0, bytes as usize) {
                news.push_back((now + 0.05, r));
            }
            out.push((taken, now - taken - 0.01, rate));
        }
        out
    }

    #[test]
    fn slow_link_lowers_the_bitrate_and_comes_back() {
        let r = play(200.0, 25.0, |t| if (20.0..80.0).contains(&t) { 8.0 } else { 100.0 }, |_| 0.0);
        let part = |a: f64, b: f64| r.iter().filter(move |p| (a..b).contains(&p.0));
        assert!(part(0.0, 20.0).all(|p| p.2 == 25.0));
        let worst = part(20.0, 30.0).map(|p| p.1).fold(0.0, f64::max);
        println!("worst delay after the drop: {worst:.2} s");
        assert!(worst < 2.0);
        let settled: Vec<_> = part(30.0, 80.0).collect();
        let good = settled.iter().filter(|p| p.1 < 0.25).count() as f64 / settled.len() as f64;
        let mean = settled.iter().map(|p| p.2).sum::<f64>() / settled.len() as f64;
        println!("on the slow link: {:.0}% of pictures on time at {mean:.1} Mb/s", good * 100.0);
        assert!(good > 0.95 && mean > 4.0 && mean < 8.0);
        let back = r.iter().find(|p| p.0 > 80.0 && p.2 == 25.0).expect("never came back").0 - 80.0;
        println!("full quality again after {back:.0} s");
        assert!(back < 45.0);
    }

    #[test]
    fn hiccups_do_not_lower_it() {
        // Every second or so a picture is 120 ms late, once a short outage of 0.4 s.
        let r = play(60.0, 50.0, |_| 150.0, |n| if n == 900 { 0.4 } else if n % 37 == 0 { 0.12 } else { 0.0 });
        assert!(r.iter().all(|p| p.2 == 50.0));
    }
}
