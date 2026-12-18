use iroh_base::SecretKey;
use lil_code_sync::{Error, Group, Page, Progress, PullPlan, Redemption, Reply, Request};
use serde::{Deserialize, Serialize};

/// A toy store. Filtered rows still advance its local sequence.
#[derive(Serialize, Deserialize)]
struct Batch {
    through: i64,
    more: bool,
    rows: Vec<String>,
}

impl Page for Batch {
    fn through(&self) -> i64 {
        self.through
    }
    fn more(&self) -> bool {
        self.more
    }
    fn continues_from(&self, after: i64) -> bool {
        after >= 0
            && self.through >= after
            && self.rows.len() as i64 <= self.through - after
            && (!self.more || self.through > after)
    }
}

type Step = Progress<Batch, ()>;
type Frame = Request<Batch, ()>;

#[test]
fn each_direction_has_its_own_cursor_and_only_one_concurrent_reply_can_advance() {
    let key = SecretKey::generate();
    let host = Group::new(&key, ([127, 0, 0, 1], 12345).into()).unwrap();
    let guest = SecretKey::generate().public().to_string();
    let (code, pending) = host.invite(&[1; 32], 10).unwrap();
    let redemption = Redemption::parse(&code, &guest, ([127, 0, 0, 1], 12346).into()).unwrap();
    let owner = host
        .admit(&key, pending, &guest, redemption.request(), 11)
        .unwrap()
        .group;
    let member = redemption
        .welcome(Reply::<Batch, ()>::Members(owner.signed().clone()))
        .unwrap();
    let peer = owner.founder().to_owned();
    let pull: Frame = member.pull(&peer, 7).unwrap();
    let Frame::Pull {
        membership,
        after: 7,
    } = pull
    else {
        panic!("wrong starting cursor")
    };
    let member = Group::restore(membership.clone(), guest.clone()).unwrap();
    let PullPlan::Page {
        group,
        changed: false,
    } = owner.plan_pull(&guest, membership).unwrap()
    else {
        panic!("same founder signature should allow export")
    };
    let generation = group.generation();
    let incoming = Batch {
        through: 10,
        more: true,
        rows: vec!["theme".into()],
    };
    let received = member.receive(&peer, generation, 7, 7, &incoming).unwrap();
    assert_eq!(received, Some(10));
    assert_eq!(
        member.receive(&peer, generation, 10, 7, &incoming),
        Err(Error::StaleGroup)
    );
    assert_eq!(
        member.receive(&peer, generation - 1, 7, 7, &incoming),
        Err(Error::StaleGroup)
    );
    assert_eq!(
        member.receive(&peer, generation, 10, 10, &incoming),
        Err(Error::StaleGroup)
    );

    // The reverse cursor is 21. Its next three rows were all private, so
    // the empty batch must still advance it. The incoming side has more.
    let filtered = Batch {
        through: 24,
        more: false,
        rows: vec![],
    };
    let step = Step::after_page(generation, 21, incoming.more(), filtered);
    assert!(step.more);
    let Some(Frame::Push {
        generation,
        after,
        batch,
    }) = step.push
    else {
        panic!("expected a reverse push")
    };
    assert_eq!(after, 21);
    assert_eq!(
        group.receive(&guest, generation, 21, after, &batch),
        Ok(Some(24))
    );
    assert_eq!(
        group.receive(&guest, generation, 24, after, &batch),
        Err(Error::StaleGroup)
    );
    assert_eq!(group.receive(&guest, generation, 24, 24, &batch), Ok(None));
    let complete = Step::after_page(generation, 24, false, batch);
    assert!(!complete.more && complete.push.is_none());
    let restart = Step::restart();
    assert!(restart.more && restart.push.is_none());
}
