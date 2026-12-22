//! PROMPT-U-034: a run whose session names a connector it can't use says so, with the reason and who can change it
//! (GW-I-484). Without it an agent looked for the service by guessing addresses, or wrote what it was asked to record
//! into a file of its own (a joint test on 22 Dec 2026).
use tqa_prompt::connectors_out;

#[test]
fn prompt_u_034_each_connector_that_is_out_is_named_with_its_reason() {
    assert_eq!(connectors_out([]), "", "nothing to say when all work");
    for (reason, words) in [
        (
            "connector_credential_missing",
            "the person hasn't added their key yet; they add it on the Keys page",
        ),
        (
            "connector_credential_rejected",
            "it refused the person's key; they check or replace it on the Keys page",
        ),
        (
            "secret_unavailable",
            "an administrator hasn't set up its key",
        ),
        ("not_found", "it isn't available to this task"),
        ("connector_not_allowed", "it isn't available to this task"),
        ("connector_unavailable", "it could not be reached"),
        ("connector_timeout", "it could not be reached"),
        ("a_code_of_tomorrow", "it could not be reached"),
    ] {
        let said = connectors_out([("ledger", reason)]);
        assert!(
            said.contains(&format!("ledger ({words})")),
            "{reason}: {said}"
        );
    }
}

#[test]
fn prompt_u_034_it_says_what_to_do_and_stays_short() {
    let said = connectors_out([
        ("ledger", "connector_credential_missing"),
        ("crm", "connector_unavailable"),
    ]);
    assert_eq!(
        said,
        "Connectors that can't be used in this run: ledger (the person hasn't added their key yet; they add it on the \
         Keys page), crm (it could not be reached). They are tried again with the person's next message. When the task \
         needs one, say so and stop there: don't look for another way to reach it, and don't make a stand-in for it.\n"
    );
}
