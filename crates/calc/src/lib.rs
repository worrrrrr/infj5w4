//! Mathematical computation backend.
//!
//! Capability: `math.evaluate`
//! Input: `{"expression": "<arithmetic expression>"}`
//! Output: `{"expression": ..., "value": <number>, "formatted": "<text>"}`

mod expr;

use serde_json::{Value, json};
use wor_interface::{Backend, BackendError, BackendErrorKind};
use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport, Task};

pub use expr::{EvalError, EvalErrorKind, evaluate, format_number};

pub const MATH_CAPABILITY: &str = "math.evaluate";

/// Embedded calculator backend.
pub struct CalcBackend {
    descriptor: BackendDescriptor,
}

impl CalcBackend {
    pub fn new() -> Self {
        Self {
            descriptor: BackendDescriptor::new(
                "embedded.calc",
                "Calculator",
                env!("CARGO_PKG_VERSION"),
                BackendKind::Embedded,
                "Evaluates mathematical expressions with functions, constants and precedence",
                vec![Capability::new(MATH_CAPABILITY).expect("valid built-in capability")],
            ),
        }
    }
}

impl Default for CalcBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for CalcBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        if task.capability.as_str() != MATH_CAPABILITY {
            return Err(BackendError::unsupported(format!(
                "{} only supports {MATH_CAPABILITY}",
                self.descriptor.id
            )));
        }
        let expression = task
            .input
            .get("expression")
            .or_else(|| task.input.get("expr"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                BackendError::invalid_input("input must contain a string field 'expression'")
            })?;
        let expression = expression.trim();
        if expression.is_empty() {
            return Err(BackendError::invalid_input("expression must not be empty"));
        }
        let value = evaluate(expression).map_err(|err| {
            let kind = match err.kind {
                EvalErrorKind::InvalidInput => BackendErrorKind::InvalidInput,
                EvalErrorKind::Execution => BackendErrorKind::Execution,
            };
            BackendError::new(kind, err.message)
        })?;
        Ok(json!({
            "expression": expression,
            "value": value,
            "formatted": format_number(value),
        }))
    }

    fn health(&self) -> HealthReport {
        HealthReport::healthy("calculator ready")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wor_model::{TaskRequest, TaskStatus};

    fn task(input: Value) -> Task {
        let request = TaskRequest::new(Capability::new(MATH_CAPABILITY).unwrap(), input);
        Task {
            id: "t".into(),
            capability: request.capability,
            input: request.input,
            timeout_ms: None,
            status: TaskStatus::Running,
            backend_id: None,
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        }
    }

    #[test]
    fn evaluates_expressions_through_backend() {
        let backend = CalcBackend::new();
        let output = backend
            .execute(&task(json!({"expression": "2 + 2 * 10"})))
            .unwrap();
        assert_eq!(output["value"], 22.0);
        assert_eq!(output["formatted"], "22");
        assert_eq!(output["expression"], "2 + 2 * 10");
    }

    #[test]
    fn maps_errors_to_backend_kinds() {
        let backend = CalcBackend::new();

        let err = backend.execute(&task(json!({}))).unwrap_err();
        assert_eq!(err.kind, BackendErrorKind::InvalidInput);

        let err = backend
            .execute(&task(json!({"expression": "2 +* 3"})))
            .unwrap_err();
        assert_eq!(err.kind, BackendErrorKind::InvalidInput);

        let err = backend
            .execute(&task(json!({"expression": "1/0"})))
            .unwrap_err();
        assert_eq!(err.kind, BackendErrorKind::Execution);
        assert!(err.message.contains("division by zero"));

        let err = backend
            .execute(&task(json!({"expression": ""})))
            .unwrap_err();
        assert_eq!(err.kind, BackendErrorKind::InvalidInput);

        let mut unsupported = task(json!({"expression": "1+1"}));
        unsupported.capability = Capability::new("astro.chart").unwrap();
        let err = backend.execute(&unsupported).unwrap_err();
        assert_eq!(err.kind, BackendErrorKind::Unsupported);
    }

    #[test]
    fn descriptor_and_health() {
        let backend = CalcBackend::new();
        let descriptor = backend.descriptor();
        assert_eq!(descriptor.id, "embedded.calc");
        assert_eq!(descriptor.kind, BackendKind::Embedded);
        assert_eq!(descriptor.capabilities[0].as_str(), MATH_CAPABILITY);
        assert_eq!(backend.health().state, wor_model::HealthState::Healthy);
    }

    #[test]
    fn accepts_expr_alias() {
        let backend = CalcBackend::new();
        let output = backend.execute(&task(json!({"expr": "sqrt(81)"}))).unwrap();
        assert_eq!(output["formatted"], "9");
    }
}
