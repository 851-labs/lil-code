//! Test-only model of the proposed lifecycle for one profile. The mutex stands
//! in for an exclusive supervisor operation. No processes, files or sockets
//! are opened. The supervisor's live slot is independent of registration.

use std::sync::{Arc, Barrier, Mutex, MutexGuard};
use std::thread;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Instance {
    pid: u32,
    generation: u64,
}

#[derive(Debug, Eq, PartialEq)]
enum Discovery {
    Vacant,
    Stale(Instance),
    Ready(Instance),
}

// Object identity models a private management capability. A public
// instance ID and a successful health check cannot recreate it.
#[derive(Debug)]
enum Handle {
    Started(Instance, Arc<()>),
    Existing(Instance),
}

impl Handle {
    fn id(&self) -> Instance {
        match self {
            Self::Started(id, _) | Self::Existing(id) => *id,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Refusal {
    RegistrationMismatch,
    AuthenticationFailed,
    Unreachable,
    StaleHandle,
    NotOwner,
    Busy,
}

struct Process {
    id: Instance,
    owner: Option<Arc<()>>,
    probe: Result<(), Refusal>,
    busy: bool,
}

#[derive(Default)]
struct Profile {
    registration: Option<Instance>,
    live: Option<Process>,
    generation: u64,
}

impl Profile {
    fn discover(&self) -> Result<Discovery, Refusal> {
        match (&self.live, self.registration) {
            (None, None) => Ok(Discovery::Vacant),
            (None, Some(id)) => Ok(Discovery::Stale(id)),
            (Some(process), Some(id)) if process.id == id => {
                process.probe?;
                Ok(Discovery::Ready(id))
            }
            (Some(_), _) => Err(Refusal::RegistrationMismatch),
        }
    }

    fn launch(&mut self, owner: Option<Arc<()>>) -> Instance {
        assert!(self.live.is_none(), "duplicate process");
        self.generation += 1;
        let id = Instance {
            pid: 42, // Always reuse the PID, even on immediate replacement.
            generation: self.generation,
        };
        self.live = Some(Process {
            id,
            owner,
            probe: Ok(()),
            busy: false,
        });
        self.registration = Some(id);
        id
    }
}

#[derive(Default)]
struct Supervisor(Mutex<Profile>);

impl Supervisor {
    fn profile(&self) -> MutexGuard<'_, Profile> {
        self.0.lock().unwrap()
    }

    fn discover(&self) -> Result<Discovery, Refusal> {
        self.profile().discover()
    }

    fn ensure(&self) -> Result<Handle, Refusal> {
        // Repeat discovery inside the exclusive operation. Repair stale
        // metadata only with independent proof the profile has no live owner.
        let mut profile = self.profile();
        match profile.discover()? {
            Discovery::Ready(id) => Ok(Handle::Existing(id)),
            Discovery::Vacant | Discovery::Stale(_) => {
                let owner = Arc::new(());
                let id = profile.launch(Some(owner.clone()));
                Ok(Handle::Started(id, owner))
            }
        }
    }

    fn stop(&self, handle: &Handle) -> Result<(), Refusal> {
        let Handle::Started(expected, proof) = handle else {
            return Err(Refusal::NotOwner);
        };
        let mut profile = self.profile();
        if profile.discover()? != Discovery::Ready(*expected) {
            return Err(Refusal::StaleHandle);
        }
        let process = profile.live.as_ref().unwrap();
        if !process
            .owner
            .as_ref()
            .is_some_and(|owner| Arc::ptr_eq(owner, proof))
        {
            return Err(Refusal::NotOwner);
        }
        if process.busy {
            return Err(Refusal::Busy);
        }
        profile.live = None;
        profile.registration = None;
        Ok(())
    }
}

#[test]
fn simultaneous_launchers_recheck_the_same_vacant_profile() {
    let supervisor = Supervisor::default();
    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        let launch = || {
            let before = supervisor.discover();
            barrier.wait();
            assert_eq!(before, Ok(Discovery::Vacant));
            supervisor.ensure().unwrap()
        };
        let other = scope.spawn(launch);
        let pair = (launch(), other.join().unwrap());
        use Handle::{Existing, Started};
        assert!(
            matches!(pair, (Started(a, _), Existing(b)) | (Existing(b), Started(a, _)) if a == b)
        );
    });
    assert_eq!(supervisor.profile().generation, 1);
}

#[test]
fn stale_registration_is_repaired_once_and_a_reused_pid_does_not_confer_ownership() {
    let supervisor = Supervisor::default();
    let original = supervisor.ensure().unwrap();
    let old = original.id();
    supervisor.profile().live = None; // Crash before unregistering.
    assert_eq!(supervisor.discover(), Ok(Discovery::Stale(old)));
    assert_eq!(supervisor.profile().registration, Some(old));
    let replacement = supervisor.ensure().unwrap();
    assert!(matches!(replacement, Handle::Started(..)));
    let new = replacement.id();
    assert_eq!(old.pid, new.pid);
    assert_ne!(old.generation, new.generation);
    assert_eq!(supervisor.stop(&original), Err(Refusal::StaleHandle));
    assert!(matches!(supervisor.ensure(), Ok(Handle::Existing(current)) if current == new));
}

#[test]
fn uncertain_health_or_registration_never_authorizes_replacement_or_stop() {
    let supervisor = Supervisor::default();
    let owner = supervisor.ensure().unwrap();
    let id = owner.id();
    for failure in [Refusal::AuthenticationFailed, Refusal::Unreachable] {
        supervisor.profile().live.as_mut().unwrap().probe = Err(failure);
        assert_eq!(supervisor.discover(), Err(failure));
        assert_eq!(supervisor.ensure().unwrap_err(), failure);
        assert_eq!(supervisor.stop(&owner), Err(failure));
        assert_eq!(supervisor.profile().registration, Some(id));
    }
    supervisor.profile().live.as_mut().unwrap().probe = Ok(());
    for registration in [
        None,
        Some(Instance {
            generation: 0,
            ..id
        }),
    ] {
        supervisor.profile().registration = registration;
        assert_eq!(
            supervisor.ensure().unwrap_err(),
            Refusal::RegistrationMismatch
        );
        assert_eq!(supervisor.stop(&owner), Err(Refusal::RegistrationMismatch));
        assert_eq!(supervisor.profile().registration, registration);
    }
    supervisor.profile().registration = Some(id);
    assert_eq!(supervisor.discover(), Ok(Discovery::Ready(id)));
}

#[test]
fn disconnecting_the_launcher_and_other_clients_leaves_the_service_running() {
    let supervisor = Supervisor::default();
    let id = {
        let launcher = supervisor.ensure().unwrap();
        let client = supervisor.ensure().unwrap();
        assert_eq!(supervisor.stop(&client), Err(Refusal::NotOwner));
        let forged = Handle::Started(client.id(), Arc::new(()));
        assert_eq!(supervisor.stop(&forged), Err(Refusal::NotOwner));
        launcher.id()
    };
    assert!(matches!(supervisor.ensure(), Ok(Handle::Existing(current)) if current == id));
}

#[test]
fn only_an_explicit_idle_stop_can_clear_the_current_managed_instance() {
    let supervisor = Supervisor::default();
    let owner = supervisor.ensure().unwrap();
    supervisor.profile().live.as_mut().unwrap().busy = true;
    assert_eq!(supervisor.stop(&owner), Err(Refusal::Busy));
    supervisor.profile().live.as_mut().unwrap().busy = false;
    assert_eq!(supervisor.stop(&owner), Ok(()));
    assert_eq!(supervisor.discover(), Ok(Discovery::Vacant));
    assert_eq!(supervisor.stop(&owner), Err(Refusal::StaleHandle));
}

#[test]
fn a_healthy_external_instance_can_be_reused_but_never_stopped() {
    let supervisor = Supervisor::default();
    let id = supervisor.profile().launch(None);
    assert!(matches!(supervisor.ensure(), Ok(Handle::Existing(current)) if current == id));
    // Even a caller claiming to have launched it cannot override the supervisor.
    assert_eq!(
        supervisor.stop(&Handle::Started(id, Arc::new(()))),
        Err(Refusal::NotOwner)
    );
    assert_eq!(supervisor.discover(), Ok(Discovery::Ready(id)));
}
