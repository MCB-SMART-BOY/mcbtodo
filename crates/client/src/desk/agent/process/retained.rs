//! Opt-in lifetime for a single Pi or OMP child. Keep only its pipes and its
//! native state machine. No persisted IDs, transcript injection or prompt retry.
use super::{
    super::{control::Origin, failure::Kind},
    pipes::Pipes,
    *,
};
use mcbtodo_domain::Id;
use std::sync::{Arc, Mutex};

mod child;

#[derive(Clone, Copy, PartialEq)]
struct Owner {
    origin: Origin,
    rules: Id,
}

impl Owner {
    fn current(desk: &Desk) -> Option<Self> {
        let access = desk.agent_access();
        access.send.then_some(Self {
            origin: Origin::capture(desk),
            rules: access.revision,
        })
    }
}

#[derive(Default)]
enum Slot {
    #[default]
    Off,
    Ready(Owner, Option<Box<Live>>),
    Busy,
    Revoked,
    Expired,
}

#[derive(Default, Clone)]
pub(in crate::desk::agent) struct Continuity(Arc<Mutex<Slot>>);

impl std::fmt::Debug for Continuity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Continuity").finish_non_exhaustive()
    }
}

impl Continuity {
    pub(in crate::desk::agent) fn expire(&self) {
        if let Ok(mut slot) = self.0.lock() {
            match *slot {
                Slot::Ready(..) => *slot = Slot::Expired,
                Slot::Busy => *slot = Slot::Revoked,
                _ => {}
            }
        }
    }
}

fn expired() -> anyhow::Error {
    Kind::SessionExpired.at("上次程序连接已结束，请关闭或重新开启“保留本次对话”")
}

impl Desk {
    pub(in crate::desk::agent) fn local_continuity(&self) -> Option<&Continuity> {
        let agent = self.agent.as_ref()?;
        agent.profile.protocol.local_rpc()?;
        Some(&agent.continuity)
    }

    /// Returns (opted in, existing connection). Only local Pi and OMP
    /// selections support this. Querying status never starts a program.
    pub fn agent_session_continuity(&self) -> Option<(bool, bool)> {
        let slot = self.local_continuity()?.0.lock().ok()?;
        Some(match &*slot {
            Slot::Off => (false, false),
            Slot::Busy => (true, true),
            Slot::Ready(owner, Some(live)) => (
                true,
                Owner::current(self).as_ref() == Some(owner) && live.io.life.live(),
            ),
            _ => (true, false),
        })
    }

    /// A closed or stale link will never silently create another session.
    pub fn agent_session_expired(&self) -> bool {
        let Some(gate) = self.local_continuity() else {
            return false;
        };
        let Ok(slot) = gate.0.lock() else { return true };
        match &*slot {
            Slot::Expired | Slot::Revoked => true,
            Slot::Ready(owner, live) => {
                Owner::current(self).as_ref() != Some(owner)
                    || live.as_ref().is_some_and(|live| !live.io.life.live())
            }
            _ => false,
        }
    }

    /// Explicit per-recipient opt-in. The first direct text question opens the
    /// child. Revocation drops the pipes without waiting on the UI thread.
    pub fn set_agent_session_continuity(&self, enabled: bool) -> Result<()> {
        ensure!(!self.agent_running(), "请先等待当前程序结束回复");
        let gate = self.local_continuity().context("当前程序不支持临时接续")?;
        let mut slot = gate.0.lock().map_err(|_| expired())?;
        ensure!(
            !matches!(*slot, Slot::Busy | Slot::Revoked),
            "当前程序正在回复"
        );
        if !enabled {
            *slot = Slot::Off;
        } else {
            let current = Owner::current(self).context("当前范围不允许发送")?;
            if !matches!(&*slot, Slot::Ready(owner, live) if *owner == current
                && live.as_ref().is_none_or(|live| live.io.life.live()))
            {
                *slot = Slot::Ready(current, None);
            }
        }
        Ok(())
    }
}

// A turn exclusively owns the pipes. Never wait on a process while holding the
// shared lock. A panic, cancellation, stale grant or framing error poisons this
// connection only, even if the program eventually produced an answer.
pub(in crate::desk::agent) struct Checkout {
    gate: Continuity,
    next: Slot,
    accepted: bool,
}

impl Checkout {
    // Losing the connection does not invalidate an already verified answer.
    pub(in crate::desk::agent) fn accept(mut self) {
        self.accepted = true;
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.gate.0.lock() {
            *slot = if self.accepted && matches!(*slot, Slot::Busy) {
                std::mem::replace(&mut self.next, Slot::Expired)
            } else {
                Slot::Expired
            };
        }
    }
}

type PendingReply = ((Response, Vec<Tool>), Checkout);

impl Adapter {
    pub(in crate::desk::agent) fn continued_text(
        &self,
        desk: &Desk,
        prompt: &str,
        check: &impl Fn() -> Result<()>,
    ) -> Option<Result<PendingReply>> {
        self.profile.protocol.local_rpc()?;
        let (owner, parked) = {
            let mut slot = self.continuity.0.lock().expect("local program");
            match &*slot {
                Slot::Off => return None,
                Slot::Busy => return Some(Err(anyhow::anyhow!("请先等待上一轮回复"))),
                Slot::Expired | Slot::Revoked => return Some(Err(expired())),
                Slot::Ready(_, _) => {}
            }
            let Slot::Ready(owner, live) = std::mem::replace(&mut *slot, Slot::Busy) else {
                unreachable!()
            };
            (owner, live)
        };
        let mut lease = Checkout {
            gate: self.continuity.clone(),
            next: Slot::Expired,
            accepted: false,
        };
        Some((|| {
            ensure!(Some(owner) == Owner::current(desk), expired());
            desk.turn.check()?;
            check()?;
            let binding = self.binding()?;
            let profile = self.execution_profile();
            let mut live = match parked {
                Some(live) => {
                    ensure!(live.binding == binding && live.io.life.live(), expired());
                    live
                }
                None => Box::new(Live::start(&profile, binding)?),
            };
            let verify = || {
                check()?;
                ensure!(
                    self.binding()? == binding && Some(owner) == Owner::current(desk),
                    expired()
                );
                Ok(())
            };
            let mut decoder = stream::Decoder::default();
            let mut preview = |bytes: &[u8]| -> Result<()> {
                if decoder.feed_text(bytes)? {
                    if !desk.is_owner() {
                        verify()?;
                    }
                    let mut preview = decoder.preview(&self.name);
                    preview.model = self.model().map(|(name, _)| name.to_owned());
                    *desk.stream.lock().expect("stream") = Some(preview);
                }
                Ok(())
            };
            let start = Instant::now();
            let text = live.exchange(&profile, prompt, &desk.turn, &verify, &mut preview);
            desk.turn
                .report(|info| info.metrics.duration_ms = Some(start.elapsed().as_millis() as u64));
            let mut answer = stream::Decoder::default();
            answer.feed_text(text?.as_bytes())?;
            let verified = answer.finish_text()?;
            desk.turn.check()?;
            verify()?;
            lease.next = match live.io.life.renew() {
                Ok(()) => Slot::Ready(owner, Some(live)),
                Err(_) => Slot::Expired,
            };
            Ok((verified, lease))
        })())
    }
}

enum Client {
    Pi(mcbtodo_agent_pi::PiSession),
    Omp(mcbtodo_agent_omp::OmpSession),
}
struct Live {
    io: child::Channels,
    client: Client,
    binding: Id,
}

impl Live {
    fn start(profile: &Profile, binding: Id) -> Result<Self> {
        let (url, model) = profile.rpc_settings()?;
        let client = match profile.protocol {
            Protocol::Pi => Client::Pi(mcbtodo_agent_pi::PiLaunch::new(url, model)?.session()),
            Protocol::Omp => Client::Omp(mcbtodo_agent_omp::OmpSession::new(model)),
            _ => bail!("该程序没有本机 RPC 连接"),
        };
        Ok(Self {
            io: child::start(profile.clone())?,
            client,
            binding,
        })
    }

    fn exchange(
        &mut self,
        profile: &Profile,
        prompt: &str,
        control: &super::super::Control,
        verify: &dyn Fn() -> Result<()>,
        on_text: &mut dyn FnMut(&[u8]) -> Result<()>,
    ) -> Result<String> {
        let (_, model) = profile.rpc_settings()?;
        self.io.life.renew()?;
        let mut io = Pipes {
            input: &mut self.io.input,
            output: &mut self.io.output,
            deadline: Instant::now() + Duration::from_millis(profile.timeout_ms.unwrap_or(240_000)),
            control,
            verify,
            checked: Instant::now(),
            on_text,
            read: 0,
            written: 0,
            reply: 0,
            model,
            confirmed: false,
            prompted: false,
        };
        let answer = match &mut self.client {
            Client::Pi(session) => {
                let reply = session.run(&mut io, prompt);
                pi::finish(&mut io, reply)
            }
            Client::Omp(session) => {
                let reply = session.run(&mut io, prompt);
                omp::finish(&mut io, reply)
            }
        }?;
        ensure!(
            io.prompted && answer.len() <= LIMIT,
            "Agent 回复无效或超过 64 KiB"
        );
        Ok(answer)
    }
}

#[test]
fn only_an_accepted_unrevoked_reply_can_restore_the_connection() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (desk, _) = super::super::tests::configured_desk(&home)?;
    let owner = Owner::current(&desk).unwrap();
    let gate = Continuity::default();
    let pending = || {
        *gate.0.lock().unwrap() = Slot::Busy;
        Checkout {
            gate: gate.clone(),
            next: Slot::Ready(owner, None),
            accepted: false,
        }
    };
    pending().accept();
    assert!(matches!(*gate.0.lock().unwrap(), Slot::Ready(..)));
    // The outer identity or permission check failed after a complete reply.
    drop(pending());
    assert!(matches!(*gate.0.lock().unwrap(), Slot::Expired));
    let reply = pending();
    gate.expire();
    reply.accept();
    assert!(matches!(*gate.0.lock().unwrap(), Slot::Expired));
    Ok(())
}
