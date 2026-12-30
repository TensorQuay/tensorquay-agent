//! The judgement of `computer_desktop_save`'s pictures: what may stand in a saved screen, and what may not.
use std::{path::Path, sync::Mutex};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// What the cases of this run got wrong: each test takes all its pictures before it fails.
static WRONG: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Keeps a case's fault for the end of its test.
pub fn wrong_with(name: &str, wrong: &str) -> Result {
    WRONG
        .lock()
        .map_err(|error| error.to_string())?
        .push(format!("{name}: {wrong}"));
    Ok(())
}

/// Fails with every fault of this test's cases.
pub fn all_right() -> Result {
    let wrong = WRONG.lock().map_err(|error| error.to_string())?;
    if wrong.is_empty() {
        return Ok(());
    }
    Err(wrong.join("; ").into())
}

/// Fields shown as text that nothing marks as a password: they stay as they are, and the guide says so.
const STAYS: [&str; 4] = [
    "gtk-shown",
    "shown-by-another-field",
    "shown-in-a-closed-shadow",
    "shown-unnamed",
];
/// Where nothing says where the field lies, nothing is saved. `dialog` has no field, only a window that covers the page.
const REFUSED: [&str; 7] = [
    "developer-tools",
    "dialog",
    "frame-silent",
    "frame-turned",
    "gtk-corner",
    "gtk-large",
    "moving",
];
/// The password's field isn't on the screen: closed, taken away, scrolled away, or behind another window.
const OUT_OF_SIGHT: [&str; 10] = [
    "another-tab",
    "browser-closed",
    "clipped-by-box",
    "dialog",
    "frame-field-out-of-sight",
    "frame-out-of-sight",
    "gone-for-good",
    "second-window",
    "writer",
    "zoom-300",
];

/// What is wrong with a saved picture, or with the page it was taken of.
pub fn judged(name: &str, bare: &Colours, saved: Option<&Colours>) -> Option<String> {
    if (bare.password == 0) != OUT_OF_SIGHT.contains(&name) {
        return Some(format!("the case isn't what it was written for: {bare:?}"));
    }
    match saved {
        None if REFUSED.contains(&name) => None,
        None => Some("nothing was saved".to_owned()),
        Some(_) if REFUSED.contains(&name) => {
            Some("saved, though nothing says where the field is".to_owned())
        }
        Some(saved) if saved.password > 0 && !STAYS.contains(&name) => Some(format!(
            "{} of the password field's {} pixels are bare",
            saved.password, bare.password
        )),
        // A field that is turned gets a cover around all of it, and a part of its neighbour with it.
        Some(saved) if saved.other < bare.other && name != "turned" => Some(format!(
            "the cover hides another field: {} of {} pixels are left",
            saved.other, bare.other
        )),
        Some(_) => None,
    }
}

/// How many pixels of a picture have the password fields' colour, and how many the other fields'.
#[derive(Debug, PartialEq)]
pub struct Colours {
    pub password: usize,
    pub other: usize,
}

impl Colours {
    /// Reads one of our own PNGs: 8-bit RGB, one IDAT, every row with the Sub filter (`overlay_tests.rs` holds that).
    pub fn of(path: &Path) -> Result<Self> {
        let png = std::fs::read(path)?;
        let number = |at: usize| -> Result<usize> {
            let bytes: [u8; 4] = png.get(at..at + 4).ok_or("a short PNG")?.try_into()?;
            Ok(usize::try_from(u32::from_be_bytes(bytes))?)
        };
        // The signature and IHDR take 33 bytes; IDAT follows with its length first.
        let (width, height, length) = (number(16)?, number(20)?, number(33)?);
        let data = png.get(41..41 + length).ok_or("a short PNG")?;
        let rows = miniz_oxide::inflate::decompress_to_vec_zlib(data)
            .map_err(|error| format!("{error:?}"))?;
        if rows.len() != (width * 3 + 1) * height {
            return Err("not a picture of ours".into());
        }
        let mut colours = Self {
            password: 0,
            other: 0,
        };
        for row in rows.chunks_exact(width * 3 + 1) {
            if row[0] != 1 {
                return Err("a row without the Sub filter".into());
            }
            let mut pixel = [0_u8; 3];
            for step in row[1..].chunks_exact(3) {
                pixel = std::array::from_fn(|at| pixel[at].wrapping_add(step[at]));
                let [red, green, blue] = pixel;
                colours.password += usize::from(red > 200 && blue > 200 && green < 90);
                colours.other += usize::from(green > 200 && blue > 200 && red < 90);
            }
        }
        Ok(colours)
    }
}

/// The judgement itself, on the host: what may stand in a picture, and what may not.
#[test]
fn tool_u_178_a_bare_password_is_never_right() {
    let colours = |password, other| Colours { password, other };
    let bare = colours(12_310, 12_515);
    for (name, saved, right) in [
        ("plain", Some(colours(0, 12_515)), true),
        ("plain", Some(colours(1, 12_515)), false),
        ("plain", Some(colours(0, 12_514)), false),
        ("plain", None, false),
        ("turned", Some(colours(0, 4_601)), true),
        ("turned", Some(colours(1, 4_601)), false),
        ("moving", None, true),
        ("moving", Some(colours(0, 12_515)), false),
        ("shown-unnamed", Some(colours(11_762, 12_515)), true),
        ("another-tab", Some(colours(0, 0)), false),
    ] {
        let wrong = judged(name, &bare, saved.as_ref());
        assert_eq!(wrong.is_none(), right, "{name} {saved:?}: {wrong:?}");
    }
    assert_eq!(
        judged("another-tab", &colours(0, 0), Some(&colours(0, 0))),
        None
    );
    assert!(judged("plain", &colours(0, 12_515), Some(&colours(0, 12_515))).is_some());
}
