use super::FlyoutHover;

#[test]
fn touching_a_choice_keeps_the_flyout_in_either_hover_order() {
    // Bridge first, then the panel entered before the bridge is
    // reported left (the panel occludes the wrapper): still inside.
    let mut hover = FlyoutHover {
        on_bridge: true,
        ..FlyoutHover::default()
    };
    hover.on_panel = true;
    hover.on_bridge = false;
    assert!(hover.away().is_none());
    // And the other order: bridge left, then panel entered.
    let mut hover = FlyoutHover {
        on_bridge: true,
        ..FlyoutHover::default()
    };
    hover.on_bridge = false;
    hover.on_panel = true;
    assert!(hover.away().is_none());
}

#[test]
fn leaving_bridge_and_panel_is_away() {
    let mut hover = FlyoutHover {
        on_panel: true,
        ..FlyoutHover::default()
    };
    assert!(hover.away().is_none());
    hover.on_panel = false;
    assert!(hover.away().is_some());
    // The parent entry alone also keeps it.
    let mut hover = FlyoutHover {
        parent: Some(2),
        ..FlyoutHover::default()
    };
    assert!(hover.away().is_none());
    hover.parent = None;
    assert!(hover.away().is_some());
}
