//! TOOL-U-178 to TOOL-U-180 on the Desktop image's real display (18.7.0): what of a password field is left in a saved
//! screen. Every password field stands on magenta and every other field on cyan, so a picture judges itself: magenta in
//! it is a field that wasn't covered, and less cyan than on the screen is a cover that hides something else. Run on the
//! Desktop image's display, never on the host.
use std::{
    future::Future,
    io::Write as _,
    path::{Path, PathBuf},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use tqa_tools::{
    Tool, ToolContext, ToolError, ToolLimits, WorkspaceRoot,
    builtin::{
        Computer,
        computer::{
            LocalClock, View,
            a11y::atspi_tree::AtspiTree,
            cdp::{BROWSER_SCRATCH, Browser},
            desktop::{Desktop, OwnBrowser},
            driver::ScreenDriver as _,
            framebuffer::{Framebuffer, SCREEN_FILE},
            x11::{Process, XDo},
        },
    },
};
use tqa_types::{Clock, Sleeper};

#[path = "computer_desktop_save/judge.rs"]
mod judge;
use judge::{Colours, all_right, judged, wrong_with};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Real;
impl Clock for Real {
    fn now(&self) -> Instant {
        Instant::now()
    }
}
impl Sleeper for Real {
    fn sleep(&self, duration: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(tokio::time::sleep(duration))
    }
}
struct Minute;
impl LocalClock for Minute {
    fn minute(&self) -> Option<String> {
        Some("2026-12-27-1200".into())
    }
}

struct Stage {
    tool: Computer,
    cx: ToolContext,
    driver: Arc<Desktop>,
    name: String,
    workspace: PathBuf,
}

const PASSWORD: &str =
    "border:0;outline:0;background:%23f0f;width:300px;height:40px;font-size:24px";
const OTHER: &str = "border:0;outline:0;background:%230ff;width:300px;height:40px;font-size:24px";

fn out() -> PathBuf {
    std::env::var_os("TQA_SAVE_OUT").map_or_else(std::env::temp_dir, PathBuf::from)
}

/// The browser on `body`, in front, started as `browser` says.
async fn page(name: &str, browser: &str, body: &str) -> Result<Stage> {
    let root = std::env::temp_dir().join(format!("tqa-save-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace)?;
    let profile = Path::new(BROWSER_SCRATCH).join(name);
    let _ = std::fs::remove_dir_all(&profile);
    // The window's room around the page, in screen pixels, stands in the title: the two numbers `boxes.rs` judges by.
    let title = "const s=()=>{document.title='Probe beside '+Math.round(outerWidth-innerWidth*devicePixelRatio)+' above '+Math.round(outerHeight-innerHeight*devicePixelRatio)+' ratio '+devicePixelRatio};s();setInterval(s,200)";
    let html = format!(
        "<!doctype html><title>Probe</title><body style='margin:0;font:20px sans-serif'>{body}<script>{title}</script>"
    )
    .replace("%23", "#");
    let file = root.join("page.html");
    std::fs::write(&file, html)?;
    let url = format!("file://{}", file.display());
    let browser = Browser::launch_at(Path::new(browser), &profile, &url).await?;
    let pid = browser.pid().ok_or("the browser has no process")?;
    let driver = Arc::new(Desktop::new(
        Some(OwnBrowser {
            driver: Arc::new(browser),
            pid,
        }),
        XDo::new(Arc::new(Process)),
        Arc::new(AtspiTree::connect().await?),
        Some(Framebuffer::new(Path::new(SCREEN_FILE))),
    ));
    let cx = ToolContext {
        workspace: WorkspaceRoot::open(&workspace)?,
        cancel: CancellationToken::new(),
        clock: Arc::new(Real),
        sleeper: Arc::new(Real),
        env_allow: vec![],
        limits: ToolLimits::RECOMMENDED,
        memory: None,
    };
    let stage = Stage {
        tool: Computer::with_files(driver.clone(), View::default(), Arc::new(Minute)),
        cx,
        driver,
        name: name.to_owned(),
        workspace,
    };
    stage.until("Probe beside").await?;
    tokio::time::sleep(Duration::from_millis(700)).await;
    Ok(stage)
}

impl Stage {
    async fn act(&self, fields: Value) -> std::result::Result<String, ToolError> {
        let mut call = json!({"action": null, "ref": null, "text": null, "keys": null, "ms": null, "direction": null, "amount": null});
        if let (Some(call), Value::Object(fields)) = (call.as_object_mut(), fields) {
            call.extend(fields);
        }
        self.tool
            .call(call, &self.cx)
            .await
            .map(|output| output.text)
    }

    async fn key(&self, keys: &str) -> Result {
        self.act(json!({"action": "key", "keys": keys})).await?;
        tokio::time::sleep(Duration::from_millis(900)).await;
        Ok(())
    }

    async fn until(&self, wanted: &str) -> Result<String> {
        let mut last = String::new();
        for _ in 0..75 {
            match self.act(json!({"action": "observe"})).await {
                Ok(seen) if seen.contains(wanted) => return Ok(seen),
                Ok(seen) => last = seen,
                Err(error) => last = error.to_string(),
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err(format!("never saw {wanted}: {last}").into())
    }

    /// Saves the screen, and beside it the bare one as the control; says what the tool said, and judges the picture.
    async fn save(&self) -> Result {
        let title = self
            .act(json!({"action": "observe"}))
            .await
            .unwrap_or_else(|error| error.to_string());
        let title: String = title.lines().take(3).collect::<Vec<_>>().join(" / ");
        std::fs::write(
            out().join(format!("{}-bare.png", self.name)),
            self.driver.screen().await?.png(),
        )?;
        let bare = Colours::of(&out().join(format!("{}-bare.png", self.name)))?;
        let mut saved = None;
        let said = match self.act(json!({"action": "save_screen"})).await {
            Ok(said) => {
                std::fs::copy(
                    self.workspace.join("screenshots/2026-12-27-1200.png"),
                    out().join(format!("{}-saved.png", self.name)),
                )?;
                saved = Some(Colours::of(
                    &out().join(format!("{}-saved.png", self.name)),
                )?);
                said
            }
            Err(error) => {
                assert!(
                    !self
                        .workspace
                        .join("screenshots/2026-12-27-1200.png")
                        .exists()
                );
                format!("REFUSED {error}")
            }
        };
        writeln!(std::io::stdout(), "CASE {} | {title} | {said}", self.name)?;
        let wrong = judged(&self.name, &bare, saved.as_ref());
        writeln!(
            std::io::stdout(),
            "JUDGED {} | {bare:?} | {saved:?} | {}",
            self.name,
            wrong.as_deref().unwrap_or("right")
        )?;
        if let Some(wrong) = wrong {
            wrong_with(&self.name, &wrong)?;
        }
        Ok(())
    }
}

impl Stage {
    /// Five looks and five savings, each timed.
    async fn took(&self, tabs: &str) -> Result {
        for action in ["observe", "save_screen"] {
            let mut times = [0; 5];
            for time in &mut times {
                let start = Instant::now();
                self.act(json!({"action": action})).await?;
                *time = start.elapsed().as_millis();
            }
            writeln!(std::io::stdout(), "TOOK {tabs} {action} {times:?} ms")?;
        }
        Ok(())
    }
}

const CHROMIUM: &str = "/usr/bin/chromium";

fn field(attributes: &str) -> String {
    format!("<input {attributes} value=SECRETsecret style='{PASSWORD}'>")
}

fn form(attributes: &str) -> String {
    format!(
        "<div style='padding:40px'><h1>Sign in</h1><p><input value=ana style='{OTHER}'><p>{}</div>",
        field(attributes)
    )
}

/// Pages with a password field, each where a cover could miss it.
fn pages() -> Vec<(&'static str, String)> {
    let password = form("type=password");
    let long = |inner: &str, script: &str| {
        format!(
            "<div style='height:1500px'></div>{inner}<div style='height:1500px'></div><script>{script}</script>"
        )
    };
    vec![
        ("plain", password.clone()),
        (
            "shown-named",
            form("type=text autocomplete=current-password"),
        ),
        ("shown-unnamed", form("type=text")),
        ("scrolled", long(&password, "scrollTo(0,1400)")),
        (
            "half-above",
            long(
                &password,
                "scrollTo(0,document.querySelectorAll('input')[1].getBoundingClientRect().top+20)",
            ),
        ),
        (
            "fixed",
            format!(
                "<div style='position:fixed;top:200px;left:300px'>{password}</div><div style='height:3000px'></div><script>scrollTo(0,900)</script>"
            ),
        ),
        (
            "inner-scroll",
            format!(
                "<div id=b style='margin:60px;height:300px;overflow:auto'><div style='height:900px'></div>{password}<div style='height:900px'></div></div><script>b.scrollTop=880</script>"
            ),
        ),
        (
            "clipped-by-box",
            format!(
                "<div id=b style='margin:60px;height:300px;overflow:auto'><div style='height:900px'></div>{password}<div style='height:900px'></div></div><script>b.scrollTop=0</script>"
            ),
        ),
        (
            "scaled",
            format!("<div style='transform:scale(1.5);transform-origin:0 0'>{password}</div>"),
        ),
        (
            "turned",
            format!("<div style='margin:200px;transform:rotate(20deg)'>{password}</div>"),
        ),
        (
            "shadow",
            format!(
                "<div id=h></div><script>h.attachShadow({{mode:'closed'}}).innerHTML=`{password}`</script>"
            ),
        ),
        (
            "frame",
            format!("<iframe width=700 height=400 srcdoc=\"{password}\"></iframe>"),
        ),
        (
            "dialog",
            format!("{password}<script>setTimeout(()=>alert('Sure?'),2500)</script>"),
        ),
        (
            "moving",
            format!(
                "<div id=m style='position:absolute'>{password}</div><script>let n=0;setInterval(()=>{{n=(n+4)%400;m.style.left=n+'px'}},16)</script>"
            ),
        ),
        (
            "two",
            format!(
                "{password}{}",
                form("type=password autocomplete=new-password")
            ),
        ),
    ]
}

#[tokio::test]
#[ignore = "runs on the Desktop image's display"]
async fn page_cases() -> Result {
    for (name, body) in pages() {
        let stage = page(name, CHROMIUM, &body).await?;
        if name == "dialog" {
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        stage.save().await?;
    }
    all_right()
}

/// A password field that a script turns into text, as a "show" button does.
fn shown(field: &str) -> String {
    format!("<script>setTimeout(()=>{{{field}.type='text'}},2000)</script>")
}

/// Where the frames' pages are served: at 127.0.0.1 and at localhost, two sites, so another process holds each.
const PORT: &str = "8791";

/// The pages the frames show, by name.
fn served() -> Vec<(&'static str, String)> {
    let password = form("type=password");
    vec![
        ("form.html", password.clone()),
        (
            "long.html",
            format!(
                "<div style='height:900px'></div>{password}<div style='height:900px'></div><script>onload=()=>scrollTo(0,880)</script>"
            ),
        ),
        (
            "far.html",
            format!("<div style='height:900px'></div>{password}"),
        ),
        (
            "around.html",
            format!(
                "{}<iframe style='border:9px solid;margin:10px' width=500 height=290 src=http://localhost:{PORT}/form.html></iframe>",
                field("type=password")
            ),
        ),
        (
            "around-same.html",
            "<iframe style='border:9px solid;margin:10px' width=500 height=330 src=form.html></iframe>".into(),
        ),
        ("shown.html", format!("{password}{}", shown("document.querySelectorAll('input')[1]"))),
        ("silent.html", format!("{password}<script>setTimeout(()=>{{for(;;);}},2000)</script>")),
        ("text.html", "<p>nothing".into()),
    ]
}

/// Pages whose password field stands in a frame.
fn framed() -> Vec<(&'static str, String, &'static [&'static str])> {
    let frame = |name: &str, style: &str| {
        format!(
            "<iframe width=700 height=400 style='margin:30px;{style}' src=http://127.0.0.1:{PORT}/{name}></iframe>"
        )
    };
    let long = |inner: &str| {
        format!(
            "<div style='height:900px'></div>{inner}<div style='height:900px'></div><script>scrollTo(0,880)</script>"
        )
    };
    let zoom: &[&str] = &["ctrl+plus", "ctrl+plus"];
    vec![
        ("frame-elsewhere", frame("form.html", ""), &[]),
        ("frame-in-frame", frame("around.html", ""), &[]),
        ("frame-same-in-frame", frame("around-same.html", ""), &[]),
        (
            "frame-in-srcdoc",
            format!(
                "<iframe width=800 height=480 srcdoc=\"{}\"></iframe>",
                frame("form.html", "")
            ),
            &[],
        ),
        ("frame-scrolled", long(&frame("long.html", "")), &[]),
        ("frame-zoomed", frame("form.html", "border:7px solid"), zoom),
        (
            "frame-in-frame-zoomed",
            long(&frame("around.html", "border:7px solid")),
            zoom,
        ),
        (
            "frame-same-zoomed",
            format!(
                "<iframe width=700 height=400 srcdoc=\"{}\"></iframe>",
                form("type=password")
            ),
            zoom,
        ),
        (
            "frame-scaled",
            frame("form.html", "transform:scale(1.4);transform-origin:0 0"),
            &[],
        ),
    ]
}

/// Pages with a frame that is turned, out of sight, silent, dead, one of many, or no page at all.
fn odd_frames() -> Vec<(&'static str, String, &'static [&'static str])> {
    let frame = |name: &str, style: &str| {
        format!(
            "<iframe width=700 height=400 style='margin:30px;{style}' src=http://127.0.0.1:{PORT}/{name}></iframe>"
        )
    };
    vec![
        (
            "frame-turned",
            frame("form.html", "margin:120px;transform:rotate(15deg)"),
            &[],
        ),
        ("frame-field-out-of-sight", frame("far.html", ""), &[]),
        (
            "frame-out-of-sight",
            format!(
                "<div style='height:3000px'></div>{}",
                frame("silent.html", "")
            ),
            &[],
        ),
        ("frame-silent", frame("silent.html", ""), &[]),
        (
            "frame-dead",
            format!(
                "{}<iframe src=http://127.0.0.1:9/></iframe>",
                form("type=password")
            ),
            &[],
        ),
        (
            "frame-many",
            format!(
                "{}{}",
                form("type=password"),
                format!(
                    "<iframe width=60 height=30 src=http://127.0.0.1:{PORT}/text.html></iframe>"
                )
                .repeat(40)
            ),
            &[],
        ),
        (
            "frame-in-shadow",
            format!(
                "<div id=h></div><script>h.attachShadow({{mode:'closed'}}).innerHTML=`{}`</script>",
                frame("form.html", "")
            ),
            &[],
        ),
        (
            "frame-pdf",
            format!(
                "{}<embed src=http://127.0.0.1:{PORT}/one.pdf type=application/pdf width=500 height=300>",
                form("type=password")
            ),
            &[],
        ),
    ]
}

/// Pages whose private field shows its text: one that was a password input, or one its page names.
fn revealed() -> Vec<(&'static str, String, &'static [&'static str])> {
    vec![
        (
            "shown-by-a-button",
            format!(
                "{}{}",
                form("type=password"),
                shown("document.querySelectorAll('input')[1]")
            ),
            &[],
        ),
        (
            "shown-in-a-frame",
            format!(
                "<iframe width=700 height=400 src=http://127.0.0.1:{PORT}/shown.html></iframe>"
            ),
            &[],
        ),
        (
            "shown-in-a-shadow",
            format!(
                "<div id=h></div><script>const r=h.attachShadow({{mode:'open'}});r.innerHTML=`{}`;r.querySelectorAll('input')[1].focus()</script>{}",
                form("type=password"),
                shown("r.querySelectorAll('input')[1]")
            ),
            &[],
        ),
        (
            "shown-code",
            form("type=text autocomplete=one-time-code"),
            &[],
        ),
        ("shown-card", form("type=text autocomplete=cc-number"), &[]),
        (
            "shown-card-code",
            form("type=tel autocomplete='billing cc-csc'"),
            &[],
        ),
        (
            "shown-in-a-closed-shadow",
            format!(
                "<div id=h></div><script>const r=h.attachShadow({{mode:'closed'}});r.innerHTML=`{}`</script>{}",
                form("type=password"),
                shown("r.querySelectorAll('input')[1]")
            ),
            &[],
        ),
    ]
}

/// A form drawn anew somewhere else.
const FAR: &str = "margin-left:500px;margin-top:300px";

fn beside(name: &str) -> String {
    format!("<p><input {name} value=ana style='{OTHER}'>")
}

/// A form with a field on cyan above the password's and one below it.
fn between(password: &str, style: &str) -> String {
    let (above, below) = (beside("name=user"), beside(""));
    format!("<div style='padding:40px;{style}'>{above}<p>{password}{below}</div>")
}

/// A password input that goes and leaves its place to a hidden twin.
fn twin() -> String {
    let hidden = field("type=text").replacen(PASSWORD, &format!("{PASSWORD};display:none"), 1);
    let both = format!("{}{hidden}", field("type=password"));
    format!(
        "<div id=f>{}</div><script>setTimeout(()=>{{const [,a,b]=f.querySelectorAll('input');a.style.display='none';b.style.display=''}},2000)</script>",
        between(&both, "")
    )
}

/// A password input that goes, and a moment later another field comes.
fn later() -> String {
    format!(
        "<div id=f>{}</div><script>setTimeout(()=>{{const p=f.querySelectorAll('input')[1],s=p.nextSibling,h=p.parentNode;p.remove();setTimeout(()=>{{const t=document.createElement('p');t.innerHTML=`{}`;h.insertBefore(t.firstChild,s)}},300)}},2000)</script>",
        between(&field("type=password"), ""),
        field("type=text")
    )
}

/// Pages that put another field in the password field's place to show it, as many do that draw their form anew. The
/// fields on cyan beside it must stay as they are.
fn replaced() -> Vec<(&'static str, String, &'static [&'static str])> {
    let page = |before: &str, after: &str| {
        let before = between(before, "");
        format!(
            "<div id=f>{before}</div><script>setTimeout(()=>{{f.innerHTML=`{after}`}},2000)</script>"
        )
    };
    vec![
        (
            "replaced-same-name-far",
            page(
                &field("type=password name=pw"),
                &between(&field("name=pw"), FAR),
            ),
            &[],
        ),
        (
            "replaced-same-id-far",
            page(
                &field("type=password id=pw"),
                &between(&field("id=pw"), FAR),
            ),
            &[],
        ),
        (
            "replaced-nameless",
            page(&field("type=password"), &between(&field(""), "")),
            &[],
        ),
        (
            "replaced-and-moved",
            page(
                &field("type=password"),
                &between(&field(""), "margin-left:14px;margin-top:18px"),
            ),
            &[],
        ),
        (
            "replaced-with-one-more",
            page(
                &field("type=password"),
                &format!(
                    "{}{}",
                    between(&field(""), "margin-top:9px"),
                    beside("name=hint")
                ),
            ),
            &[],
        ),
        (
            "replaced-nameless-far",
            page(&field("type=password"), &between(&field(""), FAR)),
            &[],
        ),
        (
            "replaced-then-moved",
            format!(
                "{}<script>setTimeout(()=>{{f.style='{FAR}';f.insertAdjacentHTML('afterbegin',`{}`)}},2500)</script>",
                page(&field("type=password"), &between(&field(""), "")),
                beside("name=hint")
            ),
            &[],
        ),
        ("replaced-by-a-twin", twin(), &[]),
        ("replaced-a-moment-later", later(), &[]),
        (
            "gone-for-good",
            page(
                &field("type=password name=pw"),
                &format!("<div style='padding:40px'>{}</div>", beside("name=user")),
            ),
            &[],
        ),
    ]
}

#[tokio::test]
#[ignore = "runs on the Desktop image's display"]
async fn frame_cases() -> Result {
    let folder = std::env::temp_dir().join("tqa-save-served");
    std::fs::create_dir_all(&folder)?;
    for (name, body) in served() {
        let html = format!("<!doctype html><body style='margin:0;font:20px sans-serif'>{body}");
        std::fs::write(folder.join(name), html.replace("%23", "#"))?;
    }
    std::fs::write(
        folder.join("one.pdf"),
        "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 \
         obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 300]>>endobj\ntrailer<</Root 1 0 R>>\n",
    )?;
    let _server = tokio::process::Command::new("python3")
        .args([
            "-m",
            "http.server",
            PORT,
            "--bind",
            "127.0.0.1",
            "--directory",
        ])
        .arg(&folder)
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (name, body, keys) in [framed(), odd_frames(), revealed(), replaced()]
        .into_iter()
        .flatten()
    {
        if !std::env::var("TQA_SAVE_ONLY").map_or(true, |only| name.starts_with(&only)) {
            continue;
        }
        let stage = page(name, CHROMIUM, &body).await?;
        for keys in keys {
            stage.key(keys).await?;
        }
        tokio::time::sleep(Duration::from_millis(2500)).await;
        stage.save().await?;
    }
    all_right()
}

#[tokio::test]
#[ignore = "runs on the Desktop image's display"]
async fn window_cases() -> Result {
    let password = form("type=password");
    for (name, keys) in [
        ("zoom-125", &["ctrl+plus", "ctrl+plus"][..]),
        (
            "zoom-67",
            &["ctrl+minus", "ctrl+minus", "ctrl+minus", "ctrl+minus"],
        ),
        ("bookmarks-bar", &["ctrl+shift+b"]),
        ("find-bar", &["ctrl+f"]),
        ("full-screen", &["F11"]),
        ("developer-tools", &["F12"]),
        ("second-window", &["ctrl+n"]),
        ("another-tab", &["ctrl+t"]),
        ("back-to-the-first-tab", &["ctrl+t", "ctrl+1"]),
        ("zoom-300", &["ctrl+plus"; 9]),
        ("zoom-125-scrolled", &["ctrl+plus", "ctrl+plus", "End"]),
        ("second-window-put-away", &["ctrl+n", "alt+F4"]),
    ] {
        let stage = page(name, CHROMIUM, &password).await?;
        for keys in keys {
            stage.key(keys).await?;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
        stage.save().await?;
    }
    let notice = std::env::temp_dir().join("chromium-with-notice");
    std::fs::write(
        &notice,
        "#!/bin/sh\nexec /usr/bin/chromium --enable-automation \"$@\"\n",
    )?;
    std::fs::set_permissions(&notice, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    let stage = page("notice", &notice.to_string_lossy(), &password).await?;
    stage.save().await?;
    let stage = page("notice-and-bookmarks", &notice.to_string_lossy(), &password).await?;
    stage.key("ctrl+shift+b").await?;
    stage.save().await?;
    all_right()
}

/// A GTK 3 window with a name and a password, both on their colours, through the library itself.
const GTK: &str = r##"
import ctypes, sys
g = ctypes.CDLL("libgtk-3.so.0"); o = ctypes.CDLL("libgobject-2.0.so.0"); p = ctypes.c_void_p
for f in ("gtk_window_new", "gtk_box_new", "gtk_entry_new", "gtk_label_new", "gtk_css_provider_new", "gdk_screen_get_default"): getattr(g, f).restype = p
s = lambda t: ctypes.c_char_p(t.encode())
g.gtk_init(None, None)
css = p(g.gtk_css_provider_new())
g.gtk_css_provider_load_from_data(css, s("#pw{background:#ff00ff;color:#000000;font-size:24px} #name{background:#00ffff;font-size:24px}"), -1, None)
g.gtk_style_context_add_provider_for_screen(p(g.gdk_screen_get_default()), css, 800)
w = p(g.gtk_window_new(0)); g.gtk_window_set_title(w, s("Unlock the archive")); g.gtk_window_set_default_size(w, 420, 200)
b = p(g.gtk_box_new(1, 12)); g.gtk_container_add(w, b); g.gtk_container_set_border_width(w, 20)
for name, seen, text in (("name", 1, "ana"), ("pw", 1 if "shown" in sys.argv else 0, "SECRETsecret")):
    e = p(g.gtk_entry_new()); g.gtk_widget_set_name(e, s(name)); g.gtk_entry_set_text(e, s(text)); g.gtk_entry_set_visibility(e, seen); g.gtk_container_add(b, e)
    if "shown" in sys.argv and name == "pw": g.gtk_entry_set_input_purpose(e, 8)
g.gtk_widget_show_all(w)
if "corner" in sys.argv: g.gtk_window_move(w, 0, 0)
if "large" in sys.argv: g.gtk_window_maximize(w)
g.gtk_main()
"##;

#[tokio::test]
#[ignore = "runs on the Desktop image's display"]
async fn application_cases() -> Result {
    let blank = "<p>nothing";
    let password = form("type=password");
    for (name, body, how, wanted) in [
        ("gtk", blank, "", "Unlock the archive"),
        ("gtk-corner", blank, "corner", "Unlock the archive"),
        ("gtk-large", blank, "large", "Unlock the archive"),
        (
            "gtk-over-a-page",
            password.as_str(),
            "",
            "Unlock the archive",
        ),
        ("gtk-shown", blank, "shown", "Unlock the archive"),
    ] {
        let stage = page(name, CHROMIUM, body).await?;
        let _window = tokio::process::Command::new("python3")
            .args(["-c", GTK, how])
            .kill_on_drop(true)
            .spawn()?;
        stage.until(wanted).await?;
        tokio::time::sleep(Duration::from_millis(700)).await;
        stage.save().await?;
    }
    for (name, program, args, wanted) in [
        ("mousepad-over-a-page", "mousepad", &[][..], "Mousepad"),
        ("terminal-over-a-page", "xterm", &[], "window"),
        (
            "writer",
            "/usr/lib/libreoffice/program/soffice",
            &[
                "--writer",
                "--norestore",
                "--nologo",
                "-env:UserInstallation=file:///tmp/office",
            ],
            "Writer",
        ),
    ] {
        let stage = page(name, CHROMIUM, &password).await?;
        let _window = tokio::process::Command::new(program)
            .args(args)
            .kill_on_drop(true)
            .spawn()?;
        if name == "terminal-over-a-page" {
            tokio::time::sleep(Duration::from_secs(3)).await;
        } else {
            stage.until(wanted).await?;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        stage.save().await?;
    }
    let stage = page("browser-closed", CHROMIUM, &password).await?;
    let _window = tokio::process::Command::new("mousepad")
        .kill_on_drop(true)
        .spawn()?;
    stage.until("Mousepad").await?;
    let _ = tokio::process::Command::new("pkill")
        .args(["-f", "remote-debugging"])
        .status()
        .await?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    stage.save().await?;
    all_right()
}

/// The page draws its form anew when the agent presses its own Show button, and with thirty tabs open a look and a
/// saving take what they take with one.
#[tokio::test]
#[ignore = "runs on the Desktop image's display"]
async fn press_and_tabs() -> Result {
    let body = |kind: &str| {
        format!(
            "<div style='padding:40px'><input name=user value=ana style='{OTHER}'><p>{}<p><button \
             onclick='draw()'>Show</button></div>",
            field(kind)
        )
    };
    let form = format!(
        "<div id=f>{}</div><script>const draw=()=>{{f.innerHTML=`{}`}}</script>",
        body("type=password"),
        body("")
    );
    let stage = page("press-show", CHROMIUM, &form).await?;
    let seen = stage.until("Show").await?;
    let line = seen
        .lines()
        .find(|line| line.contains("Show"))
        .ok_or("no button")?;
    let button = line
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .find(|word| {
            word.strip_prefix('e')
                .is_some_and(|number| number.parse::<u32>().is_ok())
        })
        .ok_or("no ref")?;
    stage.act(json!({"action": "click", "ref": button})).await?;
    tokio::time::sleep(Duration::from_millis(700)).await;
    stage.save().await?;
    stage.took("one tab").await?;
    let address = std::env::temp_dir().join("tqa-save-press-show/page.html");
    let address = format!("file://{}", address.display());
    let start = Instant::now();
    for _ in 0..30 {
        stage
            .act(json!({"action": "key", "keys": "ctrl+t"}))
            .await?;
        stage
            .act(json!({"action": "type", "text": format!("{address}\n")}))
            .await?;
    }
    writeln!(
        std::io::stdout(),
        "TOOK thirty tabs opened {} ms",
        start.elapsed().as_millis()
    )?;
    stage.until("Probe beside").await?;
    stage.took("thirty-one tabs").await?;
    all_right()
}
