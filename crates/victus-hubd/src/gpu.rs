//! One demand-driven NVIDIA session, sampled without the runtime/hardware lock.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use victus_hw::{NvidiaFields, NvidiaWanted};

use crate::system::SysPlatform;

/// How often a release put off by a sleeping GPU is tried again. Reading
/// `runtime_status` does not wake the card.
const RELEASE_RETRY: Duration = Duration::from_secs(5);
/// How long a request counts, and how old a sample may be.
const FRESH: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Demand {
    fan: bool,
    disabled: bool,
    suspended: bool,
    /// What the app and the overlay last asked for, and until when it counts.
    /// They do not know of each other, so one must not cancel the other's.
    display: Vec<(NvidiaWanted, Instant)>,
    stopped: bool,
    revision: u64,
}

impl Demand {
    fn wanted(&self, now: Instant) -> NvidiaWanted {
        if self.disabled || self.suspended { return NvidiaWanted::default(); }
        self.display.iter().filter(|(_, until)| *until > now)
            .fold(NvidiaWanted { temperature: self.fan, ..NvidiaWanted::default() }, |all, (fields, _)| all.and(*fields))
    }

    /// Returns whether this asks for something new.
    fn ask(&mut self, fields: NvidiaWanted, now: Instant) -> bool {
        let before = self.wanted(now);
        self.display.retain(|(asked, until)| *asked != fields && *until > now);
        if fields.any() { self.display.push((fields, now + FRESH)); }
        self.wanted(now) != before
    }
}

pub struct GpuMonitor {
    demand: Mutex<Demand>,
    wake: Condvar,
    sample: Mutex<Option<(NvidiaFields, Instant)>>,
}

impl GpuMonitor {
    pub fn start() -> Arc<Self> {
        let monitor = Arc::new(Self { demand: Mutex::new(Demand::default()), wake: Condvar::new(), sample: Mutex::new(None) });
        let worker = Arc::clone(&monitor);
        std::thread::spawn(move || worker.run());
        monitor
    }

    pub fn policy(&self, fan: bool, disabled: bool, suspended: bool) {
        let mut demand = self.demand.lock().expect("GPU demand");
        if (demand.fan, demand.disabled, demand.suspended) != (fan, disabled, suspended) {
            demand.fan = fan;
            demand.disabled = disabled;
            demand.suspended = suspended;
            demand.revision = demand.revision.wrapping_add(1);
            self.wake.notify_one();
        }
    }

    pub fn display(&self, keys: &[String]) {
        let mut demand = self.demand.lock().expect("GPU demand");
        if demand.ask(NvidiaWanted::from_keys(keys), Instant::now()) {
            demand.revision = demand.revision.wrapping_add(1);
            self.wake.notify_one();
        }
    }

    pub fn snapshot(&self) -> NvidiaFields {
        let demand = self.demand.lock().expect("GPU demand");
        if demand.disabled || demand.suspended { return NvidiaFields::default(); }
        drop(demand);
        self.sample.lock().expect("GPU sample").as_ref()
            .filter(|(_, at)| at.elapsed() <= FRESH)
            .map(|(fields, _)| fields.clone()).unwrap_or_default()
    }

    pub fn stop(&self) {
        self.demand.lock().expect("GPU demand").stopped = true;
        self.wake.notify_one();
    }

    fn run(&self) {
        let mut platform = SysPlatform::installed();
        loop {
            let demand = self.demand.lock().expect("GPU demand");
            if demand.stopped { break; }
            let fields = demand.wanted(Instant::now());
            if !fields.any() {
                let revision = demand.revision;
                drop(demand);
                let released = platform.try_release_gpu();
                *self.sample.lock().expect("GPU sample") = None;
                let demand = self.demand.lock().expect("GPU demand");
                if demand.stopped { break; }
                if demand.revision != revision { continue; }
                if released {
                    drop(self.wake.wait(demand).expect("GPU wake"));
                } else {
                    // The GPU slept with the session open. Look again later and
                    // close it once something else has woken the card.
                    drop(self.wake.wait_timeout(demand, RELEASE_RETRY).expect("GPU wake"));
                }
                continue;
            }
            drop(demand);
            let sample = platform.nvidia_fields(fields, false);
            *self.sample.lock().expect("GPU sample") = Some((sample, Instant::now()));
            let demand = self.demand.lock().expect("GPU demand");
            if demand.stopped { break; }
            drop(self.wake.wait_timeout(demand, Duration::from_secs(1)).expect("GPU wake"));
        }
        platform.finish_gpu();
    }
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hubd/gpu.rs"]
mod tests;
