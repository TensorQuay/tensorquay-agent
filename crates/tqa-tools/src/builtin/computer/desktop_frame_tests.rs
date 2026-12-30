//! The frame rule of the desktop driver (TOOL-U-139, TOOL-U-142): a tree box outside the focused window draws no
//! mark, and the frame is the window's real client area, so a menu at the top of a managed window keeps its box.
use std::sync::Arc;

use super::{
    a11y::{A11y, Late, Node, Reach, Unreachable, Window},
    desktop::{Desktop, OwnBrowser},
    desktop_support::{Display, Page, TestResult, Tree, desktop, node},
    driver::{DriverError, ScreenDriver, Unsure},
    raster::Rect,
    x11::XDo,
};

// TEST: TOOL-U-139
#[tokio::test]
async fn tool_u_139_a_tree_box_outside_its_window_draws_no_mark() -> TestResult {
    // A GTK4 window (Nautilus in the agent eval, 6 Nov 2026) at (390, 250): one button's box is where it is drawn,
    // two come back relative to the window and land in the screen's corner, where every mark piled up.
    let display = Display::framed("52428807", 311, "Documents", (390, 250, 890, 550));
    let placed = |handle: &str, extents| Node {
        extents: Some(extents),
        ..node("push button", handle, &["sensitive"], None, handle)
    };
    let tree = Tree {
        window: Some(Window {
            handle: ":1.5/frame".into(),
            title: "Documents".into(),
            nodes: vec![
                placed(":1.5/new", (1100, 262, 32, 32)),
                placed(":1.5/menu", (0, 12, 32, 32)),
                placed(":1.5/view", (4, 60, 120, 24)),
            ],
            place: Some((390, 250, 890, 550)),
            partial: false,
        }),
        ..Tree::default()
    };
    let (desktop, _) = desktop(&display, tree, None);
    let snapshot = desktop.snapshot().await?;
    let boxes: Vec<(&str, bool)> = snapshot
        .elements
        .iter()
        .map(|element| (element.name.as_str(), element.rect.is_some()))
        .collect();
    assert_eq!(
        boxes,
        [
            (":1.5/new", true),
            (":1.5/menu", false),
            (":1.5/view", false)
        ],
        "every element stays listed (its own action still works); only a box inside the window is drawn"
    );
    Ok(())
}

// TEST: TOOL-U-142
#[tokio::test]
async fn tool_u_142_a_menu_at_the_top_of_a_managed_window_keeps_its_box() -> TestResult {
    // Under the Desktop's window manager xdotool reports a window at its frame's origin plus its inner offset: Mousepad's
    // client area at (320, 167) read as (321, 187) (14 Nov 2026, the desktop probe: "menu File has no box"). The
    // frame rule (TOOL-U-139) then cut every element in the top 20 px, the menu bar and the tool bar. The frame is the
    // window's real client area, so a top-edge menu keeps its box and a box far outside the window still loses it.
    let display = Display::managed(
        "16777219",
        311,
        "Mousepad",
        (321, 187, 640, 480),
        (320, 167, 640, 480),
    );
    let placed = |role: &str, handle: &str, extents| Node {
        extents: Some(extents),
        ..node(role, handle, &["sensitive"], None, handle)
    };
    let tree = Tree {
        window: Some(Window {
            handle: ":1.5/frame".into(),
            title: "Mousepad".into(),
            nodes: vec![
                placed("menu", ":1.5/file", (328, 169, 44, 22)),
                placed("push button", ":1.5/save", (340, 200, 32, 32)),
                placed("push button", ":1.5/stray", (0, 12, 32, 32)),
            ],
            place: Some((390, 250, 890, 550)),
            partial: false,
        }),
        ..Tree::default()
    };
    let (desktop, _) = desktop(&display, tree, None);
    let snapshot = desktop.snapshot().await?;
    let boxes: Vec<(&str, bool)> = snapshot
        .elements
        .iter()
        .map(|element| (element.name.as_str(), element.rect.is_some()))
        .collect();
    assert_eq!(
        boxes,
        [
            (":1.5/file", true),
            (":1.5/save", true),
            (":1.5/stray", false)
        ],
        "the menu at the window's top edge keeps its box; a box in the screen's corner still loses it"
    );
    Ok(())
}

// TEST: TOOL-U-178
#[tokio::test]
async fn tool_u_178_the_window_in_front_says_where_its_password_fields_are() -> TestResult {
    let placed = |role: &str, handle: &str, extents| Node {
        extents: Some(extents),
        ..node(role, handle, &["sensitive"], None, handle)
    };
    let tree = || Tree {
        window: Some(Window {
            handle: ":1.5/frame".into(),
            title: "Sign in".into(),
            nodes: vec![
                placed("text", ":1.5/name", (420, 300, 200, 30)),
                placed("password text", ":1.5/password", (420, 340, 200, 30)),
            ],
            place: Some((390, 250, 890, 550)),
            partial: false,
        }),
        ..Tree::default()
    };
    let display = Display::framed("52428807", 311, "Sign in", (390, 250, 890, 550));
    let page = Arc::new(Page::default());
    let (alone, _) = desktop(&display, tree(), None);
    let own = Rect::new(420, 340, 200, 30);
    let found = alone.password_fields().await?;
    assert_eq!(
        (found.fields, found.unsure, found.silent),
        (own.into_iter().collect(), None, false),
        "an application's own, not its other fields"
    );
    // The browser behind it is on the picture too, perhaps in sight: its page is asked as well.
    let (application, _) = desktop(&display, tree(), Some(&page));
    assert_eq!(
        application.password_fields().await?.fields,
        [own, Page::password()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
    );
    // The desktop's browser in front: its page answers.
    let display = Display::focused("4194307", Some(4_000), "Form - Chromium");
    let (browser, _) = desktop(&display, Tree::default(), Some(&page));
    assert_eq!(
        browser.password_fields().await?.fields,
        Page::password().into_iter().collect::<Vec<_>>()
    );
    Ok(())
}

/// A sign-in window at (390, 250), as its tree says too, whose name and password fields stand at these places.
fn sign_in(name: (i32, i32, i32, i32), password: (i32, i32, i32, i32)) -> Tree {
    let placed = |role: &str, handle: &str, extents| Node {
        extents: Some(extents),
        ..node(role, handle, &["sensitive"], None, handle)
    };
    Tree {
        window: Some(Window {
            handle: ":1.5/frame".into(),
            title: "Sign in".into(),
            nodes: vec![
                placed("text", ":1.5/name", name),
                placed("password text", ":1.5/password", password),
            ],
            place: Some((390, 250, 890, 550)),
            partial: false,
        }),
        ..Tree::default()
    }
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_password_field_whose_place_is_not_sure_is_said() -> TestResult {
    let framed = || Display::framed("52428807", 311, "Sign in", (390, 250, 890, 550));
    let good = (420, 300, 200, 30);
    for (what, display, tree) in [
        (
            "a GTK4 window's boxes, told from its corner",
            framed(),
            sign_in((30, 50, 200, 30), (30, 90, 200, 30)),
        ),
        (
            "the same where the password's own box lands in the window by chance",
            framed(),
            sign_in((30, 50, 200, 30), (400, 260, 200, 30)),
        ),
        (
            "every box in the window by chance, but the tree puts the window itself in the screen's corner",
            framed(),
            {
                let mut tree = sign_in((420, 300, 200, 30), (420, 340, 200, 30));
                if let Some(window) = &mut tree.window {
                    window.place = Some((0, 0, 890, 550));
                }
                tree
            },
        ),
        (
            "half under the window's lower edge",
            framed(),
            sign_in(good, (420, 790, 200, 30)),
        ),
        ("no size", framed(), sign_in(good, (420, 340, 0, 0))),
        (
            "a window whose own place can't be read",
            Display::focused("52428807", Some(311), "Sign in"),
            sign_in(good, (420, 340, 200, 30)),
        ),
    ] {
        let (desktop, _) = desktop(&display, tree, None);
        let found = desktop.password_fields().await?;
        assert_eq!(found.unsure, Some(Unsure::NoPlace), "{what}");
    }
    Ok(())
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_window_that_does_not_say_its_fields_is_said() -> TestResult {
    // Such a window is saved, and the answer says so (decided on 25 Dec 2026). It has no tree (a game); its tree was
    // cut short (a large table); it is the browser's own second window, whose tree doesn't tell a password field from
    // another.
    let whole = || sign_in((420, 300, 200, 30), (420, 340, 200, 30));
    let mut cut = whole();
    if let Some(window) = &mut cut.window {
        window.partial = true;
    }
    let page = Arc::new(Page::default());
    let display = Display::framed("52428807", 4_000, "Sign in", (390, 250, 890, 550));
    for (tree, browser, silent) in [
        (Tree::default(), None, true),
        (cut, None, true),
        (whole(), Some(&page), true),
        (whole(), None, false),
    ] {
        let (desktop, _) = desktop(&display, tree, browser);
        let found = desktop.password_fields().await?;
        assert_eq!((found.silent, found.unsure), (silent, None));
    }
    // One that has a tree but doesn't answer now: nothing is saved.
    let (desktop, _) = desktop(
        &display,
        Tree {
            stalled: true,
            ..Tree::default()
        },
        None,
    );
    let found = desktop.password_fields().await?;
    assert_eq!(found.unsure, Some(Unsure::Unanswered));
    Ok(())
}

// TEST: TOOL-U-192
#[tokio::test]
async fn tool_u_192_without_an_accessibility_bus_no_window_can_say_its_fields() -> TestResult {
    // Nothing answers for any window, now or later: that is a window that can't say its fields, not one that is slow.
    let display = Display::framed("52428807", 311, "Terminal", (390, 250, 890, 550));
    let desktop = Desktop::new(None, XDo::new(display.clone()), Arc::new(Unreachable), None);
    let found = desktop.password_fields().await?;
    assert_eq!((found.silent, found.unsure), (true, None));
    Ok(())
}

/// A bus that is there from the second time on it is reached for.
struct Second(std::sync::atomic::AtomicU32);

#[async_trait::async_trait]
impl Reach for Second {
    async fn reach(&self) -> Result<Arc<dyn A11y>, DriverError> {
        if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            return Err(DriverError::Unavailable("no bus yet".into()));
        }
        let tree = sign_in((420, 300, 200, 30), (420, 340, 200, 30));
        Ok(Arc::new(tree))
    }
}

// TEST: TOOL-U-192
#[tokio::test]
async fn tool_u_192_a_bus_that_came_late_is_found_at_the_next_saving() -> TestResult {
    let display = Display::framed("52428807", 311, "Sign in", (390, 250, 890, 550));
    let late = Arc::new(Late::new(Box::new(Second(0.into()))));
    let desktop = Desktop::new(None, XDo::new(display.clone()), late, None);
    let first = desktop.password_fields().await?;
    assert_eq!((first.silent, first.fields.len()), (true, 0));
    // The same session, a moment later: the window says its fields, and the password is covered.
    for _ in 0..2 {
        let found = desktop.password_fields().await?;
        assert_eq!((found.silent, found.unsure), (false, None));
        assert_eq!(found.fields.len(), 1);
    }
    Ok(())
}

// TEST: TOOL-U-179
#[tokio::test]
async fn tool_u_179_a_browser_behind_that_does_not_answer_is_said_unless_it_ended() -> TestResult {
    let display = Display::framed("52428807", 311, "Sign in", (390, 250, 890, 550));
    let place = (420, 340, 200, 30);
    // This test's own process runs; no process has the largest number.
    for (pid, unsure) in [
        (std::process::id(), Some(Unsure::Unanswered)),
        (u32::MAX, None),
    ] {
        let desktop = Desktop::new(
            Some(OwnBrowser {
                driver: Arc::new(Page {
                    silenced: true,
                    ..Page::default()
                }),
                pid,
            }),
            XDo::new(display.clone()),
            Arc::new(sign_in((420, 300, 200, 30), place)),
            None,
        );
        let found = desktop.password_fields().await?;
        assert_eq!(found.unsure, unsure, "{pid}");
        assert_eq!(found.fields.len(), 1);
    }
    Ok(())
}
