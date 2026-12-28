use gpui::{point, px};

use super::{FlyoutHover, Placement, flyout_place};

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

#[test]
fn a_press_in_the_flyout_is_inside_the_pair() {
    // The pair's bounds are the main panel alone, so the
    // dismiss check asks the hover state: on the parent entry,
    // the bridge or the panel is inside and must not dismiss
    // (Select tone swaps the flyout from a press in it); away
    // from all three is outside and dismisses as before.
    for hover in [
        FlyoutHover {
            parent: Some(2),
            ..FlyoutHover::default()
        },
        FlyoutHover {
            on_bridge: true,
            ..FlyoutHover::default()
        },
        FlyoutHover {
            on_panel: true,
            ..FlyoutHover::default()
        },
    ] {
        assert!(hover.inside());
    }
    assert!(!FlyoutHover::default().inside());
}

#[test]
fn a_flyout_with_room_below_stays_level_with_its_parent() {
    // At the window's top and in its middle alike, and when its
    // bottom lands exactly on the window's bottom margin.
    for (at, level, flyout) in [
        (8.0, 34.0, 112.0),
        (100.0, 200.0, 200.0),
        (100.0, 292.0, 400.0),
    ] {
        let (offset, max_height) = flyout_place(
            800.0,
            0.0,
            Some(Placement::At(point(px(0.0), px(at)))),
            300.0,
            level,
            flyout,
        );
        assert_eq!(offset, level, "at {at}");
        assert_eq!(max_height, 784.0);
    }
    // Drawn inline, placed nowhere, it keeps the level start too.
    assert_eq!(
        flyout_place(800.0, 0.0, None, 300.0, 123.0, 359.0),
        (123.0, 784.0)
    );
}

#[test]
fn a_flyout_at_the_windows_foot_shifts_up_inside_it() {
    // A chat menu clicked near the bottom of an 800px window: the
    // snap puts its top at 252, its Labels row 430 below that, and a
    // 359px Labels flyout level with the row would end at 1041. It
    // shifts up to end on the bottom margin instead.
    let (offset, _) = flyout_place(
        800.0,
        0.0,
        Some(Placement::At(point(px(0.0), px(700.0)))),
        540.0,
        430.0,
        359.0,
    );
    assert_eq!(offset, 181.0);
    // The client inset widens the margin the flyout ends on.
    let (offset, max_height) = flyout_place(
        800.0,
        10.0,
        Some(Placement::At(point(px(0.0), px(700.0)))),
        540.0,
        430.0,
        359.0,
    );
    assert_eq!((offset, max_height), (181.0, 764.0));
}

#[test]
fn a_flyout_may_rise_above_its_menu_and_never_past_the_top() {
    // A short menu at the foot of a 500px window, its parent entry
    // first: the tall flyout starts above the menu's top.
    let (offset, _) = flyout_place(
        500.0,
        0.0,
        Some(Placement::At(point(px(0.0), px(450.0)))),
        150.0,
        0.0,
        359.0,
    );
    assert_eq!(offset, -209.0);
    // Taller than the window, it is capped to the window between the
    // margins, starts on the top margin, and scrolls the rest.
    let (offset, max_height) = flyout_place(
        400.0,
        0.0,
        Some(Placement::At(point(px(0.0), px(100.0)))),
        200.0,
        50.0,
        600.0,
    );
    assert_eq!((offset, max_height), (-92.0, 384.0));
    // A menu taller than the window starts on the top margin, as the
    // snap leaves it, and the flyout is placed from there.
    let (offset, _) = flyout_place(
        400.0,
        0.0,
        Some(Placement::At(point(px(0.0), px(300.0)))),
        540.0,
        430.0,
        200.0,
    );
    assert_eq!(offset, 184.0);
}

#[test]
fn a_flyout_beside_a_menu_rising_from_a_point_shifts_up_too() {
    // The menu's bottom at 700, so its top at 400 and its parent row
    // at 600: a 200px flyout level with the row would end at 800,
    // past the bottom margin of the 800px window.
    let (offset, _) = flyout_place(
        800.0,
        0.0,
        Some(Placement::Above(point(px(0.0), px(700.0)))),
        300.0,
        200.0,
        200.0,
    );
    assert_eq!(offset, 192.0);
}
