//! Poll verified package files off the render thread; commit at frame boundaries.
use crate::{
    inputs::{Contract, Inputs},
    marketplace::Manager,
    process::{HostCommand, ProcessEffect},
    runtime::Fault,
};
use freergb_core::Canvas;
use freergb_effects::{Effect, EffectContext};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

/// A child that dies again this soon after a restart is broken, not unlucky.
const RESTART_PAUSE: Duration = Duration::from_secs(60);
/// Longest wait for a restarted child; loading alone may take 6 s.
const RESTART_WAIT: Duration = Duration::from_secs(20);

enum Signal {
    Restart,
    Stop,
}

pub struct ManagedEffect {
    manager: Arc<Manager>,
    id: String,
    current: ProcessEffect,
    previous: Option<ProcessEffect>,
    candidates: mpsc::Receiver<Result<ProcessEffect, String>>,
    monitor: mpsc::Sender<Signal>,
    /// The error the running restart is meant to cure, and when it began.
    restarting: Option<(String, Instant)>,
    restarted: Option<Instant>,
    fault: Fault,
    contract: Contract,
    context: EffectContext,
}
impl ManagedEffect {
    pub fn load(
        manager: Arc<Manager>,
        id: &str,
        version: &str,
        parameters: &BTreeMap<String, f64>,
        fault: Fault,
    ) -> Result<Self, String> {
        Self::load_with_host(
            manager,
            id,
            version,
            parameters,
            fault,
            HostCommand::sibling().map_err(|e| e.to_string())?,
        )
    }
    /// Startup-only trusted executable override for process fixtures; never RPC input.
    pub fn load_with_host(
        manager: Arc<Manager>,
        id: &str,
        version: &str,
        parameters: &BTreeMap<String, f64>,
        fault: Fault,
        host: HostCommand,
    ) -> Result<Self, String> {
        let package = manager.package(id, version, parameters)?;
        let (bytes, contract) = (package.bytes, package.contract);
        let current = ProcessEffect::load_with(&host, &bytes, &package.values, contract.clone())?;
        let mut fingerprint = Sha256::digest(&bytes);
        let (sender, candidates) = mpsc::sync_channel(1);
        let (signals, signal) = mpsc::channel();
        let (monitor, monitor_id, version, parameters, granted) = (
            manager.clone(),
            id.to_owned(),
            version.to_owned(),
            parameters.clone(),
            contract.clone(),
        );
        std::thread::Builder::new()
            .name("effect-reload".into())
            .spawn(move || {
                loop {
                    let restart = match signal.recv_timeout(Duration::from_millis(500)) {
                        Ok(Signal::Restart) => true,
                        Err(mpsc::RecvTimeoutError::Timeout) => false,
                        Ok(Signal::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    if !monitor.enabled(&monitor_id) {
                        break;
                    }
                    let candidate =
                        monitor
                            .package(&monitor_id, &version, &parameters)
                            .map(|package| {
                                let next = Sha256::digest(&package.bytes);
                                if next == fingerprint && !restart {
                                    return None;
                                }
                                // A live edit must not widen what the user agreed to.
                                let result = if package.contract == granted {
                                    ProcessEffect::load_with(
                                        &host,
                                        &package.bytes,
                                        &package.values,
                                        package.contract,
                                    )
                                } else {
                                    Err("Effect permissions changed; select the effect again"
                                        .into())
                                };
                                Some((next, result))
                            });
                    let (next, result) = match candidate {
                        Ok(None) => continue,
                        Ok(Some((next, result))) => (Some(next), result),
                        Err(error) => (None, Err(error)),
                    };
                    // Never block shutdown on a render loop that has stopped consuming.
                    match sender.try_send(result) {
                        Ok(()) => {
                            if let Some(next) = next {
                                fingerprint = next;
                            }
                        }
                        Err(mpsc::TrySendError::Full(_)) => {}
                        Err(mpsc::TrySendError::Disconnected(_)) => break,
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            manager,
            id: id.into(),
            current,
            previous: None,
            candidates,
            monitor: signals,
            restarting: None,
            restarted: None,
            fault,
            contract,
            context: EffectContext::default(),
        })
    }
}
impl Effect for ManagedEffect {
    fn name(&self) -> &str {
        "Marketplace"
    }
    fn connect(&mut self, context: &EffectContext) {
        self.context = context.clone();
    }
    fn render(&mut self, time: Duration, canvas: &mut Canvas) {
        let result = if !self.manager.enabled(&self.id) {
            Err("Active effect was disabled or uninstalled".into())
        } else {
            if let Ok(candidate) = self.candidates.try_recv() {
                match candidate {
                    Ok(effect) => {
                        let old = std::mem::replace(&mut self.current, effect);
                        // A child that was replaced because it died is no way back.
                        if self.restarting.take().is_none() {
                            self.previous = Some(old);
                        }
                    }
                    Err(error) => self
                        .manager
                        .reload_error(format!("Effect reload rejected: {error}")),
                }
            }
            if let Some((error, since)) = &self.restarting {
                // The canvas keeps the last picture meanwhile.
                if since.elapsed() > RESTART_WAIT {
                    *self.fault.lock().unwrap_or_else(|e| e.into_inner()) = Some(error.clone());
                }
                return;
            }
            let inputs = Inputs::collect(&self.context, &self.contract.permissions);
            match self.current.frame_with(time, canvas, inputs.clone()) {
                Ok(()) => Ok(()),
                Err(error) => {
                    if let Some(mut previous) = self.previous.take() {
                        match previous.frame_with(time, canvas, inputs) {
                            Ok(()) => {
                                self.current = previous;
                                self.manager
                                    .reload_error(format!("Effect rolled back: {error}"));
                                Ok(())
                            }
                            Err(previous_error) => {
                                Err(format!("{error}; previous effect failed: {previous_error}"))
                            }
                        }
                    } else if self.restarted.is_none_or(|at| at.elapsed() > RESTART_PAUSE)
                        && self.monitor.send(Signal::Restart).is_ok()
                    {
                        // A busy or just woken computer misses the frame deadline
                        // once in a while. That must not cost the chosen effect.
                        self.restarted = Some(Instant::now());
                        self.restarting = Some((error, Instant::now()));
                        Ok(())
                    } else {
                        Err(error)
                    }
                }
            }
        };
        if let Err(error) = result {
            *self.fault.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
        }
    }
}
impl Drop for ManagedEffect {
    fn drop(&mut self) {
        let _ = self.monitor.send(Signal::Stop);
    }
}
