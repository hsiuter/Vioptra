//! Decides when each sample goes out: the average never exceeds the requested rate, fresh frames
//! leave as soon as they arrive, and a late producer gets its last frame repeated.
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub enum Picture {
    Fresh,
    Repeat,
    Standby,
}

pub struct Pacer {
    interval: Duration,
    due: Duration,
}

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Self { interval: Duration::from_secs(1) / fps.max(1), due: Duration::ZERO }
    }

    /// `now` counts from any fixed start. Returns true when a sample should go out right now.
    pub fn poll(&mut self, now: Duration, p: Picture) -> bool {
        let ready = match p {
            Picture::Fresh => now + self.interval / 4 >= self.due,
            Picture::Repeat => now >= self.due + self.interval / 2,
            Picture::Standby => now >= self.due,
        };
        if ready {
            // A fresh frame past its time moves the schedule, which locks it to the producer.
            let late = p == Picture::Fresh || now > self.due + self.interval;
            self.due = if late { self.due.max(now) } else { self.due } + self.interval;
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs 10 simulated seconds in 1 ms steps; returns (samples per second, fresh per second).
    fn simulate(producer: Option<u64>, fps: u32, jitter_ms: u64) -> (f64, f64) {
        let (mut p, mut shown, mut sent, mut fresh) = (Pacer::new(fps), 0, 0, 0);
        for ms in 0..10_000u64 {
            let latest = producer.map(|hz| {
                let n = ms * hz / 1000;
                let late = if n % 3 == 0 { jitter_ms } else { 0 };
                if ms < n * 1000 / hz + late { n } else { n + 1 }
            });
            let pic = match latest {
                None => Picture::Standby,
                Some(n) if n != shown => Picture::Fresh,
                Some(_) => Picture::Repeat,
            };
            if p.poll(Duration::from_millis(ms), pic) {
                sent += 1;
                if pic == Picture::Fresh {
                    fresh += 1;
                    shown = latest.unwrap();
                }
            }
        }
        (sent as f64 / 10.0, fresh as f64 / 10.0)
    }

    #[test]
    fn rate_stays_between_producer_and_request() {
        for (producer, fps) in [(Some(60), 30), (Some(60), 60), (Some(30), 30), (Some(30), 60), (Some(24), 30), (None, 30), (None, 60)] {
            for jitter in [0, 3] {
                let (sent, fresh) = simulate(producer, fps, jitter);
                println!("{producer:?} -> {fps}, jitter {jitter}: {sent} sent, {fresh} fresh");
                // 24 -> 30 may go out as an even 24; a much slower producer is filled with repeats.
                let low = producer.filter(|p| p * 3 / 2 > fps as u64).map_or(fps as f64, |p| p.min(fps as u64) as f64);
                assert!(sent >= low * 0.96 && sent <= fps as f64 * 1.04, "{producer:?}->{fps} sent {sent}");
                let want = producer.map_or(0.0, |p| p.min(fps as u64) as f64);
                assert!(fresh >= want * 0.96, "{producer:?}->{fps} fresh {fresh}");
            }
        }
    }

    /// Frames from a real phone: evenly captured, but each arrives 0..spread ms late.
    fn uneven(hz: u64, fps: u32, spread: u64) -> (f64, f64) {
        let mut seed = 12345u64;
        let mut last = 0;
        let arrivals: Vec<u64> = (0..hz * 60)
            .map(|n| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                last = (n * 1000 / hz + (seed >> 33) % (spread + 1)).max(last);
                last
            })
            .collect();
        let (mut p, mut shown, mut sent, mut fresh) = (Pacer::new(fps), 0, 0, 0);
        for ms in 0..60_000u64 {
            let latest = arrivals.partition_point(|a| *a <= ms);
            let pic = if latest != shown { Picture::Fresh } else { Picture::Repeat };
            if p.poll(Duration::from_millis(ms), pic) {
                sent += 1;
                fresh += (pic == Picture::Fresh) as u32;
                shown = latest;
            }
        }
        (sent as f64 / 60.0, fresh as f64 / 60.0)
    }

    #[test]
    fn uneven_arrival_does_not_lower_the_rate() {
        let mut bad = vec![];
        for (hz, fps, spread) in [(30, 30, 10), (30, 30, 20), (30, 30, 28), (60, 60, 8), (60, 60, 14), (64, 60, 10), (60, 30, 14)] {
            let (sent, fresh) = uneven(hz, fps, spread);
            println!("{hz} -> {fps}, 0..{spread} ms late: {sent:.1} sent, {fresh:.1} fresh");
            if fresh < fps as f64 * 0.97 || sent > fps as f64 * 1.03 {
                bad.push((hz, fps, spread));
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }
}
