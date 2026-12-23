//! GW-I-587: the relay sends each tool named before it is described (LLM-U-060), whatever order the runtime's request had:
//! a sandbox that started before an upgrade still sends the old one.

#[path = "support/fixture.rs"]
mod support;
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;
use support::TestResult;
use tqa_testkit::{FakeModelServer, Script, Scripted};

/// Each protocol's route, path, a tool as it must go out, and the rest of a request. The tool has a key the relay
/// doesn't know, which goes through.
fn cases() -> [(&'static str, &'static str, &'static str, Value); 3] {
    [
        (
            "openai_chat",
            "chat/completions",
            r#""tools":[{"type":"function","function":{"name":"read","description":"Reads.","parameters":{"type":"object"},"strict":false},"x_extra":1}]"#,
            json!({"messages": [{"role": "user", "content": "hi"}]}),
        ),
        (
            "openai_responses",
            "responses",
            r#""tools":[{"type":"function","name":"read","description":"Reads.","parameters":{"type":"object"},"strict":false,"x_extra":1}]"#,
            json!({"store": false, "input": [{"type": "message", "role": "user", "content": "hi"}]}),
        ),
        (
            "anthropic_messages",
            "messages",
            r#""tools":[{"name":"read","description":"Reads.","cache_control":{"type":"ephemeral"},"input_schema":{"type":"object"},"x_extra":1}]"#,
            json!({"max_tokens": 100, "messages": [{"role": "user", "content": "hi"}]}),
        ),
    ]
}

// TEST: GW-I-587
#[sqlx::test]
#[ignore = "needs PostgreSQL; run with --run-ignored all and TQA_DATABASE_URL set"]
async fn gw_i_587_the_relay_sends_a_tools_name_before_its_description(pool: PgPool) -> TestResult {
    let scripts = cases()
        .iter()
        .map(|_| Script::new(vec![Scripted::Text("ok".into())]))
        .collect();
    let server = FakeModelServer::start(scripts, Arc::new(tqa_llm::TokioSleeper)).await?;
    let routes: Vec<String> = cases()
        .iter()
        .map(|(protocol, ..)| {
            format!(
                "[[routes]]\nname='{protocol}'\nprotocol='{protocol}'\nbase_url='{}'\nmodel='m'\nmax_output=1000\nauth={{kind='none'}}\n",
                server.base_url()
            )
        })
        .collect();
    let registry = tqa_llm::Registry::from_toml(&routes.concat())?;
    support::run_configured(pool, Some(registry), "", async |fixture| {
        let (owner, _) = fixture.admin().await?;
        for (protocol, path, tools, mut body) in cases() {
            let conversation = fixture
                .gateway
                .create_for_user(owner.id, "Fixture", protocol)
                .await?;
            let token = fixture
                .gateway
                .runtime_tokens()
                .mint(
                    &conversation.id,
                    &format!("relay-{protocol}").parse()?,
                    std::net::Ipv4Addr::LOCALHOST.into(),
                )
                .await?;
            let wanted: Value = serde_json::from_str(&format!("{{{tools}}}"))?;
            body["tools"] = wanted["tools"].clone();
            body["model"] = json!("m");
            body["stream"] = json!(true);
            // Sorted keys, as every runtime up to 18.6.0 sends them.
            let old = serde_json::to_vec(&body)?;
            assert!(
                !String::from_utf8(old.clone())?.contains(tools),
                "{protocol}"
            );
            let response = fixture
                .client
                .post(fixture.url(&format!("/relay/r/{protocol}/{path}")))
                .bearer_auth(token.expose_secret())
                .header("content-type", "application/json")
                .body(old)
                .send()
                .await?;
            assert_eq!(response.status(), 200, "{protocol}");
            response.bytes().await?;
            let request = server.requests().pop().ok_or("nothing went out")?;
            let sent = String::from_utf8(request.encoded_body)?;
            assert!(sent.contains(tools), "{protocol}: {sent}");
        }
        Ok(())
    })
    .await
}
