//! ADR 0059: a paid call through the real worker TLS, Broker and ledger. Only the
//! provider is local. The Owner's permit comes from a real login and password proof.
use super::*;
use crate::controller_keys::provider_accounts::permit::{self, Terms};
use crate::orchestration::coding::price;

fn terms(amount: i64) -> Terms {
    Terms {
        connection: "claude-a".into(),
        credential_version: 1,
        models: vec![synthetic::LISTED_MODEL.into()],
        prices: price::list_digest().unwrap(),
        amount,
        days: 1,
    }
}
impl Session {
    pub(super) async fn grant(&self, amount: i64) -> String {
        self.f
            .owner
            .permit_model_calls(terms(amount), self.f.clock.now().unwrap())
            .await
    }
    /// Permit, step and maximum of every paid call.
    async fn ledger(&self) -> Vec<(String, i64, i64)> {
        sqlx::query_as("SELECT permit_id,step,maximum FROM model_permit_calls ORDER BY step")
            .fetch_all(&self.f.store.pool)
            .await
            .unwrap()
    }
    async fn refused(&self, step: u16, previous: Vec<String>) {
        let calls = self.f.count("coding_agent_calls").await;
        let uses = self.f.count("secret_events").await;
        assert!(self.call(self.proxy(step, previous)).await.is_err());
        assert_eq!(self.f.count("coding_agent_calls").await, calls);
        assert_eq!(self.f.count("secret_events").await, uses, "key not opened");
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_model_call_needs_an_open_permit_and_takes_its_maximum_from_it() {
    let s = Session::open_permitted().await;
    let (provider, count) = s.route_to(Adapter::AnthropicApi).await;
    s.refused(1, vec![]).await;
    assert_eq!(count.load(Ordering::SeqCst), 0);

    let first = s.grant(1).await;
    let reply = s.call(s.proxy(1, vec![])).await.unwrap();
    assert_eq!(reply.receipt.authorized_minor, 1);
    let history = vec![reply.response.unwrap()];
    assert_eq!(s.ledger().await, [(first.clone(), 1, 1)]);
    // The attempt still has four cents for model calls; the permit has nothing left.
    s.refused(2, history.clone()).await;
    assert_eq!(count.load(Ordering::SeqCst), 1);

    // A new permit ends the old one and starts with its own total.
    let second = s.grant(3).await;
    let reply = s.call(s.proxy(2, history.clone())).await.unwrap();
    assert_eq!(s.ledger().await.last().unwrap(), &(second.clone(), 2, 1));
    let history = [history, vec![reply.response.unwrap()]].concat();
    // Two cents are left, but the Owner takes the permit back.
    s.f.owner.cancel_model_permit(&second).await;
    s.refused(3, history).await;
    assert_eq!(count.load(Ordering::SeqCst), 2);
    let endings: Vec<(String, String)> =
        sqlx::query_as("SELECT permit_id,reason FROM model_permit_endings ORDER BY rowid")
            .fetch_all(&s.f.store.pool)
            .await
            .unwrap();
    assert_eq!(
        endings,
        [(first, "replaced".into()), (second, "cancelled".into())]
    );
    provider.abort();
    s.close().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_permit_stops_the_request_but_not_an_answer_that_is_already_billed() {
    let s = Session::open_permitted().await;
    let body = json!({"id":"one","model":synthetic::LISTED_MODEL,"type":"message","role":"assistant",
        "stop_reason":"end_turn","content":[{"type":"text","text":"done"}],
        "usage":{"input_tokens":40,"output_tokens":12}});
    let arrived = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (endpoint, provider, _) = agent::fixture::proxy_response(
        body.to_string(),
        200,
        Some((arrived.clone(), release.clone())),
    )
    .await;
    crate::controller_keys::worker_auth::https::proxy::fixture_route(
        &s.server,
        s.worker.work(),
        endpoint,
    );
    let permit = s.grant(5).await;
    let call = s.call(s.proxy(1, vec![]));
    let cancel = async {
        tokio::time::timeout(std::time::Duration::from_secs(4), arrived.notified())
            .await
            .unwrap();
        s.f.owner.cancel_model_permit(&permit).await;
        release.notify_one();
    };
    let (reply, ()) = tokio::join!(call, cancel);
    let reply = reply.unwrap();
    s.refused(2, vec![reply.response.unwrap()]).await;
    assert_eq!(s.ledger().await, [(permit, 1, 1)]);
    provider.abort();
    s.close().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_permit_covers_only_its_own_work_time_and_total() {
    let s = Session::open_permitted().await;
    s.grant(3).await;
    let key = s.f.bootstrap.load_existing().await.unwrap();
    let now = s.f.clock.now().unwrap();
    let work = s.worker.work().clone();
    let mut tx = s.f.store.pool.begin().await.unwrap();
    let c = &mut *tx;
    let open = permit::for_work(c, &key, &work, now).await.unwrap();
    for at in [now - 1, now + 86400] {
        assert!(permit::for_work(c, &key, &work, at).await.is_err());
    }
    for change in 0..6 {
        let mut other = work.clone();
        let account = other.model_account.as_mut().unwrap();
        match change {
            0 => account.credential_version += 1,
            1 => account.account.push('x'),
            2 => account.connection = "claude-b".into(),
            3 => account.provider = "openai".into(),
            4 => other.profile.model = ModelName::new("claude-sonnet-5-6").unwrap(),
            _ => other.binding.task.plan.project_id = ProjectId::new("project-other").unwrap(),
        }
        assert!(permit::for_work(c, &key, &other, now).await.is_err());
    }
    // The call may not end after the permit, and the total holds.
    let end = now + 86400;
    for (maximum, until) in [(1, end + 1), (4, end), (0, end), (-1, end)] {
        assert!(
            open.take(c, &work, 1, maximum, until, now).await.is_err(),
            "{maximum} {until}"
        );
    }
    // The database refuses the same without the code above.
    let insert = |maximum: i64, at: i64| {
        sqlx::query("INSERT INTO model_permit_calls SELECT ?,?,1,permit_id,?,? FROM model_permits")
            .bind(s.f.project.as_str())
            .bind(work.binding.attempt_id.as_str())
            .bind(maximum)
            .bind(at)
    };
    for (maximum, at) in [(4, now), (1, now - 1), (1, end)] {
        let error = insert(maximum, at).execute(&mut *c).await.unwrap_err();
        assert!(error.to_string().contains("exceeds its permit"), "{error}");
    }
    sqlx::query("UPDATE human_users SET state='disabled',security_epoch=security_epoch+1")
        .execute(&mut *c)
        .await
        .unwrap();
    assert!(
        permit::for_work(c, &key, &work, now).await.is_err(),
        "a permit ends with its Owner's account"
    );
    tx.rollback().await.unwrap();
    s.close().await;
}
