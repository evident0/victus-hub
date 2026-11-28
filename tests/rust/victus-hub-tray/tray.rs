use super::*;

#[test]
fn menu_ids_map_to_known_actions_only() {
    assert_eq!(menu_action("show"), Some(Action::Toggle));
    assert_eq!(menu_action("quit"), Some(Action::Quit));
    assert_eq!(menu_action("profile-0"), Some(Action::Profile(0)));
    assert_eq!(menu_action("profile-3"), None);
    assert_eq!(menu_action("fan-smart"), Some(Action::Fan(FanMode::Smart)));
    assert_eq!(menu_action("fan-other"), None);
}

#[test]
fn default_state_matches_balanced_auto() {
    let state = State::default();
    assert_eq!(state.profile, Some(1));
    assert_eq!(state.fan_mode, FanMode::Auto);
    assert_eq!(state.fan_modes.len(), 4);
}
