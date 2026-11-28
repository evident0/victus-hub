//! StatusNotifier menu owned by the lightweight session process.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, OnceLock};

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{
    MouseButton, MouseButtonState, NativeIcon, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use victus_core::FanMode;

static ACTIONS: OnceLock<Mutex<Vec<Action>>> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Show,
    Toggle,
    Quit,
    Profile(i32),
    Fan(FanMode),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub profile: Option<i32>,
    pub fan_mode: FanMode,
    pub fan_modes: Vec<String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            profile: Some(1),
            fan_mode: FanMode::Auto,
            fan_modes: all_fan_modes().into_iter().map(str::to_owned).collect(),
        }
    }
}

pub struct Tray {
    _icon: TrayIcon,
    profiles: Vec<CheckMenuItem>,
    fans: Vec<(FanMode, CheckMenuItem)>,
}

impl Tray {
    pub fn install(wake: Arc<UnixStream>) -> Result<Self, String> {
        let icon_wake = Arc::clone(&wake);
        TrayIconEvent::set_event_handler(Some(move |event| {
            if activates(&event) {
                push(Action::Show);
                let _ = (&*icon_wake).write(&[1]);
            }
        }));
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(action) = menu_action(event.id().as_ref()) {
                push(action);
                let _ = (&*wake).write(&[1]);
            }
        }));

        let menu = Menu::new();
        append(&menu, &MenuItem::with_id("show", "Show/Hide", true, None))?;
        append(&menu, &PredefinedMenuItem::separator())?;
        append(
            &menu,
            &MenuItem::with_id("performance", "Performance", false, None),
        )?;
        let mut profiles = Vec::new();
        for (index, label) in ["Eco", "Balanced", "Performance"].into_iter().enumerate() {
            let checked = index == 1;
            let item =
                CheckMenuItem::with_id(format!("profile-{index}"), label, true, checked, None);
            append(&menu, &item)?;
            profiles.push(item);
        }
        append(&menu, &PredefinedMenuItem::separator())?;
        append(&menu, &MenuItem::with_id("fans", "Fan Mode", false, None))?;
        let mut fans = Vec::new();
        for key in all_fan_modes() {
            let mode = fan_mode_from_key(key).expect("known fan mode");
            let item = CheckMenuItem::with_id(
                format!("fan-{key}"),
                mode.label(),
                true,
                mode == FanMode::Auto,
                None,
            );
            append(&menu, &item)?;
            fans.push((mode, item));
        }
        append(&menu, &PredefinedMenuItem::separator())?;
        append(&menu, &MenuItem::with_id("quit", "Quit", true, None))?;
        let icon = TrayIconBuilder::new()
            .with_id("victus-hub")
            .with_tooltip("Victus Hub")
            .with_native_icon(NativeIcon::from_name("victus-hub"))
            .with_menu(Box::new(menu))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            _icon: icon,
            profiles,
            fans,
        })
    }

    pub fn sync(&self, state: &State) {
        for (index, item) in self.profiles.iter().enumerate() {
            let checked = i32::try_from(index).ok() == state.profile;
            if item.is_checked() != checked {
                item.set_checked(checked);
            }
        }
        for (mode, item) in &self.fans {
            let checked = *mode == state.fan_mode;
            if item.is_checked() != checked {
                item.set_checked(checked);
            }
            let enabled = state.fan_modes.is_empty()
                || state
                    .fan_modes
                    .iter()
                    .any(|key| *key == fan_mode_key(*mode));
            item.set_enabled(enabled);
        }
    }

    pub fn poll() -> Vec<Action> {
        std::mem::take(&mut *actions().lock().expect("tray actions"))
    }
}

fn actions() -> &'static Mutex<Vec<Action>> {
    ACTIONS.get_or_init(|| Mutex::new(Vec::new()))
}

fn push(action: Action) {
    actions().lock().expect("tray actions").push(action);
}

pub fn fan_mode_key(mode: FanMode) -> &'static str {
    match mode {
        FanMode::Auto => "auto",
        FanMode::Smart => "smart",
        FanMode::Max => "max",
        FanMode::Custom => "custom",
    }
}

pub fn fan_mode_from_key(key: &str) -> Option<FanMode> {
    match key {
        "auto" => Some(FanMode::Auto),
        "smart" => Some(FanMode::Smart),
        "max" => Some(FanMode::Max),
        "custom" => Some(FanMode::Custom),
        _ => None,
    }
}

fn all_fan_modes() -> [&'static str; 4] {
    ["auto", "smart", "max", "custom"]
}

fn menu_action(id: &str) -> Option<Action> {
    match id {
        "show" => Some(Action::Toggle),
        "quit" => Some(Action::Quit),
        _ => {
            if let Some(index) = id.strip_prefix("profile-") {
                return index
                    .parse::<i32>()
                    .ok()
                    .filter(|index| (0..=2).contains(index))
                    .map(Action::Profile);
            }
            id.strip_prefix("fan-")
                .and_then(fan_mode_from_key)
                .map(Action::Fan)
        }
    }
}

fn append(menu: &Menu, item: &dyn tray_icon::menu::IsMenuItem) -> Result<(), String> {
    menu.append(item).map_err(|error| error.to_string())
}

fn activates(event: &TrayIconEvent) -> bool {
    match event {
        TrayIconEvent::Click {
            button,
            button_state,
            ..
        } => *button == MouseButton::Left && *button_state == MouseButtonState::Up,
        TrayIconEvent::DoubleClick { button, .. } => *button == MouseButton::Left,
        _ => false,
    }
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hub-tray/tray.rs"]
mod tests;
