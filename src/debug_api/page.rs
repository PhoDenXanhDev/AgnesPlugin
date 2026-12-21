//! Builds the `/html` dashboard page from the files in `trace/`.

use std::sync::OnceLock;

const FILES: &[(&str, &str)] = &[
    ("common/base.css", include_str!("trace/common/base.css")),
    ("common/util.js", include_str!("trace/common/util.js")),
    ("common/auth.js", include_str!("trace/common/auth.js")),
    ("common/tabs.js", include_str!("trace/common/tabs.js")),
    ("common/main.js", include_str!("trace/common/main.js")),
    (
        "network/network.html",
        include_str!("trace/network/network.html"),
    ),
    (
        "network/network.css",
        include_str!("trace/network/network.css"),
    ),
    (
        "network/network.js",
        include_str!("trace/network/network.js"),
    ),
    (
        "requester/requester.html",
        include_str!("trace/requester/requester.html"),
    ),
    (
        "requester/requester.css",
        include_str!("trace/requester/requester.css"),
    ),
    (
        "requester/requester.js",
        include_str!("trace/requester/requester.js"),
    ),
    (
        "dialog/dialog.html",
        include_str!("trace/dialog/dialog.html"),
    ),
    ("dialog/dialog.css", include_str!("trace/dialog/dialog.css")),
    ("dialog/dialog.js", include_str!("trace/dialog/dialog.js")),
    (
        "controller/controller.html",
        include_str!("trace/controller/controller.html"),
    ),
    (
        "controller/controller.css",
        include_str!("trace/controller/controller.css"),
    ),
    (
        "controller/controller.js",
        include_str!("trace/controller/controller.js"),
    ),
    (
        "system/system.html",
        include_str!("trace/system/system.html"),
    ),
    ("system/system.css", include_str!("trace/system/system.css")),
    ("system/system.js", include_str!("trace/system/system.js")),
    (
        "clicklog/clicklog.html",
        include_str!("trace/clicklog/clicklog.html"),
    ),
    (
        "clicklog/clicklog.css",
        include_str!("trace/clicklog/clicklog.css"),
    ),
    (
        "clicklog/clicklog.js",
        include_str!("trace/clicklog/clicklog.js"),
    ),
    ("uimap/uimap.html", include_str!("trace/uimap/uimap.html")),
    ("uimap/uimap.css", include_str!("trace/uimap/uimap.css")),
    ("uimap/uimap.js", include_str!("trace/uimap/uimap.js")),
    ("photo/photo.html", include_str!("trace/photo/photo.html")),
    ("photo/photo.css", include_str!("trace/photo/photo.css")),
    ("photo/photo.js", include_str!("trace/photo/photo.js")),
    ("mouse/mouse.css", include_str!("trace/mouse/mouse.css")),
    ("mouse/mouse.js", include_str!("trace/mouse/mouse.js")),
];

const SHELL: &str = include_str!("trace/index.html");

const MOUSE_SHELL: &str = include_str!("trace/mouse/index.html");

fn include_target(line: &str) -> Option<&str> {
    let t = line.trim();
    let inner = t
        .strip_prefix("<!--")
        .and_then(|s| s.strip_suffix("-->"))
        .or_else(|| t.strip_prefix("/*").and_then(|s| s.strip_suffix("*/")))
        .or_else(|| t.strip_prefix("//"))?;
    inner
        .trim()
        .strip_prefix("@include")?
        .trim()
        .split_whitespace()
        .next()
}

pub(crate) fn assemble(shell: &str, files: &[(&str, &str)]) -> Result<String, String> {
    let mut out =
        String::with_capacity(shell.len() + files.iter().map(|(_, c)| c.len()).sum::<usize>());
    for line in shell.lines() {
        match include_target(line) {
            Some(path) => {
                let content = files
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, c)| *c)
                    .ok_or_else(|| format!("missing include file: {path}"))?;
                out.push_str(content);
                if !content.ends_with('\n') {
                    out.push('\n');
                }
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    Ok(out)
}

pub(crate) fn dashboard_html() -> &'static str {
    static PAGE: OnceLock<String> = OnceLock::new();
    PAGE.get_or_init(|| {
        assemble(SHELL, FILES).unwrap_or_else(|e| format!("<!doctype html><p>{e}</p>"))
    })
}

pub(crate) fn mouse_html() -> &'static str {
    static PAGE: OnceLock<String> = OnceLock::new();
    PAGE.get_or_init(|| {
        assemble(MOUSE_SHELL, FILES).unwrap_or_else(|e| format!("<!doctype html><p>{e}</p>"))
    })
}

#[cfg(test)]
mod tests;
