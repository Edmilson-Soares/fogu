//! What a program for WebAssembly (`--target wasm32-wasi`) may not use. WASI preview 1 has no threads and no way to
//! change the stack, so there are no tasks; and no sockets, other programs or signals. A program that gets to one of
//! them is refused here, with the place, and never fails for that when it runs.

use super::check::{TKind, TProgram};
use super::cores::{statements, Part};
use crate::diag::{Diagnostic, Span};
use std::collections::{HashMap, VecDeque};

/// Native functions that the runtime for WebAssembly does not have, by how their names begin, and what they need. The
/// others are all there: a test below looks for each one in the library.
const MISSING: &[(&str, &str)] = &[
    ("fogu_net_", "the network"),
    ("fogu_http_", "the network"),
    ("fogu_tls_", "the network"),
    ("fogu_ws_", "the network"),
    ("fogu_grpc_", "the network"),
    ("fogu_webrtc_", "the network"),
    ("fogu_io_command", "other programs"),
    ("fogu_io_child_", "other programs"),
    ("fogu_io_output_is_text", "other programs"),
    ("fogu_io_stderr_data", "other programs"),
    ("fogu_shell_", "other programs"),
    ("fogu_ssh_", "other programs"),
    ("fogu_signal_", "signals"),
    ("fogu_security_strength", "a library that is only for a browser"),
    // it is there, and has nothing true to say
    ("fogu_io_exec_path", "the file of the program"),
];

const TASKS: &str = "tasks ('fg')";

/// What this native function needs, if WebAssembly does not have it.
pub fn missing(name: &str) -> Option<&'static str> {
    MISSING.iter().find(|(start, _)| name.starts_with(start)).map(|(_, what)| *what)
}

/// The first thing that the program gets to and that it cannot have. `module` gives the name of the standard module of
/// a place, or nothing for one of the program.
pub fn check(p: &TProgram, module: &dyn Fn(Span) -> Option<String>) -> Option<Diagnostic> {
    // who called each function first, and where
    let mut from: HashMap<usize, (Option<usize>, Span)> = HashMap::new();
    let mut next: VecDeque<Option<usize>> = VecDeque::from([None]);
    // the C of `link` can call these by name
    for (_, f) in &p.for_c {
        from.entry(*f).or_insert_with(|| {
            next.push_back(Some(*f));
            (None, Span::default())
        });
    }
    let mut methods = false;
    while let Some(at) = next.pop_front() {
        let mut found: Option<(&str, Span)> = None;
        let mut calls: Vec<(usize, Span)> = Vec::new();
        let body = &at.map_or(&p.main, |f| &p.functions[f]).body;
        statements(body, &mut |part| match part {
            Part::Launch(call) => {
                found.get_or_insert((TASKS, call.span));
            }
            Part::Expr(e) => match &e.kind {
                TKind::Spawn(..) => {
                    found.get_or_insert((TASKS, e.span));
                }
                TKind::Extern(i, _) => {
                    if let Some(what) = missing(&p.externs[*i].name) {
                        found.get_or_insert((what, e.span));
                    }
                }
                TKind::Call(f, _) | TKind::New(_, Some((f, _))) | TKind::Callback(f) | TKind::Closure(f, _) => calls.push((*f, e.span)),
                                // a method that is only known when the program runs: any of those that an `any` may have
                TKind::AnyCall("method", _) if !methods => {
                    methods = true;
                    calls.extend(p.classes.values().flat_map(|c| &c.methods).map(|m| (m.function, e.span)));
                }
                _ => {}
            },
            _ => {}
        });
        if let Some((what, span)) = found {
            return Some(refusal(p, what, span, at, &from, module));
        }
        for (f, span) in calls {
            from.entry(f).or_insert_with(|| {
                next.push_back(Some(f));
                (at, span)
            });
        }
    }
    None
}

/// Of what a standard module does, the place is the call that the program made.
fn refusal(p: &TProgram, what: &str, span: Span, at: Option<usize>, from: &HashMap<usize, (Option<usize>, Span)>, module: &dyn Fn(Span) -> Option<String>) -> Diagnostic {
    let (mut span, mut at) = (span, at);
    let mut called: Option<(String, String)> = None;
    while let (Some(name), Some(f)) = (module(span), at) {
        called = Some((p.functions[f].name.clone(), name));
        (at, span) = from[&f];
    }
    let message = match &called {
        None => format!("WebAssembly has no {what}"),
        Some((function, module)) => format!("'{function}' of {module} needs {what}, which WebAssembly does not have"),
    };
    Diagnostic::new(message, span).with_note("with --target wasm32-wasi a program has no tasks, network, other programs or signals: docs/WASM.md")
}

#[cfg(test)]
mod tests {
    /// The library of `prebuilt/std.pack` has each function that is not refused, and the linker would say so only for the
    /// programs that use it.
    #[test]
    fn what_is_not_refused_is_in_the_library() {
        // scripts/std.sh --host makes only that of this machine
        let Ok(files) = crate::driver::prebuilt::files("wasm32-wasip1", true) else { return };
        let library = &files.iter().find(|(name, _)| *name == "libfogu_std.a").unwrap().1;
        // the index of the archive: how many functions, where each one is (4 bytes), and the names, with a zero after each
        let size: usize = std::str::from_utf8(&library[56..66]).unwrap().trim().parse().unwrap();
        let index = &library[68..68 + size];
        let count = u32::from_be_bytes(index[..4].try_into().unwrap()) as usize;
        let there: std::collections::HashSet<&[u8]> = index[4 + 4 * count..].split(|b| *b == 0).collect();
        let missing: Vec<_> = crate::frontend::runtime::symbols().into_iter().map(|(n, _)| n).filter(|n| super::missing(n).is_none() && !there.contains(n.as_bytes())).collect();
        assert!(missing.is_empty(), "neither in the library nor in MISSING: {missing:?}");
    }
}
