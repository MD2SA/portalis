use super::*;

impl Connection {
    // Suppress polls for these processes and `last_tunnel`; a different process is a new tunnel.
    pub(crate) fn suppress_tunnels(
        &mut self,
        identities: impl IntoIterator<Item = ProcessIdentity>,
    ) {
        let mut tunnels = self
            .stop_suppression
            .take()
            .map(|suppression| suppression.tunnels)
            .unwrap_or_default();
        merge_identities(&mut tunnels, identities.into_iter().chain(self.last_tunnel));
        self.stop_suppression = Some(StopSuppression {
            tunnels,
            started: Instant::now(),
            escalated: false,
        });
    }

    pub(crate) fn suppress_stale_polls(&mut self) {
        self.suppress_tunnels([]);
    }

    #[cfg(test)]
    pub(crate) fn backdate_stop_suppression(&mut self, by: Duration) {
        if let Some(suppression) = self.stop_suppression.as_mut() {
            suppression.started = suppression
                .started
                .checked_sub(by)
                .unwrap_or(suppression.started);
        }
    }
    pub(crate) fn has_child(&self) -> bool {
        self.child.is_some()
    }

    pub(crate) fn stop_control(&self) -> Option<Arc<dyn crate::platform::ChildStopper>> {
        self.child.as_ref()?.stop_control()
    }
    pub(crate) fn start_gpclient(&mut self, child: ChildGuard) {
        self.terminate_child();
        let child = child.with_platform_from(
            Arc::clone(&self.process_control),
            Arc::clone(&self.process_inspector),
        );
        self.child = Some(child);
        self.phase = Phase::Connecting;
        self.stop_suppression = None;
        self.last_tunnel = None;
        self.disconnect_started = None;
        self.next_generation();
    }

    pub(crate) fn cancel_connecting(&mut self) -> Option<CancelReport> {
        if !matches!(self.phase, Phase::Connecting) || self.child.is_none() {
            return None;
        }
        let report = self.child.take().and_then(|mut child| child.terminate());
        let tracked = report
            .as_ref()
            .map(|report| report.tracked.clone())
            .unwrap_or_default();
        let survivors = report.map(|report| report.survivors).unwrap_or_default();
        self.auth_cancel = None;
        self.auth_cancel_started = None;
        self.suppress_tunnels(tracked);
        self.phase = if survivors.is_empty() {
            Phase::Disconnected
        } else {
            Phase::Failed
        };
        self.disconnect_started = None;
        self.next_epoch();
        Some(CancelReport { survivors })
    }

    pub(crate) fn connected(&mut self) {
        self.phase = Phase::Connected;
        self.disconnect_started = None;
        self.next_generation();
    }

    pub(crate) fn disconnected(&mut self) {
        let report = self.child.take().and_then(|mut child| child.terminate());
        let tracked = report.map(|report| report.tracked).unwrap_or_default();
        self.phase = Phase::Disconnected;
        self.auth_cancel_started = None;
        self.disconnect_started = None;
        self.suppress_tunnels(tracked);
        self.next_generation();
    }

    pub(crate) fn force_disconnected(&mut self) {
        let mut tracked = Vec::new();
        if let Some(child) = self.child.as_mut() {
            child.refresh_tracked();
            tracked.extend(child.tracked.iter().copied());
        }
        if let Some(child) = self.child.take() {
            child.force_stop();
        }
        self.phase = Phase::Disconnected;
        self.auth_cancel_started = None;
        self.disconnect_started = None;
        self.suppress_tunnels(tracked);
        self.next_epoch();
    }

    pub(crate) fn failed(&mut self) {
        // Keep the child tracked: the tunnel may still be alive after a failed disconnect.
        self.phase = Phase::Failed;
        self.disconnect_started = None;
        self.next_generation();
    }
    pub(crate) fn terminate_child(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.terminate();
        }
    }
    pub(crate) fn reap_child(&mut self) -> Option<ExitStatus> {
        let status = self.child.as_mut()?.try_wait().ok().flatten()?;
        self.child = None;
        if !status.success() {
            self.phase = Phase::Failed;
        } else if matches!(self.phase, Phase::Connecting) {
            self.phase = Phase::Disconnected;
        }
        // The process is gone. Snapshots from while it was alive must not restore it.
        self.next_generation();
        Some(status)
    }
}
