//! TOOL-U-194: the addresses `fetch_url` lists under a page's text work when they are copied, and carry no control
//! character that a terminal would obey (RUSTSEC-2026-0736).
#[path = "support/context.rs"]
mod context;
#[path = "support/proxy.rs"]
mod proxy;
use proxy::{Proxy, TOKEN, TestResult, body, page};
use serde_json::json;
use tqa_testkit::workspace_fixture;
use tqa_tools::{ProxyEndpoint, Tool, builtin::FetchUrl};

/// The page's text as the tool gives it.
async fn text_of(html: &str) -> Result<String, Box<dyn std::error::Error>> {
    let proxy = Proxy::start(vec![page("text/html; charset=utf-8", html)]).await?;
    let fixture = workspace_fixture()?;
    let result = FetchUrl::new(ProxyEndpoint::new(&proxy.url())?, &TOKEN.into())?
        .call(
            json!({"url":"http://allowed.invalid/"}),
            &context::context(&fixture),
        )
        .await;
    proxy.finish().await?;
    Ok(body(&result?.text).to_owned())
}

#[tokio::test]
async fn tool_u_194_an_ordinary_address_is_listed_as_the_page_writes_it() -> TestResult {
    for (written, listed) in [
        (
            "https://a.example/s?q=1&amp;b=two#part",
            "https://a.example/s?q=1&b=two#part",
        ),
        (
            "https://a.example/a%20b?x=%C3%BC%2F100%25",
            "https://a.example/a%20b?x=%C3%BC%2F100%25",
        ),
        (
            "https://a.example/Käse brot/(1)[2]?q=grün",
            "https://a.example/Käse brot/(1)[2]?q=grün",
        ),
        (
            "https://u@bücher.example:8443/+a,b;c=d!$'*~",
            "https://u@bücher.example:8443/+a,b;c=d!$'*~",
        ),
        (
            "mailto:a+b@c.example?subject=Hi",
            "mailto:a+b@c.example?subject=Hi",
        ),
        ("/x?y=1", "/x?y=1"),
        ("#top", "#top"),
        ("", ""),
    ] {
        let text = text_of(&format!("<p>See <a href=\"{written}\">this</a>.</p>")).await?;
        assert_eq!(text, format!("See [this][1].\n\n[1]: {listed}\n"));
    }
    Ok(())
}

#[tokio::test]
async fn tool_u_194_every_link_keeps_its_number_in_a_table_a_list_and_twice() -> TestResult {
    let text = text_of(
        "<table><tr><td><a href=\"/1?a=b\">one</a></td><td><a href=\"/2\">two</a></td></tr></table>\
         <ul><li><a href=\"/3?c=d\">three</a></li></ul><p><a href=\"/1?a=b\">again</a></p>",
    )
    .await?;
    for part in ["[one][1]", "[two][2]", "[three][3]", "[again][4]"] {
        assert!(text.contains(part), "{part} in {text:?}");
    }
    assert!(
        text.ends_with("\n\n[1]: /1?a=b\n[2]: /2\n[3]: /3?c=d\n[4]: /1?a=b\n"),
        "{text:?}"
    );
    Ok(())
}

#[tokio::test]
async fn tool_u_194_a_control_character_in_an_address_is_percent_coded() -> TestResult {
    for (written, listed) in [
        // As bytes in the page: escape, bell, and the one-character form of "escape [".
        (
            "https://a.example/\u{1b}]0;title\u{7}x?y=1",
            "https://a.example/%1B]0;title%07x?y=1",
        ),
        (
            "https://a.example/\u{9b}31mred",
            "https://a.example/%C2%9B31mred",
        ),
        ("https://a.example/a\u{7f}b", "https://a.example/a%7Fb"),
        // As character references.
        (
            "https://a.example/&#27;[2J&#7;",
            "https://a.example/%1B[2J%07",
        ),
        // Coded already: it stays as it is, neither decoded nor coded twice.
        (
            "https://a.example/%1b%5d0;title%07",
            "https://a.example/%1b%5d0;title%07",
        ),
        // A browser leaves these three out of an address.
        ("https://a.example/a\n b\tc\r\nd", "https://a.example/a bcd"),
    ] {
        let text = text_of(&format!("<p><a href=\"{written}\">x</a></p>")).await?;
        assert_eq!(text, format!("[x][1]\n\n[1]: {listed}\n"));
        assert!(
            !text.chars().any(|c| c.is_control() && c != '\n'),
            "{text:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn tool_u_194_a_control_character_in_a_pages_words_is_left_out() -> TestResult {
    let text = text_of(
        "<p>a\u{1b}[31mb\u{7}c <a href=\"/x\">l\u{1b}[2Jm</a></p><img src=\"i\" alt=\"p\u{1b}q\">",
    )
    .await?;
    assert!(
        !text.chars().any(|c| c.is_control() && c != '\n'),
        "{text:?}"
    );
    Ok(())
}
