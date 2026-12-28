//! What the pinned readout looks like and shows, chosen beside the panel.

use gtk4::prelude::*;
use gtk4::{Button, CheckButton, Label};

use super::graphs::side_box;
use super::readout::{Item, Layout, Settings, TextSize, BACKGROUNDS};
use super::widgets;

pub(super) struct Choices {
    pub(super) root: gtk4::Box,
    pub(super) close: Button,
    pub(super) layouts: Vec<Button>,
    pub(super) sizes: Vec<Button>,
    pub(super) backgrounds: Vec<Button>,
}

impl Choices {
    /// `change` is called with what to do to the settings. Also returns the
    /// boxes of the items.
    pub(super) fn new(settings: Settings, change: impl Fn(&dyn Fn(&mut Settings)) + Clone + 'static) -> (Self, Vec<CheckButton>) {
        let (root, close) = side_box("Readout");
        let segment = |title: &str, names: &[&str]| {
            let title = Label::new(Some(title));
            title.add_css_class("sub");
            title.set_xalign(0.0);
            title.set_margin_top(8);
            root.append(&title);
            let (row, buttons) = widgets::segment(names);
            row.set_margin_top(6);
            root.append(&row);
            buttons
        };
        let layouts = segment("Layout", &Layout::ALL.map(Layout::name));
        let sizes = segment("Size", &TextSize::ALL.map(TextSize::name));
        let shades = BACKGROUNDS.map(|value| format!("{value}%"));
        let backgrounds = segment("Background", &shades.each_ref().map(String::as_str));
        for (layout, button) in Layout::ALL.into_iter().zip(&layouts) {
            let change = change.clone();
            button.connect_clicked(move |_| change(&|settings| settings.layout = layout));
        }
        for (size, button) in TextSize::ALL.into_iter().zip(&sizes) {
            let change = change.clone();
            button.connect_clicked(move |_| change(&|settings| settings.size = size));
        }
        for (background, button) in BACKGROUNDS.into_iter().zip(&backgrounds) {
            let change = change.clone();
            button.connect_clicked(move |_| change(&|settings| settings.background = background));
        }
        let title = Label::new(Some("Show"));
        title.add_css_class("sub");
        title.set_xalign(0.0);
        title.set_margin_top(12);
        root.append(&title);
        let grid = gtk4::Grid::new();
        grid.set_column_homogeneous(true);
        let items = Item::ALL.into_iter().zip(0..).map(|(item, index)| {
            let check = CheckButton::with_label(item.name());
            check.add_css_class("graphs-check");
            check.set_active(settings.show.has(item));
            let change = change.clone();
            check.connect_toggled(move |check| {
                let on = check.is_active();
                change(&|settings| settings.show = settings.show.with(item, on));
            });
            grid.attach(&check, index % 2, index / 2, 1, 1);
            check
        }).collect();
        root.append(&grid);
        let choices = Self { root, close, layouts, sizes, backgrounds };
        choices.mark(settings);
        (choices, items)
    }

    pub(super) fn mark(&self, settings: Settings) {
        widgets::mark(&self.layouts, Layout::ALL.iter().position(|layout| *layout == settings.layout));
        widgets::mark(&self.sizes, TextSize::ALL.iter().position(|size| *size == settings.size));
        widgets::mark(&self.backgrounds, BACKGROUNDS.iter().position(|value| *value == settings.background));
    }
}
