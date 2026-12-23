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
    time::Duration,
};

pub struct ManagedEffect {
    manager: Arc<Manager>,
    id: String,
    current: ProcessEffect,
    previous: Option<ProcessEffect>,
    candidates: mpsc::Receiver<Result<ProcessEffect, String>>,
    stop: mpsc::Sender<()>,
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
        let (stop, stopping) = mpsc::channel();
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
                while matches!(
                    stopping.recv_timeout(Duration::from_millis(500)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    if !monitor.enabled(&monitor_id) {
                        break;
                    }
                    let candidate =
                        monitor
                            .package(&monitor_id, &version, &parameters)
                            .map(|package| {
                                let next = Sha256::digest(&package.bytes);
                                if next == fingerprint {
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
            stop,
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
                        self.previous = Some(std::mem::replace(&mut self.current, effect));
                    }
                    Err(error) => self
                        .manager
                        .reload_error(format!("Effect reload rejected: {error}")),
                }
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
        let _ = self.stop.send(());
    }
}
