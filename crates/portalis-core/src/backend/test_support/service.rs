use crate::platform::{Service, ServiceBackendKind, ServiceError, ServiceManager, ServiceState};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ServiceCall {
    Status(Service),
    Start(Service),
    Stop(Service),
}

pub(crate) struct FakeServiceManager {
    states: Mutex<HashMap<Service, ServiceState>>,
    start_results: Mutex<VecDeque<Result<(), ServiceError>>>,
    stop_results: Mutex<VecDeque<Result<(), ServiceError>>>,
    calls: Mutex<Vec<ServiceCall>>,
    usable: bool,
    supports_user: bool,
}

impl FakeServiceManager {
    pub fn new() -> Self {
        Self {
            states: Mutex::new(HashMap::new()),
            start_results: Mutex::new(VecDeque::new()),
            stop_results: Mutex::new(VecDeque::new()),
            calls: Mutex::new(Vec::new()),
            usable: true,
            supports_user: true,
        }
    }

    pub fn with_state(self, service: Service, state: ServiceState) -> Self {
        self.set_state(service, state);
        self
    }

    pub fn with_start_result(self, result: Result<(), ServiceError>) -> Self {
        self.start_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push_back(result);
        self
    }

    pub fn set_state(&self, service: Service, state: ServiceState) {
        self.states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(service, state);
    }

    pub fn calls(&self) -> Vec<ServiceCall> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

impl Default for FakeServiceManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceManager for FakeServiceManager {
    fn backend(&self) -> ServiceBackendKind {
        ServiceBackendKind::Systemd
    }

    fn supports(&self, service: Service) -> bool {
        !service.is_user() || self.supports_user
    }

    fn is_usable(&self) -> bool {
        self.usable
    }

    fn status(&self, service: Service) -> Result<ServiceState, ServiceError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(ServiceCall::Status(service));
        Ok(self
            .states
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&service)
            .copied()
            .unwrap_or(ServiceState::Inactive))
    }

    fn start(&self, service: Service) -> Result<(), ServiceError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(ServiceCall::Start(service));
        if let Some(result) = self
            .start_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
        {
            return result;
        }
        Ok(())
    }

    fn stop(&self, service: Service) -> Result<(), ServiceError> {
        self.calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(ServiceCall::Stop(service));
        if let Some(result) = self
            .stop_results
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .pop_front()
        {
            return result;
        }
        Ok(())
    }
}
