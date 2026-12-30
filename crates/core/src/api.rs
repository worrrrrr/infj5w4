//! `SystemApi` implementation: the single surface every interface talks to.

use crate::{Core, CoreError};
use serde_json::Value;
use wor_command::CommandContext;
use wor_event::Event;
use wor_interface::{ApiError, SystemApi};
use wor_model::{
    BackendInfo, CapabilityInfo, CommandResponse, Permission, Principal, SystemHealth, Task,
    TaskRequest,
};

fn map_core_error(err: CoreError) -> ApiError {
    match err {
        CoreError::PermissionDenied(message) => ApiError::Forbidden(message),
        CoreError::InvalidInput(message) => ApiError::InvalidInput(message),
        CoreError::TaskNotCancellable { id, state } => ApiError::InvalidInput(format!(
            "task '{id}' cannot be cancelled in state '{state}'"
        )),
        CoreError::TaskNotFound(id) => ApiError::NotFound(format!("task '{id}' not found")),
        CoreError::BackendNotFound(id) => ApiError::NotFound(format!("backend '{id}' not found")),
        CoreError::NotInitialized => ApiError::Unavailable("system is not initialized".into()),
        CoreError::ShuttingDown => ApiError::Unavailable("system is shutting down".into()),
        other => ApiError::Internal(other.to_string()),
    }
}

fn require(principal: &Principal, permission: Permission) -> Result<(), ApiError> {
    if principal.can(permission) {
        Ok(())
    } else {
        Err(ApiError::Forbidden(format!(
            "'{}' requires the '{}' permission (principal '{}' has role '{}')",
            permission, permission, principal.name, principal.role
        )))
    }
}

impl SystemApi for Core {
    fn authenticate(&self, token: Option<&str>) -> Result<Principal, ApiError> {
        Core::authenticate(self, token).map_err(|err| match err {
            CoreError::PermissionDenied(message) => ApiError::Unauthorized(message),
            other => map_core_error(other),
        })
    }

    fn status(&self, principal: &Principal) -> Result<Value, ApiError> {
        require(principal, Permission::Read)?;
        Ok(self.status_value(principal))
    }

    fn health(&self, principal: &Principal, refresh: bool) -> Result<SystemHealth, ApiError> {
        require(principal, Permission::Read)?;
        Ok(Core::health(self, refresh))
    }

    fn backends(&self, principal: &Principal) -> Result<Vec<BackendInfo>, ApiError> {
        require(principal, Permission::Read)?;
        Ok(Core::backends(self))
    }

    fn capabilities(&self, principal: &Principal) -> Result<Vec<CapabilityInfo>, ApiError> {
        require(principal, Permission::Read)?;
        Ok(Core::capabilities(self))
    }

    fn execute_line(
        &self,
        principal: &Principal,
        input: &str,
    ) -> Result<CommandResponse, ApiError> {
        require(principal, Permission::Read)?;
        Ok(Core::execute_line(
            self,
            &CommandContext::new(principal.clone()),
            input,
        ))
    }

    fn submit_task(&self, principal: &Principal, request: TaskRequest) -> Result<Task, ApiError> {
        require(principal, Permission::Execute)?;
        Core::submit_task(self, request, Some(principal.name.clone())).map_err(map_core_error)
    }

    fn wait_task(
        &self,
        principal: &Principal,
        id: &str,
        timeout_ms: Option<u64>,
    ) -> Result<Task, ApiError> {
        require(principal, Permission::Read)?;
        Core::wait_task(self, id, timeout_ms).map_err(map_core_error)
    }

    fn get_task(&self, principal: &Principal, id: &str) -> Result<Option<Task>, ApiError> {
        require(principal, Permission::Read)?;
        Core::get_task(self, id).map_err(map_core_error)
    }

    fn list_tasks(&self, principal: &Principal, limit: usize) -> Result<Vec<Task>, ApiError> {
        require(principal, Permission::Read)?;
        Core::list_tasks(self, limit).map_err(map_core_error)
    }

    fn cancel_task(&self, principal: &Principal, id: &str) -> Result<Task, ApiError> {
        require(principal, Permission::Execute)?;
        Core::cancel_task(self, id).map_err(map_core_error)
    }

    fn events(&self, principal: &Principal, limit: usize) -> Result<Vec<Event>, ApiError> {
        require(principal, Permission::Read)?;
        Core::events(self, limit).map_err(map_core_error)
    }
}
