//! One reader of the sensors for all parts of the overlay. The daemon works
//! out the CPU usage since the last request, and lets go of the GPU after a
//! request without it, so separate requests would disturb each other.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::glib;
use victus_core::SensorSnapshot;

use super::overlay::read_sensors;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum User {
    Panel,
    Readout,
    Graphs,
}

type Show = dyn Fn(Option<&SensorSnapshot>);

struct Wish {
    user: User,
    keys: Vec<&'static str>,
    seconds: u32,
    show: Rc<Show>,
}

pub(super) struct Sampler {
    socket: PathBuf,
    wishes: RefCell<Vec<Wish>>,
    running: Cell<bool>,
    sampling: Cell<bool>,
}

impl Sampler {
    pub(super) fn new(socket: PathBuf) -> Rc<Self> {
        Rc::new(Self { socket, wishes: RefCell::default(), running: Cell::new(false), sampling: Cell::new(false) })
    }

    /// Call `show` with the sensors, or with `None` when they cannot be read.
    pub(super) fn set(self: &Rc<Self>, user: User, keys: &[&'static str], seconds: u32, show: impl Fn(Option<&SensorSnapshot>) + 'static) {
        self.remove(user);
        self.wishes.borrow_mut().push(Wish { user, keys: keys.to_vec(), seconds, show: Rc::new(show) });
        let sampler = Rc::clone(self);
        glib::spawn_future_local(async move { sampler.sample().await });
        if self.running.replace(true) { return; }
        let sampler = Rc::clone(self);
        glib::spawn_future_local(async move {
            let mut ticks = 0_u32;
            loop {
                glib::timeout_future_seconds(1).await;
                ticks = ticks.wrapping_add(1);
                let Some(seconds) = sampler.wishes.borrow().iter().map(|wish| wish.seconds).min() else { break };
                if ticks.is_multiple_of(seconds) { sampler.sample().await; }
            }
            sampler.running.set(false);
        });
    }

    pub(super) fn remove(&self, user: User) {
        self.wishes.borrow_mut().retain(|wish| wish.user != user);
    }

    pub(super) fn keys(&self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        for key in self.wishes.borrow().iter().flat_map(|wish| wish.keys.iter().copied()) {
            if !keys.contains(&key) { keys.push(key); }
        }
        keys
    }

    async fn sample(&self) {
        let keys = self.keys();
        if keys.is_empty() || self.sampling.replace(true) { return; }
        let sensors = read_sensors(self.socket.clone(), &keys).await.ok();
        self.sampling.set(false);
        let shows = self.wishes.borrow().iter().map(|wish| Rc::clone(&wish.show)).collect::<Vec<_>>();
        for show in shows { show(sensors.as_ref()); }
    }
}
