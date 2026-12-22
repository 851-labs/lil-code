//! One chat may fail or cancel before it sends a prompt. A sibling already
//! running on the same worker should still be able to finish its own turn.
use super::*;

async fn finish_sibling(io: &mut Fixture, a: &mut Route) {
    io.write(delta("a")).await;
    io.write(done("a")).await;
    assert_eq!(next(a).await, delta("a"));
    assert_eq!(next(a).await, done("a"));
    a.binding().finish();
    assert!(io.router.alive());
}

#[tokio::test]
async fn rejected_resume_only_drops_the_preparing_route() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 5).await;
    let mut b = io.router.route().unwrap();
    io.submit(
        &mut b,
        json!({"id":68,"method":"thread/resume","params":{"threadId":"b"}}),
    )
    .await;
    let missing = json!({"id":68,"error":{"code":-32602,"message":"missing thread"}});
    io.write(missing.clone()).await;
    assert_eq!(next(&mut b).await, missing);
    drop(b);
    assert!(io.router.alive());
    finish_sibling(&mut io, &mut a).await;
}

#[tokio::test]
async fn invalid_start_parameters_fail_only_the_rejected_chat() {
    let mut io = Fixture::new();
    let mut a = io.active("a", 5).await;
    let mut b = io.bound("b");
    io.submit(&mut b, start("b", 6)).await;
    let rejected = json!({"id":6,"error":{"code":-32602,"message":"invalid parameters"}});
    io.write(rejected.clone()).await;
    assert_eq!(next(&mut b).await, rejected);
    drop(b);
    finish_sibling(&mut io, &mut a).await;
}

#[tokio::test]
async fn ambiguous_start_failure_still_stops_the_worker() {
    for (code, early) in [(-32603, false), (-32602, true)] {
        let mut io = Fixture::new();
        let _a = io.active("a", 5).await;
        let mut b = io.bound("b");
        io.submit(&mut b, start("b", 6)).await;
        if early {
            io.write(delta("b")).await;
            assert_eq!(next(&mut b).await, delta("b"));
        }
        let rejected = json!({"id":6,"error":{"code":code,"message":"failed"}});
        io.write(rejected.clone()).await;
        assert_eq!(next(&mut b).await, rejected);
        drop(b);
        assert!(!io.router.alive());
    }
}

#[tokio::test]
async fn canceled_preparation_discards_late_replies_without_rebinding() {
    for method in ["model/list", "thread/resume", "thread/start", "thread/read"] {
        let mut io = Fixture::new();
        let mut a = io.active("a", 5).await;
        let mut b = io.router.route().unwrap();
        io.submit(
            &mut b,
            json!({"id":68,"method":method,"params":{"threadId":"b"}}),
        )
        .await;
        drop(b);
        assert!(io.router.alive());
        let mut other = io.bound("b");
        assert!(other.send(start("b", 68)).await.is_err());
        io.submit(&mut other, start("b", 133)).await;
        io.write(json!({"id":68,"result":{"thread":{"id":"b"},"data":[]}}))
            .await;
        io.write(ack(133)).await;
        assert_eq!(next(&mut other).await, ack(133));
        finish_sibling(&mut io, &mut a).await;
    }
}

fn account(id: u64, user: &str) -> Value {
    json!({"id":id,"result":{"account":{"type":"chatgpt"},
        "requiresOpenaiAuth":true,"userId":user}})
}

#[tokio::test]
async fn canceled_account_read_still_checks_identity_before_dispatch() {
    for reply in [
        account(67, "same"),
        account(67, "changed"),
        json!({"id":67,"result":{"requiresOpenaiAuth":true,"account":null}}),
        json!({"id":67,"error":{"code":-32000,"message":"private"}}),
    ] {
        let mut io = Fixture::new();
        let mut init = io.router.route().unwrap();
        io.submit(&mut init, json!({"id":3,"method":"account/read"}))
            .await;
        io.write(account(3, "same")).await;
        assert_eq!(next(&mut init).await["id"], 3);
        init.binding().finish();
        let mut a = io.active("a", 5).await;
        let mut b = io.router.route().unwrap();
        io.submit(&mut b, json!({"id":67,"method":"account/read"}))
            .await;
        drop(b);
        assert!(io.router.alive());
        io.write(reply.clone()).await;
        if reply == account(67, "same") {
            finish_sibling(&mut io, &mut a).await;
        } else if reply.get("error").is_some() {
            assert_eq!(a.recv().await.unwrap_err().kind(), ErrorKind::Other);
            assert!(!io.router.alive());
        } else {
            let lost = json!({"method":"account/updated","params":{"authMode":null}});
            assert_eq!(next(&mut a).await, lost);
            assert!(!io.router.alive());
        }
    }
}

#[tokio::test]
async fn an_abandoned_handshake_or_global_login_closes_the_worker() {
    for login in [false, true] {
        let mut io = Fixture::new();
        let mut init = io.router.route().unwrap();
        io.submit(&mut init, json!({"id":1,"method":"initialize"}))
            .await;
        if login {
            io.write(json!({"id":1,"result":{}})).await;
            assert_eq!(next(&mut init).await["id"], 1);
            io.submit(&mut init, json!({"method":"initialized"})).await;
            io.submit(
                &mut init,
                json!({"id":3,"method":"account/login/start","params":{"type":"apiKey"}}),
            )
            .await;
        }
        drop(init);
        assert!(!io.router.alive());
    }
}
