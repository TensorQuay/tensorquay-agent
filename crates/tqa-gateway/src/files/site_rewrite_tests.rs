//! GW-U-223: root paths in what a site pass serves are moved under the pass (18.1, built web apps preview as they
//! are); scripts never change. GW-U-224: the reporter goes first in each page's head, once.
use super::*;

const ROOT: &str = "/api/v1/conversations/c1/site/p1/";

fn page(html: &str) -> String {
    String::from_utf8(html_under_root(html.as_bytes(), ROOT, "<script>R</script>"))
        .unwrap_or_default()
}

// TEST: GW-U-223
#[test]
fn gw_u_223_the_root_path_rule() {
    for (url, moved) in [
        ("/x", Some("/api/v1/conversations/c1/site/p1/x")),
        ("/", Some("/api/v1/conversations/c1/site/p1/")),
        (
            "/assets/a.js?v=2#top",
            Some("/api/v1/conversations/c1/site/p1/assets/a.js?v=2#top"),
        ),
        ("/../../x", Some("/api/v1/conversations/c1/site/p1/x")),
        ("/a/./b", Some("/api/v1/conversations/c1/site/p1/a/b")),
        ("/a/b/..", Some("/api/v1/conversations/c1/site/p1/a/")),
        (
            "/a%20b/c%2Fd",
            Some("/api/v1/conversations/c1/site/p1/a%20b/c%2Fd"),
        ),
        ("  /x  ", Some("/api/v1/conversations/c1/site/p1/x")),
        ("//cdn.example.org/x", None),
        ("/\\cdn.example.org/x", None),
        ("\\x", None),
        ("x", None),
        ("./x", None),
        ("../x", None),
        ("#a", None),
        ("data:text/plain,a", None),
        ("https://example.org/x", None),
        ("mailto:a@example.org", None),
        ("javascript:void(0)", None),
        ("", None),
    ] {
        assert_eq!(under_root(url, ROOT).as_deref(), moved, "{url:?}");
    }
}

// TEST: GW-U-223
#[test]
fn gw_u_223_every_attribute_of_the_table() {
    let html = page(
        r#"<html><head><script type="module" src="/assets/a.js"></script><link rel="stylesheet" href="/assets/a.css"><link rel="preload" as="image" imagesrcset="/i/a.png 1x, /i/b.png 2x"></head><body><img src="/logo.png" srcset="/l1.png 1x,/l2.png 2x, ./l3.png 3x"><picture><source src="/s.webm" srcset="/s.png"></picture><video src="/v.mp4" poster="/p.png"><track src="/t.vtt"></video><audio src="/a.mp3"></audio><a href="/about">About</a><map><area href="/area"></map><svg><image href="/svg.png"/><use xlink:href="/sprite.svg#i"/></svg></body></html>"#,
    );
    for moved in [
        r#"src="/api/v1/conversations/c1/site/p1/assets/a.js""#,
        r#"href="/api/v1/conversations/c1/site/p1/assets/a.css""#,
        r#"imagesrcset="/api/v1/conversations/c1/site/p1/i/a.png 1x, /api/v1/conversations/c1/site/p1/i/b.png 2x""#,
        r#"src="/api/v1/conversations/c1/site/p1/logo.png""#,
        r#"srcset="/api/v1/conversations/c1/site/p1/l1.png 1x,/api/v1/conversations/c1/site/p1/l2.png 2x, ./l3.png 3x""#,
        r#"src="/api/v1/conversations/c1/site/p1/s.webm""#,
        r#"srcset="/api/v1/conversations/c1/site/p1/s.png""#,
        r#"src="/api/v1/conversations/c1/site/p1/v.mp4""#,
        r#"poster="/api/v1/conversations/c1/site/p1/p.png""#,
        r#"src="/api/v1/conversations/c1/site/p1/t.vtt""#,
        r#"src="/api/v1/conversations/c1/site/p1/a.mp3""#,
        r#"href="/api/v1/conversations/c1/site/p1/about""#,
        r#"href="/api/v1/conversations/c1/site/p1/area""#,
        r#"href="/api/v1/conversations/c1/site/p1/svg.png""#,
        r#"xlink:href="/api/v1/conversations/c1/site/p1/sprite.svg#i""#,
    ] {
        assert!(html.contains(moved), "{moved}\n{html}");
    }
}

// TEST: GW-U-223
#[test]
fn gw_u_223_style_is_moved_and_scripts_are_never_changed() {
    let html = page(
        r#"<head><style>body{background:url(/bg.png)} @import "/more.css";</style><script>const a = "/assets/logo.png"; fetch("/data.json")</script><script type="importmap">{"imports":{"x":"/x.js"}}</script></head><body><div style="background: url('/d.png')" onclick="go('/x')"></div><p>/not/a/path</p></body>"#,
    );
    assert!(
        html.contains("url(/api/v1/conversations/c1/site/p1/bg.png)"),
        "{html}"
    );
    assert!(
        html.contains(r#"@import "/api/v1/conversations/c1/site/p1/more.css""#),
        "{html}"
    );
    assert!(
        html.contains("url('/api/v1/conversations/c1/site/p1/d.png')"),
        "{html}"
    );
    assert!(
        html.contains(r#"const a = "/assets/logo.png"; fetch("/data.json")"#),
        "{html}"
    );
    assert!(html.contains(r#"{"imports":{"x":"/x.js"}}"#), "{html}");
    assert!(html.contains(r#"onclick="go('/x')""#), "{html}");
    assert!(html.contains("<p>/not/a/path</p>"), "{html}");
}

// TEST: GW-U-223
#[test]
fn gw_u_223_odd_case_and_quoting() {
    let html = page("<HEAD><SCRIPT SRC=/a.js></SCRIPT><LINK HREF='/b.css' REL=stylesheet></HEAD>");
    assert!(
        html.contains("/api/v1/conversations/c1/site/p1/a.js"),
        "{html}"
    );
    assert!(
        html.contains("/api/v1/conversations/c1/site/p1/b.css"),
        "{html}"
    );
}

// TEST: GW-U-223
#[test]
fn gw_u_223_css() {
    for (css, moved) in [
        (
            "a{b:url(/x.png)}",
            Some("a{b:url(/api/v1/conversations/c1/site/p1/x.png)}"),
        ),
        (
            "a{b:url( '/x.png' )}",
            Some("a{b:url( '/api/v1/conversations/c1/site/p1/x.png' )}"),
        ),
        (
            r#"a{b:URL("/x.png")}"#,
            Some(r#"a{b:URL("/api/v1/conversations/c1/site/p1/x.png")}"#),
        ),
        (
            "@import '/a.css';",
            Some("@import '/api/v1/conversations/c1/site/p1/a.css';"),
        ),
        (
            "@import url(/a.css) screen;",
            Some("@import url(/api/v1/conversations/c1/site/p1/a.css) screen;"),
        ),
        ("/* url(/x.png) */ a{}", None),
        (r#"a{content:"url(/x.png)"}"#, None),
        (r"a{b:url(\2f x.png)}", None),
        ("a{b:url(x.png) c:url(//h/x.png)}", None),
        ("a{b:myurl(/x.png)}", None),
        ("", None),
    ] {
        assert_eq!(css_under_root(css, ROOT).as_deref(), moved, "{css:?}");
    }
}

// TEST: GW-U-223
#[test]
fn gw_u_223_srcset_keeps_descriptors_and_separators() {
    assert_eq!(
        srcset_under_root("/a.png 480w, /b.png 800w,/c.png", ROOT).as_deref(),
        Some(
            "/api/v1/conversations/c1/site/p1/a.png 480w, /api/v1/conversations/c1/site/p1/b.png 800w,\
             /api/v1/conversations/c1/site/p1/c.png"
        )
    );
    assert_eq!(srcset_under_root("a.png 1x, b.png 2x", ROOT), None);
}

// TEST: GW-U-224
#[test]
fn gw_u_224_the_reporter_goes_first_in_the_head_once() {
    let with_head =
        page("<!doctype html><html><head><title>t</title></head><body><p>x</p></body></html>");
    assert!(
        with_head.starts_with("<!doctype html><html><head><script>R</script><title>"),
        "{with_head}"
    );
    assert_eq!(with_head.matches("<script>R</script>").count(), 1);
    let without_head = page("<!doctype html><title>t</title><p>x</p>");
    assert!(
        without_head.starts_with("<!doctype html><script>R</script><title>"),
        "{without_head}"
    );
    let body_only = page("<html><body><p>x</p></body></html>");
    assert!(
        body_only.starts_with("<html><script>R</script><body>"),
        "{body_only}"
    );
    assert_eq!(page(""), "<script>R</script>");
}

// TEST: GW-U-224
#[test]
fn gw_u_224_the_reporter_names_the_pass_and_the_panel_origin() {
    let script = reporter(ROOT, "https://agent.example.org");
    assert!(script.starts_with("<script>") && script.ends_with("</script>"));
    assert!(
        script.contains(r#"B="/api/v1/conversations/c1/site/p1/""#),
        "{script}"
    );
    assert!(
        script.contains(r#"O="https://agent.example.org""#),
        "{script}"
    );
    assert!(script.contains("tqa-site-report"));
    // An app that keeps its data in storage runs: the sandbox's refused storage is lent an in-memory one, first.
    assert!(
        script.starts_with(r#"<script>(()=>{for(const n of["localStorage","sessionStorage"])"#)
    );
    assert!(script.contains("Object.defineProperty(window,n,{value:s,configurable:true})"));
    // A form's own handler runs: a submit click or Enter that brought no submit event fires one (nothing is submitted).
    assert!(
        script.contains(r#"f.dispatchEvent(new Event("submit",{bubbles:true,cancelable:true}))"#)
    );
    assert!(script.contains(r#"addEventListener("submit",()=>{Q=1},true)"#));
    // A page that stopped on an error is given no router advice.
    assert!(script.contains("t===window){E=1;return}") && script.contains(r#"&&!E)P("empty")"#));
    // A pass root can't close the script early.
    assert!(!reporter("/x</script>/", "https://a").contains("x</script>/"));
}

// TEST: GW-U-310
#[test]
fn gw_u_310_the_reporter_names_the_refused_sites() {
    let script = reporter(ROOT, "https://agent.example.org");
    // A load the policy refused on another site: its host alone, once, at most fifty of them.
    assert!(
        script
            .contains("H.length<50&&!H.includes(u.hostname)){H.push(u.hostname);setTimeout(N,50)}"),
        "{script}"
    );
    // Sent at once, as a refusal is certain at once: only an empty page is judged 2 s after the load.
    let judged = script
        .split_once(r#"addEventListener("load""#)
        .map(|(_, rest)| rest)
        .unwrap_or_default();
    assert!(!judged.is_empty() && !judged.contains("N()"), "{judged}");
    // Again for a site first asked for later; ten names, the rest counted.
    assert!(
        script.contains(r#"kind:"blocked",paths:H.slice(0,10),more:Math.max(0,H.length-10)}"#),
        "{script}"
    );
    // A page that only asked for other sites still gets the advice for one that drew nothing: no failure is counted.
    let listener = script
        .split_once(r#"addEventListener("securitypolicyviolation""#)
        .and_then(|(_, rest)| rest.split_once("},true);"))
        .map(|(listener, _)| listener)
        .unwrap_or_default();
    assert!(
        listener.contains("H.push(") && !listener.contains("F=1"),
        "{listener}"
    );
}
