//! Talks to the real Telegram, without an account. Needs internet access, so it only runs with
//! `cargo test -p t2drive-core --test telegram -- --ignored`.

use std::time::Duration;

use t2drive_core::{Error, config::ApiKey, telegram::Telegram};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs internet access"]
async fn online_telegram_answers_and_refuses_a_made_up_key() {
    let api = ApiKey::parse("1", &"0".repeat(32)).unwrap();
    let telegram = Telegram::new(api, None);
    let answer = tokio::time::timeout(Duration::from_secs(60), telegram.check_api_key()).await;
    let error = answer.expect("Telegram did not answer").unwrap_err();
    assert!(matches!(&error, Error::Invalid(m) if m.contains("API key")), "{error:?}");
    // The encryption keys agreed with the server are what keeps a person signed in.
    let session = serde_json::to_string(&telegram.save_session().unwrap()).unwrap();
    assert!(session.contains("\"key\":\""), "no key was agreed");
}
