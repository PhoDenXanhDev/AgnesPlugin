use serde_json::{json, Value};

use super::protocol::{ErrorCode, ProtoError, Request};

pub(crate) const COMMANDS: &[&str] = &[
    "state",
    "snapshot",
    "act",
    "tap",
    "home_swipe",
    "system",
    "query",
    "setup",
    "agnes_request",
    "agnes_request_vars",
];

pub(crate) fn is_command(kind: &str) -> bool {
    COMMANDS.contains(&kind)
}

/// Runs a command shared by the Mihono and Control links. Queries and setups are limited to the paths
/// listed in `ops`.
pub(crate) fn run(req: &Request) -> Result<Value, ProtoError> {
    let fail = |message: String| ProtoError::new(req.id, ErrorCode::Failed, message);
    let bad = |message: &str| ProtoError::new(req.id, ErrorCode::BadRequest, message);
    let p = &req.payload;
    match req.kind.as_str() {
        "state" => {
            let since = p.get("since").and_then(Value::as_u64).unwrap_or(0);
            Ok(crate::game_ui::controller_state(since))
        }
        "snapshot" => crate::game_ui::controller_snapshot().map_err(fail),
        "act" => {
            let action = crate::game_ui::parse_controller_action(p)
                .ok_or_else(|| bad(crate::game_ui::CONTROLLER_ACTION_HINT))?;
            crate::game_ui::run_controller_action(action)
                .map(|label| json!({ "done": label }))
                .map_err(fail)
        }

        "tap" => {
            let coord = |k: &str| {
                p.get(k)
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && (0.0..=1.0).contains(v))
            };
            let (Some(x), Some(y)) = (coord("x"), coord("y")) else {
                return Err(bad("expected {x, y} within 0..1 (game window fraction)"));
            };
            crate::game_ui::window_tap(x, y)
                .map(|label| json!({ "done": label }))
                .map_err(fail)
        }
        "home_swipe" => {
            let dir = p
                .get("dir")
                .and_then(Value::as_f64)
                .filter(|d| *d != 0.0 && d.is_finite())
                .ok_or_else(|| bad("expected {dir: -1 | 1}"))?;
            crate::game_ui::controller_home_swipe(dir as f32).map_err(fail)
        }

        "system_cleanup" => crate::system::cleanup().map_err(fail),
        "system" => {
            let since = p.get("since").and_then(Value::as_u64).unwrap_or(0);
            let modules = p.get("modules").and_then(Value::as_bool).unwrap_or(false);
            Ok(crate::system::system_snapshot(since, modules))
        }

        "query" => {
            let path = p
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("expected {path, args?, refresh?}"))?;
            if !crate::ops::QUERY_PATHS.contains(&path) {
                return Err(bad(&format!("unsupported query: {path}")));
            }
            let force = p.get("refresh").and_then(Value::as_bool).unwrap_or(false);
            let args = p.get("args").cloned().unwrap_or(Value::Null);
            crate::ops::query_with(path, force, &args).map_err(|e| fail(e.message))
        }

        "setup" => {
            let op = p
                .get("op")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("expected {op, args?, refresh?}"))?;
            if !crate::ops::SETUP_OPS.contains(&op) {
                return Err(bad(&format!("unsupported setup: {op}")));
            }
            let args = p.get("args").cloned().unwrap_or(Value::Null);
            let force = p.get("refresh").and_then(Value::as_bool).unwrap_or(false);
            crate::ops::setup(op, &args, force).map_err(|e| fail(e.message))
        }

        "agnes_request" => crate::telemetry::agnes_request_run(p).map_err(
            |e: crate::telemetry::AgnesRequestError| {
                if e.bad {
                    bad(&e.message)
                } else {
                    fail(e.message)
                }
            },
        ),
        "agnes_request_vars" => Ok(crate::telemetry::agnes_request_vars()),
        other => Err(ProtoError::new(
            req.id,
            ErrorCode::UnknownType,
            format!("unsupported command: {other}"),
        )),
    }
}

#[cfg(test)]
mod tests;
