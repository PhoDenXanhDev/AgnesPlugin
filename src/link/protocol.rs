//! Agnes Link protocol v1 (matches `AgnesControl/protocol/schema`).

use serde_json::{json, Value};

pub(crate) const PROTOCOL_VERSION: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorCode {
    BadRequest,
    Unauthorized,
    UnknownType,
    Busy,
    Failed,
    VersionMismatch,

    LockedByRun,
}

impl ErrorCode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ErrorCode::LockedByRun => "locked_by_run",
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::Unauthorized => "unauthorized",
            ErrorCode::UnknownType => "unknown_type",
            ErrorCode::Busy => "busy",
            ErrorCode::Failed => "failed",
            ErrorCode::VersionMismatch => "version_mismatch",
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) struct Request {
    pub id: u64,
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, PartialEq)]
pub(crate) struct ProtoError {
    pub id: u64,
    pub code: ErrorCode,
    pub message: String,
}

impl ProtoError {
    pub(crate) fn new(id: u64, code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            id,
            code,
            message: message.into(),
        }
    }
}

pub(crate) fn parse(text: &str) -> Result<Request, ProtoError> {
    let value: Value = serde_json::from_str(text).map_err(|e| {
        ProtoError::new(0, ErrorCode::BadRequest, format!("invalid JSON: {e}"))
    })?;
    let id = value.get("id").and_then(Value::as_u64).unwrap_or(0);
    let v = value.get("v").and_then(Value::as_u64);
    if v != Some(PROTOCOL_VERSION) {
        return Err(ProtoError::new(
            id,
            ErrorCode::VersionMismatch,
            format!("expected \"v\": {PROTOCOL_VERSION}"),
        ));
    }
    if id == 0 {
        return Err(ProtoError::new(
            0,
            ErrorCode::BadRequest,
            "expected \"id\" to be a positive integer",
        ));
    }
    let kind = value
        .get("type")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new(id, ErrorCode::BadRequest, "expected \"type\""))?
        .to_string();
    let payload = value.get("payload").cloned().unwrap_or(Value::Null);
    Ok(Request { id, kind, payload })
}

pub(crate) fn ok(id: u64, data: Value) -> String {
    json!({ "v": PROTOCOL_VERSION, "id": id, "type": "result", "ok": true, "data": data })
        .to_string()
}

pub(crate) fn err(e: &ProtoError) -> String {
    json!({
        "v": PROTOCOL_VERSION,
        "id": e.id,
        "type": "result",
        "ok": false,
        "error": { "code": e.code.as_str(), "message": e.message },
    })
    .to_string()
}

pub(crate) fn event(name: &str, data: Value) -> String {
    json!({ "v": PROTOCOL_VERSION, "type": "event", "event": name, "data": data }).to_string()
}

#[cfg(test)]
mod tests;
