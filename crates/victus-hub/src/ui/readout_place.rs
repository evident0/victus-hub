//! Where the readout goes, and moving it with the mouse while the panel is
//! open. GNOME has the same rules in `data/gnome-extension/place.js`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{DrawingArea, EventSequenceState, GestureDrag};

use super::paint::round_i32;
use super::readout::Spot;

/// The readout takes a place at an edge when it is dragged this close to it.
const SNAP: i32 = 30;
/// The outline of that place is shown from here on.
const NEAR: i32 = 120;
/// A shorter movement is a click.
const LEAST: f64 = 4.0;

/// A part of the monitor, counted from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Area {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl Area {
    pub(super) fn whole((width, height): (i32, i32)) -> Self { Self { x: 0, y: 0, width, height } }

    fn overlaps(self, other: Self) -> bool {
        self.x < other.x + other.width && other.x < self.x + self.width && self.y < other.y + other.height && other.y < self.y + self.height
    }
}

/// Keeps a readout of this size on the monitor.
fn keep((x, y): (i32, i32), size: (i32, i32), monitor: (i32, i32)) -> (i32, i32) {
    (x.min(monitor.0 - size.0).max(0), y.min(monitor.1 - size.1).max(0))
}

/// The top left corner of a readout at an edge of `area`, which is the monitor
/// without the desktop's own panels.
fn at_edge((across, down): (i32, i32), size: (i32, i32), area: Area) -> (i32, i32) {
    // Half a pixel goes up, as in KWin.
    let part = |free: i32, side: i32| (free * (side + 1) + 1).div_euclid(2);
    (area.x + part(area.width - size.0, across), area.y + part(area.height - size.1, down))
}

/// The closest place at an edge, where that is, and the square of the distance.
fn closest(at: (i32, i32), size: (i32, i32), area: Area) -> (Spot, (i32, i32), i32) {
    Spot::EDGES.into_iter().map(|(spot, _)| {
        let place = at_edge(spot.sides(), size, area);
        (spot, place, (place.0 - at.0).pow(2) + (place.1 - at.1).pow(2))
    }).min_by_key(|(_, _, distance)| *distance).expect("a place")
}

/// Left of what it would cover, so that both can be used.
pub(crate) fn beside(at: (i32, i32), size: (i32, i32), others: &[Area]) -> (i32, i32) {
    let x = others.iter().fold(at.0, |x, other| {
        let own = Area { x, y: at.1, width: size.0, height: size.1 };
        if own.overlaps(*other) { other.x - size.0 } else { x }
    });
    (x.max(0), at.1)
}

pub(crate) fn place(spot: Spot, size: (i32, i32), monitor: (i32, i32), area: Area) -> (i32, i32) {
    match spot {
        Spot::At(x, y) => keep((x, y), size, monitor),
        edge => at_edge(edge.sides(), size, area),
    }
}

/// Where a readout is while it is dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Moved {
    pub(crate) spot: Spot,
    pub(crate) at: (i32, i32),
    /// The place at an edge it has or is close to.
    pub(crate) outline: Option<(i32, i32)>,
}

pub(crate) fn drag(start: (i32, i32), (right, down): (f64, f64), size: (i32, i32), monitor: (i32, i32), area: Area) -> Moved {
    let at = keep((round_i32(f64::from(start.0) + right), round_i32(f64::from(start.1) + down)), size, monitor);
    let (spot, edge, distance) = closest(at, size, area);
    let outline = (distance <= NEAR * NEAR).then_some(edge);
    if distance <= SNAP * SNAP { Moved { spot, at: edge, outline } } else { Moved { spot: Spot::At(at.0, at.1), at, outline } }
}

/// With its margin.
pub(super) fn size_of(widget: &impl IsA<gtk4::Widget>) -> (i32, i32) {
    (widget.measure(gtk4::Orientation::Horizontal, -1).1, widget.measure(gtk4::Orientation::Vertical, -1).1)
}

struct Drag {
    /// Where the mouse and the readout were.
    from: (f64, f64),
    start: (i32, i32),
    /// Where the readout is now, once it moves.
    now: Option<Moved>,
}

/// The readout inside the open panel's window.
pub(super) struct Holder {
    layer: gtk4::Overlay,
    held: RefCell<Option<(DrawingArea, GestureDrag)>>,
    outline: gtk4::Box,
    spot: Cell<Spot>,
    drag: RefCell<Option<Drag>>,
    /// The monitor without the desktop's own panels.
    area: Box<dyn Fn() -> Option<Area>>,
    /// What the readout must not cover.
    others: Box<dyn Fn() -> Vec<Area>>,
    dropped: Box<dyn Fn(Spot)>,
}

impl Holder {
    pub(super) fn new(
        layer: &gtk4::Overlay, area: impl Fn() -> Option<Area> + 'static, others: impl Fn() -> Vec<Area> + 'static, dropped: impl Fn(Spot) + 'static,
    ) -> Rc<Self> {
        let outline = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        outline.add_css_class("readout-outline");
        outline.set_can_target(false);
        outline.set_visible(false);
        layer.add_overlay(&outline);
        let holder = Rc::new(Self {
            layer: layer.clone(), held: RefCell::default(), outline, spot: Cell::default(), drag: RefCell::default(),
            area: Box::new(area), others: Box::new(others), dropped: Box::new(dropped),
        });
        let weak = Rc::downgrade(&holder);
        layer.connect_get_child_position(move |_, child| weak.upgrade()?.position(child));
        holder
    }

    fn monitor(&self) -> (i32, i32) { (self.layer.width(), self.layer.height()) }

    fn area(&self) -> Area { (self.area)().unwrap_or_else(|| Area::whole(self.monitor())) }

    fn position(&self, child: &gtk4::Widget) -> Option<gtk4::gdk::Rectangle> {
        let held = self.held.borrow();
        let (widget, _) = held.as_ref()?;
        let size = size_of(widget);
        let at = if child == widget {
            self.shown_at(size)
        } else if child == &self.outline {
            self.drag.borrow().as_ref()?.now?.outline?
        } else {
            return None;
        };
        Some(gtk4::gdk::Rectangle::new(at.0, at.1, size.0, size.1))
    }

    fn shown_at(&self, size: (i32, i32)) -> (i32, i32) {
        if let Some(moved) = self.drag.borrow().as_ref().and_then(|drag| drag.now) { return moved.at; }
        beside(place(self.spot.get(), size, self.monitor(), self.area()), size, &(self.others)())
    }

    /// Show the readout at its place, or move it there.
    pub(super) fn hold(self: &Rc<Self>, widget: &DrawingArea, spot: Spot) {
        self.spot.set(spot);
        if self.held.borrow().is_none() {
            widget.set_cursor_from_name(Some("move"));
            let gesture = self.gesture();
            widget.add_controller(gesture.clone());
            self.layer.add_overlay(widget);
            *self.held.borrow_mut() = Some((widget.clone(), gesture));
        }
        self.arrange();
    }

    pub(super) fn release(&self) {
        // First, as a drag that ends now is not wanted any more.
        self.drag.take();
        self.outline.set_visible(false);
        let Some((widget, gesture)) = self.held.take() else { return };
        widget.remove_controller(&gesture);
        widget.set_cursor(None);
        self.layer.remove_overlay(&widget);
    }

    pub(super) fn arrange(&self) { self.layer.queue_allocate(); }

    fn gesture(self: &Rc<Self>) -> GestureDrag {
        // The readout moves along, so places are taken in the window.
        let point = |gesture: &GestureDrag, x: f64, y: f64| {
            let widget = gesture.widget()?;
            let point = widget.compute_point(&widget.root()?, &gtk4::graphene::Point::new(x as f32, y as f32))?;
            Some((f64::from(point.x()), f64::from(point.y())))
        };
        let gesture = GestureDrag::new();
        let weak = Rc::downgrade(self);
        gesture.connect_drag_begin(move |gesture, x, y| {
            let (Some(holder), Some(from)) = (weak.upgrade(), point(gesture, x, y)) else { return };
            gesture.set_state(EventSequenceState::Claimed);
            let Some(size) = holder.held.borrow().as_ref().map(|(widget, _)| size_of(widget)) else { return };
            let start = holder.shown_at(size);
            *holder.drag.borrow_mut() = Some(Drag { from, start, now: None });
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_update(move |gesture, x, y| {
            let (Some(holder), Some(from)) = (weak.upgrade(), gesture.start_point()) else { return };
            if let Some(at) = point(gesture, from.0 + x, from.1 + y) { holder.drag_to(at); }
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_end(move |_, _, _| if let Some(holder) = weak.upgrade() { holder.drop_it(); });
        gesture
    }

    fn drag_to(&self, (x, y): (f64, f64)) {
        let Some(size) = self.held.borrow().as_ref().map(|(widget, _)| size_of(widget)) else { return };
        let near = {
            let mut state = self.drag.borrow_mut();
            let Some(state) = state.as_mut() else { return };
            let by = (x - state.from.0, y - state.from.1);
            if state.now.is_none() && by.0.abs().max(by.1.abs()) < LEAST { return; }
            state.now.insert(drag(state.start, by, size, self.monitor(), self.area())).outline.is_some()
        };
        self.outline.set_visible(near);
        self.arrange();
    }

    fn drop_it(&self) {
        let Some(drag) = self.drag.take() else { return };
        self.outline.set_visible(false);
        self.arrange();
        if let Some(moved) = drag.now {
            self.spot.set(moved.spot);
            (self.dropped)(moved.spot);
        }
    }

    #[cfg(test)]
    pub(super) fn drag_by(&self, by: (f64, f64)) {
        let size = self.held.borrow().as_ref().map(|(widget, _)| size_of(widget)).expect("a readout");
        let start = self.shown_at(size);
        *self.drag.borrow_mut() = Some(Drag { from: (0.0, 0.0), start, now: None });
        self.drag_to(by);
        self.drop_it();
    }
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/readout_place.rs"]
mod tests;
