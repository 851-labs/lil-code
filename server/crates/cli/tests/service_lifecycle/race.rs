//! Race an authenticated turn against a separate manager process on a fresh profile.
use super::Managed;
use anyhow::{Context, Result, bail, ensure};
use lil_code_client::{Client, Error};
use serde_json::{Value, json};
use tokio::time::{Duration, sleep, timeout};

const LIMIT: Duration = Duration::from_secs(20);

async fn wait_for(client: &Client, receipt: &Value, status: &str) -> Result<()> {
    let query = json!({"threadId": receipt["threadId"]});
    timeout(LIMIT, async {
        loop {
            let snapshot = client.call("thread.read", &query).await?;
            let thread = &snapshot["thread"];
            ensure!(thread["turnId"] == receipt["turnId"], "turn changed");
            let waiting = snapshot["items"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["turnId"] == receipt["turnId"]
                        && item["role"] == "assistant"
                        && item["text"] == "waiting"
                })
            });
            if thread["status"] == status && (waiting || status == "cancelled") {
                return Ok(());
            }
            ensure!(
                matches!(thread["status"].as_str(), Some("running" | "stopping")),
                "the waiting turn ended unexpectedly"
            );
            sleep(Duration::from_millis(15)).await;
        }
    })
    .await?
}

async fn race(service: &mut Managed, delay_ms: u64) -> Result<()> {
    let client = service.client();
    let request = json!({"requestId": "race", "projectId": service.project_id,
                         "agent": "fake", "prompt": "wait"});
    let (stop, start) = tokio::join!(timeout(LIMIT, service.stop()), async {
        if delay_ms > 0 {
            sleep(Duration::from_millis(delay_ms)).await;
        }
        client.call("thread.start", &request).await
    });

    if matches!(stop, Ok(true)) {
        match start {
            Ok(_) => bail!("stop and thread.start both succeeded"),
            Err(Error::Rejected {
                status: 409, code, ..
            }) if code == "stopping" => {}
            Err(Error::Transport(e)) if !e.is_timeout() => {}
            Err(error) => return Err(error.into()),
        }
        // An in-flight HTTP response can disappear as the listener closes.
        // Reopen the same encrypted profile and rule out an interrupted turn.
        service.restart().await;
        let filter = json!({"projectId":service.project_id});
        let list = service.client().call("thread.list", &filter).await?;
        ensure!(
            list["threads"] == json!([]),
            "stop interrupted an admitted turn"
        );
        return Ok(());
    }

    // A lost start response can still leave active work. Reconcile the
    // isolated project's only thread for teardown without resubmitting.
    let filter = json!({"projectId": service.project_id});
    let list = client.call("thread.list", &filter).await?;
    let thread = list["threads"].get(0).context("missing admitted turn")?;
    let observed = wait_for(&client, thread, "running").await;
    let cancel = json!({"requestId": "cancel", "threadId": thread["threadId"],
                            "turnId": thread["turnId"]});
    client.call("turn.cancel", &cancel).await?;
    wait_for(&client, thread, "cancelled").await?;
    observed?;
    stop?;
    let receipt = start?;
    ensure!(
        thread["turnId"] == receipt["turnId"] && thread["threadId"] == receipt["threadId"],
        "lost admitted turn"
    );
    Ok(())
}

#[tokio::test]
async fn idle_stop_cannot_interrupt_an_admitted_turn() -> Result<()> {
    // Vary the CLI's head start without requiring a particular scheduling order.
    for delay in [0, 1, 4, 12] {
        let mut service = timeout(LIMIT, Managed::start()).await?;
        let result = race(&mut service, delay).await;
        timeout(LIMIT, service.cleanup()).await?;
        result?;
    }
    Ok(())
}
