use super::{Edge, GUTTER, LEAST_PANE, PaneId, PaneTree, Rect};

const AREA: Rect = Rect::sized(1600.0, 900.0);

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

fn rect_of(tree: &PaneTree, pane: PaneId) -> Rect {
    tree.tiles(AREA)
        .into_iter()
        .find(|tile| tile.pane == pane)
        .map_or(Rect::sized(0.0, 0.0), |tile| tile.rect)
}

#[test]
fn starts_as_one_pane_filling_the_area() {
    let tree = PaneTree::new();
    assert_eq!(tree.panes(), [PaneId(0)]);
    assert!(!tree.is_split());
    assert_eq!(rect_of(&tree, PaneId(0)), AREA);
    assert_eq!(tree.gutters(AREA), []);
}

#[test]
fn splits_a_pane_on_any_side_and_focuses_the_new_one() {
    let mut tree = PaneTree::new();
    let right = tree.split(PaneId(0), Edge::Right, AREA);
    assert_eq!(right, Some(PaneId(1)));
    assert_eq!(tree.focused(), PaneId(1));
    let below = tree.split(PaneId(1), Edge::Bottom, AREA);
    assert_eq!(below, Some(PaneId(2)));
    let left = tree.split(PaneId(0), Edge::Left, AREA);
    assert_eq!(left, Some(PaneId(3)));
    assert_eq!(tree.panes(), [PaneId(3), PaneId(0), PaneId(1), PaneId(2)]);

    // Three across now: the left half split in two, the right half whole.
    let room = AREA.width - 2.0 * GUTTER;
    let stacked = rect_of(&tree, PaneId(2));
    assert!(close(stacked.x, room / 2.0 + 2.0 * GUTTER));
    assert!(close(stacked.height, (AREA.height - GUTTER) / 2.0));
    assert!(close(rect_of(&tree, PaneId(3)).width, room / 4.0));
}

#[test]
fn refuses_a_split_leaving_a_pane_too_small() {
    let mut tree = PaneTree::new();
    let narrow = Rect::sized(2.0 * LEAST_PANE.0 + GUTTER - 1.0, 900.0);
    assert_eq!(tree.split(PaneId(0), Edge::Right, narrow), None);
    assert_eq!(tree.panes(), [PaneId(0)]);
    assert!(tree.split(PaneId(0), Edge::Bottom, narrow).is_some());
}

#[test]
fn holds_many_panes_like_an_editor() {
    let mut tree = PaneTree::new();
    // Each split off the last: once it holds no two, its row evens out.
    let mut last = PaneId(0);
    for _ in 0..3 {
        last = tree.split(last, Edge::Right, AREA).unwrap_or(last);
    }
    assert_eq!(tree.panes().len(), 4);
    assert_eq!(tree.split(last, Edge::Right, AREA), None);
    for pane in tree.panes() {
        let _ = tree.split(pane, Edge::Bottom, AREA);
    }
    assert_eq!(tree.panes().len(), 8);
    for tile in tree.tiles(AREA) {
        assert!(tile.rect.width >= LEAST_PANE.0 - 0.5);
        assert!(tile.rect.height >= LEAST_PANE.1 - 0.5);
    }
}

#[test]
fn closing_a_pane_gives_its_room_back_and_folds_the_split() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let _ = tree.split(PaneId(1), Edge::Bottom, AREA);
    assert!(tree.close(PaneId(2)));
    assert_eq!(tree.focused(), PaneId(1));
    assert!(close(rect_of(&tree, PaneId(1)).height, AREA.height));
    assert!(tree.close(PaneId(1)));
    assert!(!tree.is_split());
    assert_eq!(rect_of(&tree, PaneId(0)), AREA);
    assert!(!tree.close(PaneId(0)));
}

#[test]
fn dragging_a_gutter_resizes_its_panes_within_their_least() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let gutter = tree.gutters(AREA).remove(0);
    tree.drag_gutter(&gutter.id, 1000.0 + GUTTER / 2.0, AREA);
    assert!(close(rect_of(&tree, PaneId(0)).width, 1000.0));
    tree.drag_gutter(&gutter.id, 50.0, AREA);
    assert!(close(rect_of(&tree, PaneId(0)).width, LEAST_PANE.0));
    tree.drag_gutter(&gutter.id, AREA.width, AREA);
    assert!(close(rect_of(&tree, PaneId(1)).width, LEAST_PANE.0));
    tree.even(&gutter.id);
    assert!(close(
        rect_of(&tree, PaneId(0)).width,
        rect_of(&tree, PaneId(1)).width
    ));
}

#[test]
fn moves_and_swaps_panes() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let _ = tree.split(PaneId(1), Edge::Right, AREA);
    assert!(tree.move_pane(PaneId(2), PaneId(0), Edge::Bottom, AREA));
    assert_eq!(tree.panes(), [PaneId(0), PaneId(2), PaneId(1)]);
    assert!(close(rect_of(&tree, PaneId(2)).x, 0.0));
    assert!(!tree.move_pane(PaneId(1), PaneId(1), Edge::Left, AREA));
    tree.swap(PaneId(0), PaneId(1));
    assert_eq!(tree.panes(), [PaneId(1), PaneId(2), PaneId(0)]);
}

#[test]
fn a_maximized_pane_fills_the_area_until_given_back() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    tree.toggle_maximized(PaneId(0));
    assert_eq!(tree.tiles(AREA).len(), 1);
    assert_eq!(rect_of(&tree, PaneId(0)), AREA);
    assert_eq!(tree.gutters(AREA), []);
    tree.toggle_maximized(PaneId(0));
    assert_eq!(tree.tiles(AREA).len(), 2);
}

#[test]
fn a_drop_lands_in_a_pane_or_splits_it_at_its_edge() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let left = rect_of(&tree, PaneId(0));
    let middle = tree.landing(left.width / 2.0, 450.0, AREA, None);
    assert_eq!(
        middle.map(|landing| (landing.pane, landing.edge)),
        Some((PaneId(0), None))
    );
    assert_eq!(middle.map(|landing| landing.rect), Some(left));

    let below = tree.landing(left.width / 2.0, 880.0, AREA, None);
    assert_eq!(below.map(|landing| landing.edge), Some(Some(Edge::Bottom)));
    assert!(below.is_some_and(|landing| close(landing.rect.y, 450.0)));

    // No room for three across: the edge lands on the pane itself.
    let wide = Rect::sized(2.0 * LEAST_PANE.0 + GUTTER, 900.0);
    let mut narrow = PaneTree::new();
    let _ = narrow.split(PaneId(0), Edge::Right, wide);
    let edge = narrow.landing(LEAST_PANE.0 - 5.0, 450.0, wide, None);
    assert_eq!(edge.map(|landing| landing.edge), Some(None));
    assert_eq!(
        tree.landing(left.width + GUTTER / 2.0, 450.0, AREA, None),
        None
    );
}

#[test]
fn a_dragged_pane_lands_on_others_but_never_on_itself() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let right = rect_of(&tree, PaneId(1));
    let on_itself = tree.landing(right.x + 100.0, 450.0, AREA, Some(PaneId(1)));
    assert_eq!(on_itself, None);
    let under = tree.landing(100.0, 880.0, AREA, Some(PaneId(1)));
    assert_eq!(under.map(|landing| landing.edge), Some(Some(Edge::Bottom)));
}

#[test]
fn the_arrows_move_to_the_nearest_pane_that_way() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let _ = tree.split(PaneId(1), Edge::Bottom, AREA);
    // 0 on the left; 1 over 2 on the right.
    assert_eq!(
        tree.neighbour(PaneId(0), Edge::Right, AREA),
        Some(PaneId(1))
    );
    assert_eq!(tree.neighbour(PaneId(2), Edge::Left, AREA), Some(PaneId(0)));
    assert_eq!(
        tree.neighbour(PaneId(1), Edge::Bottom, AREA),
        Some(PaneId(2))
    );
    assert_eq!(tree.neighbour(PaneId(2), Edge::Top, AREA), Some(PaneId(1)));
    assert_eq!(tree.neighbour(PaneId(0), Edge::Left, AREA), None);
    assert_eq!(tree.neighbour(PaneId(0), Edge::Top, AREA), None);
}

#[test]
fn a_tree_reads_back_as_it_was_written() {
    let mut tree = PaneTree::new();
    let _ = tree.split(PaneId(0), Edge::Right, AREA);
    let _ = tree.split(PaneId(1), Edge::Bottom, AREA);
    let gutter = tree.gutters(AREA).remove(0);
    tree.drag_gutter(&gutter.id, 600.0, AREA);
    let text = tree.to_string();
    let read: PaneTree = text.parse().unwrap_or_default();
    assert_eq!(read.to_string(), text);
    assert_eq!(read.focused(), PaneId(2));
    assert_eq!(rect_of(&read, PaneId(0)), rect_of(&tree, PaneId(0)));
    // New panes take numbers the tree read does not hold.
    let mut read = read;
    assert_eq!(read.split(PaneId(0), Edge::Bottom, AREA), Some(PaneId(3)));
}

#[test]
fn text_that_is_no_tree_is_refused() {
    for text in [
        "",
        "0",
        "0|",
        "0|a[1@1]",
        "0|a[1@0.5,1@0.5]",
        "0|d[1@0.5,2@x]",
        "0|0 junk",
    ] {
        assert!(text.parse::<PaneTree>().is_err(), "{text}");
    }
    let lone: Result<PaneTree, _> = "7|0".parse();
    assert_eq!(lone.map(|tree| tree.focused()), Ok(PaneId(0)));
}

#[test]
fn four_panes_grid_on_an_ordinary_window() {
    // Open beside in turn: right, below, then the tall left pane
    // below, as the root tries the largest pane when the focused
    // one is too small. Four chats, two by two, none too small.
    let area = Rect::sized(1200.0, 800.0);
    let mut tree = PaneTree::new();
    let right = tree.split(PaneId(0), Edge::Right, area).expect("second");
    let _ = tree.split(right, Edge::Bottom, area).expect("third");
    let _ = tree.split(PaneId(0), Edge::Bottom, area).expect("fourth");
    assert_eq!(tree.panes().len(), 4);
    for tile in tree.tiles(area) {
        assert!(tile.rect.width >= LEAST_PANE.0 - 0.5, "{tile:?}");
        assert!(tile.rect.height >= LEAST_PANE.1 - 0.5, "{tile:?}");
    }
}
