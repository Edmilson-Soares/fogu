//! `fogu check --effects`, experimental: which capabilities each function uses, and which errors it may give, with
//! no annotation in the program. What it says and what it does not is in docs/EFFECTS.md.
//!
//! The program is a graph: its functions, the values that are functions, and at the end the native functions.
//! What a function reaches is what it uses. Where the target of a call is not known, there is a step to each
//! one that it may be, and what is only reached in that way is possible, not certain. Nothing is left out.

use super::ast::BinOp;
use super::check::{Place, TExpr, TFunction, TKind, TOp, TProgram, TStmt, Type};
use super::cores::{functions_in_classes, statements, Part};
use super::modules::{demangle, quoted, Sources};
use super::stdlib;
use crate::diag::Span;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

const FILES: u8 = 1;
const NETWORK: u8 = 2;
const PROCESSES: u8 = 4;
const ENVIRONMENT: u8 = 8;
const CLOCK: u8 = 16;
const RANDOMNESS: u8 = 32;
const FOREIGN: u8 = 64;
const UNSAFE: u8 = 128;
const ALL: u8 = 255;

const NAMES: [&str; 8] = ["files", "network", "processes", "environment", "clock", "randomness", "foreign", "unsafe"];

/// What each native function of the standard modules uses: the first line that fits. A name that ends in `*` is
/// the start of others. One that is in no line may use everything, and a test refuses it.
const NATIVE: &[(&str, u8)] = &[
    ("fogu_bytes_*", 0),
    ("fogu_text_*", 0),
    ("fogu_json_*", 0),
    ("fogu_json5_*", 0),
    ("fogu_toml_*", 0),
    ("fogu_xml_*", 0),
    ("fogu_yaml_*", 0),
    ("fogu_csv_*", 0),
    ("fogu_regex_*", 0),
    ("fogu_cli_*", 0),
    ("fogu_sync_*", 0),
    ("fogu_markdown_*", 0),
    ("fogu_plot_*", 0),
    // it counts how long the attack would take, and how long that took
    ("fogu_security_strength", CLOCK),
    ("fogu_security_*", 0),
    ("fogu_math_random*", RANDOMNESS),
    ("fogu_math_seed", RANDOMNESS),
    ("fogu_math_*", 0),
    // the templates of a folder
    ("fogu_html_render", FILES),
    ("fogu_html_*", 0),
    // the fonts of the system, and those of the user
    ("fogu_image_svg", FILES | ENVIRONMENT),
    ("fogu_image_text", FILES | ENVIRONMENT),
    ("fogu_image_measure", FILES | ENVIRONMENT),
    ("fogu_image_*", 0),
    // a workbook has the date when it was made
    ("fogu_excel_make", CLOCK),
    ("fogu_excel_*", FILES),
    ("fogu_pb_schema", FILES),
    ("fogu_pb_*", 0),
    ("fogu_zip_put", 0),
    ("fogu_zip_name", 0),
    ("fogu_zip_data", 0),
    ("fogu_zip_gzip", 0),
    ("fogu_zip_gunzip", 0),
    ("fogu_zip_*", FILES | RANDOMNESS),
    ("fogu_embedded_extract", FILES | ENVIRONMENT | RANDOMNESS),
    ("fogu_embedded_*", 0),
    ("fogu_time_now", CLOCK),
    ("fogu_time_monotonic", CLOCK),
    // TZ, and the zones of the system
    ("fogu_time_local_offset", FILES | ENVIRONMENT),
    ("fogu_time_*", 0),
    ("fogu_crypto_random*", RANDOMNESS),
    ("fogu_crypto_generate", RANDOMNESS),
    ("fogu_crypto_encrypt", RANDOMNESS),
    ("fogu_crypto_seal", RANDOMNESS),
    ("fogu_crypto_sign", RANDOMNESS),
    ("fogu_crypto_uuid_random", RANDOMNESS),
    ("fogu_crypto_uuid_ordered", CLOCK | RANDOMNESS),
    ("fogu_crypto_password_hash", RANDOMNESS),
    ("fogu_crypto_password_old", RANDOMNESS),
    ("fogu_crypto_password_generate", RANDOMNESS),
    ("fogu_crypto_password_phrase", RANDOMNESS),
    ("fogu_crypto_*", 0),
    ("fogu_log_level", ENVIRONMENT),
    ("fogu_log_output", FILES),
    ("fogu_log_write", FILES | ENVIRONMENT | CLOCK),
    ("fogu_log_*", 0),
    ("fogu_test_setting", ENVIRONMENT),
    ("fogu_test_event", FILES | ENVIRONMENT),
    ("fogu_test_*", 0),
    // what the last operation left, and names of files as text
    ("fogu_io_text", 0),
    ("fogu_io_data", 0),
    ("fogu_io_item", 0),
    ("fogu_io_item_count", 0),
    ("fogu_io_problem", 0),
    ("fogu_io_code", 0),
    ("fogu_io_size", 0),
    ("fogu_io_modified", 0),
    ("fogu_io_stderr", 0),
    ("fogu_io_stderr_data", 0),
    ("fogu_io_output_is_text", 0),
    ("fogu_io_split_lines", 0),
    ("fogu_io_normalize", 0),
    ("fogu_io_is_absolute", 0),
    ("fogu_io_dirname", 0),
    ("fogu_io_basename", 0),
    ("fogu_io_extname", 0),
    ("fogu_io_stem", 0),
    ("fogu_io_windows_name", 0),
    // the terminal, and the end of the program, are not capabilities here
    ("fogu_io_print", 0),
    ("fogu_io_is_terminal", 0),
    ("fogu_io_stdin_take", 0),
    ("fogu_io_exit", 0),
    ("fogu_io_env", ENVIRONMENT),
    ("fogu_io_environment", ENVIRONMENT),
    ("fogu_io_set_env", ENVIRONMENT),
    ("fogu_io_unset_env", ENVIRONMENT),
    ("fogu_io_args", ENVIRONMENT),
    ("fogu_io_pid", ENVIRONMENT),
    ("fogu_io_cores", ENVIRONMENT),
    ("fogu_io_os", ENVIRONMENT),
    ("fogu_io_arch", ENVIRONMENT),
    ("fogu_io_cwd", ENVIRONMENT),
    ("fogu_io_chdir", ENVIRONMENT),
    ("fogu_io_exec_path", ENVIRONMENT),
    ("fogu_io_temp_dir", ENVIRONMENT),
    // the other program receives the environment of this one, and is looked for in the folders of PATH
    ("fogu_io_command_start", FILES | PROCESSES | ENVIRONMENT | CLOCK),
    ("fogu_io_command*", 0),
    ("fogu_io_child_*", PROCESSES | CLOCK),
    ("fogu_io_write_atomic", FILES | RANDOMNESS),
    ("fogu_io_kind", FILES),
    ("fogu_io_read", FILES),
    ("fogu_io_read_bytes", FILES),
    ("fogu_io_write", FILES),
    ("fogu_io_fsync", FILES),
    ("fogu_io_list", FILES),
    ("fogu_io_mkdir", FILES),
    ("fogu_io_remove", FILES),
    ("fogu_io_remove_all", FILES),
    ("fogu_io_copy", FILES),
    ("fogu_io_move", FILES),
    // these follow the links of the disk
    ("fogu_io_real", FILES | ENVIRONMENT),
    ("fogu_io_glob", FILES),
    ("fogu_io_is_inside", FILES | ENVIRONMENT),
    ("fogu_shell_run", FILES | PROCESSES | ENVIRONMENT | CLOCK),
    ("fogu_shell_which", FILES | ENVIRONMENT),
    ("fogu_shell_*", 0),
    ("fogu_signal_name", 0),
    ("fogu_signal_*", PROCESSES),
    ("fogu_ssh_word", 0),
    ("fogu_ssh_problem", 0),
    ("fogu_ssh_code", 0),
    ("fogu_ssh_start", FILES | PROCESSES | ENVIRONMENT),
    ("fogu_ssh_*", PROCESSES),
    ("fogu_net_text", 0),
    ("fogu_net_sender", 0),
    ("fogu_net_problem", 0),
    ("fogu_net_code", 0),
    ("fogu_net_data", 0),
    ("fogu_net_*", NETWORK | CLOCK),
    ("fogu_tls_item", 0),
    ("fogu_tls_item_count", 0),
    ("fogu_tls_number", 0),
    ("fogu_tls_problem", 0),
    ("fogu_tls_peer", 0),
    ("fogu_tls_describe", CLOCK),
    ("fogu_tls_self_signed", CLOCK | RANDOMNESS),
    ("fogu_tls_close", NETWORK),
    ("fogu_tls_failed", NETWORK),
    // the certificates of the system, SSL_CERT_FILE, and the files that the program gives
    ("fogu_tls_warm", FILES | ENVIRONMENT),
    ("fogu_tls_*", FILES | NETWORK | ENVIRONMENT | CLOCK | RANDOMNESS),
    ("fogu_http_item", 0),
    ("fogu_http_item_count", 0),
    ("fogu_http_body", 0),
    ("fogu_http_problem", 0),
    ("fogu_http_status", 0),
    ("fogu_http_persistent", 0),
    ("fogu_http_header", 0),
    ("fogu_http_url", 0),
    ("fogu_http_join", 0),
    ("fogu_http_target", 0),
    ("fogu_http_form", 0),
    ("fogu_http_encode", 0),
    ("fogu_http_server", 0),
    ("fogu_http_close", 0),
    ("fogu_http_is_closed", 0),
    ("fogu_http_busy", 0),
    // the date of an answer
    ("fogu_http_start", CLOCK),
    // the key that seals `http.problem`
    ("fogu_http_seal", RANDOMNESS),
    ("fogu_http_verifies", RANDOMNESS),
    ("fogu_http_logged", RANDOMNESS),
    ("fogu_http_*", NETWORK | CLOCK),
    ("fogu_grpc_text", 0),
    ("fogu_grpc_data", 0),
    ("fogu_grpc_code", 0),
    ("fogu_grpc_until", CLOCK),
    ("fogu_grpc_*", NETWORK | CLOCK),
    ("fogu_ws_text", 0),
    ("fogu_ws_data", 0),
    ("fogu_ws_code", 0),
    ("fogu_ws_accept", RANDOMNESS),
    ("fogu_ws_*", NETWORK | CLOCK | RANDOMNESS),
    ("fogu_webrtc_text", 0),
    ("fogu_webrtc_data", 0),
    ("fogu_webrtc_problem", 0),
    ("fogu_webrtc_code", 0),
    ("fogu_webrtc_*", NETWORK | CLOCK | RANDOMNESS),
];

fn native(name: &str) -> Option<u8> {
    let fits = |known: &str| known.strip_suffix('*').map_or(known == name, |start| name.starts_with(start));
    NATIVE.iter().find(|(known, _)| fits(known)).map(|n| n.1)
}

/// A place of the graph.
enum Node {
    Function(usize),
    /// The same without what its parameters that are functions do: who calls it says which ones they are.
    Inner(usize),
    /// The top level of a file, which runs when the program starts; that of the first file is `main`.
    Start(usize),
    /// Any function of the program with this type.
    Value(Type),
    /// Any function that may be in an `any`, and any method of a struct that is in one.
    Dynamic,
    /// A native function, or one of C.
    Extern(usize),
    /// The libraries of `link`: C can run code of theirs before `main`, with no call.
    Linked,
    /// `case <-timeout(ms)`.
    Timeout,
    /// What only `unsafe { }` can do with a pointer.
    Pointer,
}

#[derive(PartialEq, Eq, Hash)]
enum Key {
    Value(Type),
    Extern(usize),
    Dynamic,
    Linked,
    Timeout,
    Pointer,
}

/// A step: where to, and whether it is certain that this is what is called.
type Edge = (usize, bool);

/// Where a value that is a function comes from.
#[derive(Clone)]
enum From {
    /// This one, with what it keeps.
    Closure(usize, Vec<From>),
    Local(usize),
    Unknown,
}

enum Site {
    Call(usize, Vec<From>),
    /// A call of a value, and its type.
    Value(From, Type),
}

/// What one function has, before the graph is made.
#[derive(Default)]
struct Body {
    sites: Vec<Site>,
    /// How many times each local gets a value, and the one that a declaration gives it.
    writes: HashMap<usize, usize>,
    given: HashMap<usize, From>,
    /// The parameters that it calls, or gives to who calls them.
    called: HashSet<usize>,
}

/// An `error(...)` of the program.
struct Made {
    text: String,
    code: Option<String>,
    span: Span,
}

#[derive(Clone, Default)]
struct Errors {
    made: BTreeSet<usize>,
    /// Those that its parameters bring.
    received: bool,
    /// Any error of the program.
    any: bool,
}

struct Graph<'a> {
    p: &'a TProgram,
    sources: &'a Sources,
    paths: Vec<&'a str>,
    /// Is each file a standard module?
    standard: Vec<bool>,
    /// The functions that are values may come from outside: it is a library.
    open: bool,
    /// A function may come out of an `any`, with another type.
    dynamic: bool,
    nodes: Vec<Node>,
    edges: Vec<Vec<Edge>>,
    index: HashMap<Key, usize>,
    /// The `Inner` of a function, or itself if it calls no parameter.
    inner: Vec<usize>,
    /// The file of each node.
    files: Vec<usize>,
    made: Vec<Made>,
    /// What each node gives by itself.
    errors: Vec<Errors>,
    /// The types that may bring an error.
    carriers: RefCell<HashMap<Type, bool>>,
}

/// Does an `any` have a function of the program somewhere? As in `cores`.
fn has_function(t: Type) -> bool {
    match t {
        Type::Fn(_) => true,
        Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) => has_function(*t),
        Type::Union(members) => members.iter().any(|t| has_function(*t)),
        _ => false,
    }
}

/// May a value of this type bring an error?
fn carries(p: &TProgram, t: Type, seen: &mut HashSet<Type>) -> bool {
    match t {
        Type::Error | Type::Fallible(_) | Type::Any | Type::Fn(_) => true,
        Type::Struct(i, _) => seen.insert(t) && p.structs[i as usize].iter().any(|t| carries(p, *t, seen)),
        Type::Optional(t) | Type::List(t) | Type::Array(t, _) | Type::Map(_, t) | Type::Chan(t) | Type::Task(t) | Type::Ref(_, t) | Type::Ptr(_, t) | Type::Named(_, _, t) => {
            carries(p, *t, seen)
        }
        Type::Union(members) => members.iter().any(|t| carries(p, *t, seen)),
        _ => false,
    }
}

/// Is one of its results an error?
fn fails(t: Type) -> bool {
    matches!(t, Type::Error | Type::Fallible(_) | Type::Optional(Type::Error))
}

/// The text of an error as the program has it: what is only known when it runs is `...`.
fn text_of(e: &TExpr) -> String {
    match &e.kind {
        TKind::Str(s) => s.clone(),
        TKind::Convert(a) | TKind::Copy(a) | TKind::CloneOpt(a) | TKind::TempRef(a) => text_of(a),
        TKind::Binary(BinOp::Add, a, b) => (text_of(a) + &text_of(b)).replace("......", "..."),
        _ => "...".into(),
    }
}

fn is_pointer(e: &TExpr) -> bool {
    matches!(e.ty, Type::Ptr(..))
}

/// Does the expression by itself, without what is inside, do what only `unsafe { }` can?
fn is_unsafe(e: &TExpr) -> bool {
    match &e.kind {
        TKind::Offset(..) => true,
        TKind::Deref(a) | TKind::Field(a, _) | TKind::FieldAddr(a, _) | TKind::Index(a, _) | TKind::IndexAddr(a, _) => is_pointer(a),
        TKind::Convert(a) => is_pointer(a) && !is_pointer(e),
        _ => false,
    }
}

/// Every statement, also inside others, but not those inside expressions.
fn each(body: &[TStmt], see: &mut dyn FnMut(&TStmt)) {
    for s in body {
        see(s);
        match s {
            TStmt::If(_, a, b) | TStmt::Loop { body: a, step: b, .. } => {
                each(a, see);
                each(b, see);
            }
            TStmt::Select { cases, default } => cases.iter().map(|c| &c.body).chain(default).for_each(|b| each(b, see)),
            _ => {}
        }
    }
}

fn origin(e: &TExpr) -> From {
    match &e.kind {
        TKind::Closure(f, kept) => From::Closure(*f, kept.iter().map(origin).collect()),
        TKind::Load(Place::Local(l)) | TKind::Move(Place::Local(l)) => From::Local(*l),
        TKind::CloneOpt(a) | TKind::Copy(a) | TKind::TempRef(a) => origin(a),
        _ => From::Unknown,
    }
}

/// The first place that the statements have.
fn first_span(body: &[TStmt]) -> Option<Span> {
    let mut first = None;
    statements(body, &mut |part| {
        if let Part::Expr(e) | Part::Launch(e) | Part::Send(e) = part {
            first.get_or_insert(e.span);
        }
    });
    first
}

impl<'a> Graph<'a> {
    fn new(p: &'a TProgram, modules: &[String], sources: &'a Sources, open: bool) -> Self {
        let paths = sources.paths();
        let count = p.functions.len();
        let mut g = Graph {
            p,
            sources,
            standard: paths.iter().map(|p| stdlib::find(p).is_some()).collect(),
            open,
            dynamic: false,
            nodes: (0..count).map(Node::Function).chain((0..paths.len()).map(Node::Start)).collect(),
            edges: vec![Vec::new(); count + paths.len()],
            index: HashMap::new(),
            inner: (0..count).collect(),
            files: Vec::new(),
            made: Vec::new(),
            errors: vec![Errors::default(); count + paths.len()],
            carriers: RefCell::default(),
            paths,
        };
        // the names say the module; those of the functions without a name, and of a program with one file, do not
        for f in &p.functions {
            let module = f.name.find("$m").and_then(|at| f.name[at + 2..].split(|c: char| !c.is_ascii_digit()).next()?.parse::<usize>().ok());
            let file = module.and_then(|m| g.paths.iter().position(|path| modules.get(m).is_some_and(|m| m == path)));
            g.files.push(file.or_else(|| first_span(&f.body).map(|s| sources.file(s))).unwrap_or(0));
        }
        g.files.extend(0..g.paths.len());
        g.dynamic = functions_in_classes(p);
        for f in p.functions.iter().chain([&p.main]) {
            statements(&f.body, &mut |part| {
                if let Part::Expr(e) = part {
                    g.dynamic |= matches!(&e.kind, TKind::FromAny(..) if has_function(e.ty)) || matches!(&e.kind, TKind::ToAny(a) if has_function(a.ty));
                }
            });
        }
        let mut bodies: Vec<Body> = (0..count + g.paths.len()).map(|_| Body::default()).collect();
        for (i, f) in p.functions.iter().enumerate() {
            let received = f.params.iter().any(|t| g.carries(*t));
            g.errors[i].received = received;
            let relevant = received || g.carries(f.ret);
            g.body(i, &f.body, relevant, &mut bodies[i]);
        }
        // each statement of `main` is of the file where it was written
        for s in &p.main.body {
            let one = std::slice::from_ref(s);
            let file = first_span(one).map_or(0, |s| sources.file(s));
            g.body(count + file, one, true, &mut bodies[count + file]);
        }
        // a variable of `main` may have its value in the statements of one file and be called in those of another
        let mut writes = HashMap::<usize, usize>::new();
        bodies[count..].iter().flat_map(|b| &b.writes).for_each(|(l, n)| *writes.entry(*l).or_default() += n);
        bodies[count..].iter_mut().for_each(|b| b.writes.clone_from(&writes));
        g.edges[count].extend((1..g.paths.len()).map(|i| (count + i, true)));
        g.parameters(&mut bodies);
        for (at, body) in bodies.iter().enumerate() {
            for site in &body.sites {
                g.site(at, site, &bodies);
            }
        }
        g
    }

    fn carries(&self, t: Type) -> bool {
        if let Some(known) = self.carriers.borrow().get(&t) {
            return *known;
        }
        let found = carries(self.p, t, &mut HashSet::new());
        self.carriers.borrow_mut().insert(t, found);
        found
    }

    fn add(&mut self, node: Node, file: usize) -> usize {
        self.nodes.push(node);
        self.edges.push(Vec::new());
        self.files.push(file);
        self.errors.push(Errors::default());
        self.nodes.len() - 1
    }

    fn node(&mut self, key: Key, node: Node) -> usize {
        match self.index.get(&key) {
            Some(i) => *i,
            None => {
                let i = self.add(node, usize::MAX);
                self.index.insert(key, i);
                i
            }
        }
    }

    /// Reads one body: what it uses by itself goes to the graph, and its calls to `found`.
    fn body(&mut self, at: usize, body: &[TStmt], relevant: bool, found: &mut Body) {
        let mut errors = std::mem::take(&mut self.errors[at]);
        let mut edges: Vec<Edge> = Vec::new();
        let (mut raw, mut waits) = (false, false);
        let own = |body: &[TStmt], found: &mut Body, raw: &mut bool, waits: &mut bool| {
            each(body, &mut |s| match s {
                TStmt::Poke(a, _) | TStmt::SetField(a, ..) | TStmt::SetIndex(a, ..) => *raw |= is_pointer(a),
                TStmt::Select { cases, .. } => *waits |= cases.iter().any(|c| matches!(c.op, TOp::Timeout(_))),
                TStmt::Store(Place::Local(l), e) => {
                    found.given.insert(*l, origin(e));
                }
                _ => {}
            });
        };
        own(body, found, &mut raw, &mut waits);
        let calls = |g: &mut Self, call: &TExpr, found: &mut Body, edges: &mut Vec<Edge>| match &call.kind {
            TKind::Call(f, args) => found.sites.push(Site::Call(*f, args.iter().map(origin).collect())),
            // the first parameter is the new struct
            TKind::New(_, Some((f, args))) => found.sites.push(Site::Call(*f, std::iter::once(From::Unknown).chain(args.iter().map(origin)).collect())),
            TKind::CallValue(f, _) => found.sites.push(Site::Value(origin(f), f.ty)),
            TKind::AnyCall("call" | "method", _) => edges.push((g.node(Key::Dynamic, Node::Dynamic), false)),
            TKind::Extern(i, _) => edges.push((g.node(Key::Extern(*i), Node::Extern(*i)), true)),
            _ => {}
        };
        statements(body, &mut |part| match part {
            // the arguments of the new task are seen by themselves
            Part::Launch(call) => calls(self, call, found, &mut edges),
            Part::Expr(e) => {
                calls(self, e, found, &mut edges);
                raw |= is_unsafe(e);
                match &e.kind {
                    TKind::Spawn(call, ..) => calls(self, call, found, &mut edges),
                    TKind::Block(body, _) | TKind::Try(_, body, _) => own(body, found, &mut raw, &mut waits),
                    TKind::MakeError(message, code) if relevant => {
                        errors.made.insert(self.made.len());
                        self.made.push(Made { text: text_of(message), code: code.as_ref().map(|c| text_of(c)), span: e.span });
                    }
                    // from another task, or from anywhere
                    TKind::Recv(from) if !matches!(from.ty.inner_ref(), Type::Task(_)) => errors.any |= relevant && self.carries(e.ty),
                    TKind::Load(Place::Global(_)) | TKind::Move(Place::Global(_)) | TKind::AddrOf(Place::Global(_)) => errors.any |= relevant && self.carries(e.ty),
                    TKind::AnyCall("call" | "method", _) => errors.any |= relevant,
                    // its address: something else may write there
                    TKind::AddrOf(Place::Local(l)) => *found.writes.entry(*l).or_default() += 2,
                    _ => {}
                }
            }
            // what a `select` receives is only seen by its channel
            Part::Send(c) => errors.any |= relevant && matches!(c.ty.inner_ref(), Type::Chan(_)) && self.carries(c.ty),
            Part::Write(Place::Local(l)) => *found.writes.entry(l).or_default() += 1,
            // a function in a field or a list is found by its type
            Part::Write(_) | Part::Keep(..) => {}
        });
        self.errors[at] = errors;
        if waits {
            edges.push((self.node(Key::Timeout, Node::Timeout), true));
        }
        if raw && !self.standard[self.files[at]] {
            edges.push((self.node(Key::Pointer, Node::Pointer), true));
        }
        self.edges[at].extend(edges);
    }

    /// Where the value comes from, seen through the variables that get only one: a closure, or a parameter.
    fn settle<'f>(&self, at: usize, from: &'f From, body: &'f Body) -> &'f From {
        let mut from = from;
        // a variable may have the value of another, but not in a circle for long
        for _ in 0..8 {
            let From::Local(l) = from else { return from };
            let writes = body.writes.get(l).copied().unwrap_or(0);
            if self.p.functions.get(at).is_some_and(|f| *l < f.params.len()) {
                return if writes == 0 { from } else { &From::Unknown };
            }
            match body.given.get(l) {
                Some(given) if writes == 1 => from = given,
                _ => return &From::Unknown,
            }
        }
        &From::Unknown
    }

    /// The parameters that `at` calls if this value is called.
    fn asks(&self, at: usize, from: &From, bodies: &[Body], out: &mut HashSet<usize>) {
        match self.settle(at, from, &bodies[at]) {
            From::Local(l) => {
                out.insert(*l);
            }
            From::Closure(f, kept) => bodies[*f].called.iter().filter_map(|k| kept.get(*k)).for_each(|k| self.asks(at, k, bodies, out)),
            From::Unknown => {}
        }
    }

    /// Which parameters each function calls, until nothing changes; those have an `Inner`.
    fn parameters(&mut self, bodies: &mut [Body]) {
        let count = self.p.functions.len();
        loop {
            let mut changed = false;
            for at in 0..count {
                let mut called = HashSet::new();
                for site in &bodies[at].sites {
                    match site {
                        Site::Value(from, _) => self.asks(at, from, bodies, &mut called),
                        Site::Call(f, args) => bodies[*f].called.iter().filter_map(|k| args.get(*k)).for_each(|a| self.asks(at, a, bodies, &mut called)),
                    }
                }
                changed |= !called.is_subset(&bodies[at].called);
                bodies[at].called.extend(called);
            }
            if !changed {
                break;
            }
        }
        for at in 0..count {
            if bodies[at].called.is_empty() {
                continue;
            }
            // what the function does goes to the new place; the function itself is that, and any value in its parameters
            let i = self.add(Node::Inner(at), self.files[at]);
            self.edges[i] = std::mem::take(&mut self.edges[at]);
            self.errors[i] = self.errors[at].clone();
            self.inner[at] = i;
            self.edges[at].push((i, true));
            let types: Vec<Type> = bodies[at].called.iter().map(|k| self.p.functions[at].params[*k]).collect();
            types.into_iter().for_each(|t| self.any_value(at, t));
        }
    }

    /// `at` calls a value of this type, and nothing else is known.
    fn any_value(&mut self, at: usize, t: Type) {
        let value = self.node(Key::Value(t), Node::Value(t));
        self.edges[at].push((value, false));
    }

    fn site(&mut self, at: usize, site: &Site, bodies: &[Body]) {
        let to = self.inner.get(at).copied().unwrap_or(at);
        match site {
            Site::Value(from, t) => self.called(at, to, from, *t, bodies),
            Site::Call(f, args) if args.len() == self.p.functions[*f].params.len() => {
                self.edges[to].push((self.inner[*f], true));
                for k in &bodies[*f].called {
                    self.called(at, to, &args[*k], self.p.functions[*f].params[*k], bodies);
                }
            }
            // only to check it: nothing gives it its arguments
            Site::Call(f, _) => self.edges[to].push((*f, true)),
        }
    }

    /// A value of type `t` is called because of `at`, whose steps start in `to`.
    fn called(&mut self, at: usize, to: usize, from: &From, t: Type, bodies: &[Body]) {
        match self.settle(at, from, &bodies[at]) {
            // who calls this function says it
            From::Local(_) => {}
            From::Closure(f, kept) => {
                self.edges[to].push((self.inner[*f], true));
                for k in &bodies[*f].called {
                    let from = kept.get(*k).unwrap_or(&From::Unknown);
                    self.called(at, to, from, self.p.functions[*f].params[*k], bodies);
                }
            }
            From::Unknown => self.any_value(to, t),
        }
    }

    /// What the values that are functions may be, and what C may call.
    fn values(&mut self) {
        let p = self.p;
        let mut from_c: Vec<Edge> = p.for_c.iter().map(|f| (f.1, false)).collect();
        for f in p.functions.iter().chain([&p.main]) {
            statements(&f.body, &mut |part| {
                if let Part::Expr(TExpr { kind: TKind::Callback(f), .. }) = part {
                    from_c.push((*f, false));
                }
            });
        }
        let methods = p.classes.values().flat_map(|c| &c.methods).map(|m| (m.function, false));
        let all: Vec<Edge> = p.closures.iter().map(|c| (c.function, false)).chain(methods).collect();
        for i in 0..self.nodes.len() {
            match self.nodes[i] {
                Node::Value(ty) if !self.dynamic => {
                    let ty = ty.inner_ref().inner();
                    self.edges[i].extend(p.closures.iter().filter(|c| c.ty == ty).map(|c| (c.function, false)));
                }
                Node::Value(_) | Node::Dynamic => self.edges[i].extend(&all),
                Node::Extern(e) if native(&p.externs[e].name).is_none() => self.edges[i].extend(&from_c),
                Node::Linked => self.edges[i].extend(&from_c),
                _ => {}
            }
        }
        for e in &mut self.edges {
            // a step that is certain comes first, and is enough
            e.sort_by_key(|(to, certain)| (*to, !*certain));
            e.dedup_by_key(|e| e.0);
        }
    }

    /// The code in other languages of the project or package that has this file.
    fn link(&mut self, file: usize) {
        let linked = self.node(Key::Linked, Node::Linked);
        let start = self.p.functions.len() + file;
        self.edges[start].push((linked, false));
    }

    /// What a place uses by itself: for certain, and perhaps.
    fn own(&self, i: usize) -> (u8, u8) {
        match self.nodes[i] {
            Node::Timeout => (CLOCK, 0),
            Node::Pointer => (UNSAFE, 0),
            Node::Value(_) | Node::Dynamic if self.open => (0, ALL),
            Node::Linked => (0, ALL),
            Node::Extern(e) => match native(&self.p.externs[e].name) {
                Some(uses) => (uses, 0),
                None if self.p.externs[e].name.starts_with("fogu_") => (0, ALL),
                // nobody knows what C does
                None => (FOREIGN | UNSAFE, ALL),
            },
            _ => (0, 0),
        }
    }

    fn is_value(&self, i: usize) -> bool {
        matches!(self.nodes[i], Node::Value(_) | Node::Dynamic)
    }

    /// For each place, the next step to what uses `capability`, or itself: with only steps that are certain, or with any.
    fn towards(&self, back: &[Vec<Edge>], capability: u8, certain: bool) -> Vec<Option<usize>> {
        let mut next = vec![None; self.nodes.len()];
        let mut queue = VecDeque::new();
        for (i, next) in next.iter_mut().enumerate() {
            let (sure, may) = self.own(i);
            if (if certain { sure } else { sure | may }) & capability != 0 {
                *next = Some(i);
                queue.push_back(i);
            }
        }
        while let Some(i) = queue.pop_front() {
            for &(from, sure) in &back[i] {
                if (sure || !certain) && next[from].is_none() {
                    next[from] = Some(i);
                    queue.push_back(from);
                }
            }
        }
        next
    }

    /// Until nothing changes: a function gives the errors of those that it calls.
    fn spread(&self) -> Vec<Errors> {
        let mut all = self.errors.clone();
        if self.open {
            all.iter_mut().enumerate().filter(|(i, _)| self.is_value(*i)).for_each(|(_, e)| e.any = true);
        }
        let relevant: Vec<bool> = (0..all.len())
            .map(|i| match self.nodes[i] {
                Node::Function(f) | Node::Inner(f) => {
                    let f = &self.p.functions[f];
                    self.carries(f.ret) || f.params.iter().any(|t| self.carries(*t))
                }
                _ => true,
            })
            .collect();
        loop {
            let mut changed = false;
            for i in (0..all.len()).rev().filter(|i| relevant[*i]) {
                let mut mine = std::mem::take(&mut all[i]);
                let before = (mine.made.len(), mine.any);
                for &(to, _) in self.edges[i].iter().filter(|e| relevant[e.0] && e.0 != i) {
                    mine.made.extend(&all[to].made);
                    // what a value that is a function receives is not known
                    mine.any |= all[to].any || (self.is_value(i) && all[to].received);
                }
                changed |= before != (mine.made.len(), mine.any);
                all[i] = mine;
            }
            if !changed {
                return all;
            }
        }
    }

    fn name(&self, i: usize) -> String {
        match &self.nodes[i] {
            Node::Function(f) | Node::Inner(f) => {
                let name = demangle(&self.p.functions[*f].name);
                let path = self.paths[self.files[i]];
                match name.as_str() {
                    // several have no name
                    "" | "fn" => format!("fn at {}", short(&self.place(*f))),
                    name if self.standard[self.files[i]] => format!("{path}.{name}"),
                    name => name.into(),
                }
            }
            Node::Start(0) => "main".into(),
            Node::Start(f) => format!("top level of {}", short(self.paths[*f])),
            Node::Value(t) => format!("any {}", demangle(&t.inner_ref().inner().name())),
            Node::Dynamic => "a function in an any".into(),
            Node::Extern(e) => self.p.externs[*e].name.clone(),
            Node::Linked => "the libraries of \"link\"".into(),
            Node::Timeout => "timeout".into(),
            Node::Pointer => "a pointer".into(),
        }
    }

    fn place(&self, f: usize) -> String {
        first_span(&self.p.functions[f].body).map_or(String::new(), |s| self.sources.place(s))
    }

    /// The names of these places; at the end, if it is not known what the last one does, "unknown".
    fn names(&self, places: &[usize], capability: u8) -> Vec<String> {
        let mut out: Vec<String> = places.iter().map(|i| self.name(*i)).collect();
        // a function and its `Inner`
        out.dedup();
        if places.last().is_some_and(|i| self.own(*i).0 & capability == 0) {
            out.push("unknown".into());
        }
        out
    }
}

/// `main.fg` of `/a/b/main.fg`: the lines are long enough.
fn short(path: &str) -> String {
    if path.starts_with("fogu:") { path.into() } else { path.rsplit(['/', '\\']).next().unwrap_or(path).into() }
}

/// The folder with the `fogu.json` of a file.
fn root(path: &str) -> Option<PathBuf> {
    let full = std::fs::canonicalize(path).ok()?;
    full.ancestors().skip(1).find(|d| d.join(crate::driver::project::MANIFEST).is_file()).map(Path::to_path_buf)
}

/// A capability of a function or of a package.
struct Use {
    capability: usize,
    /// If not, it is only possible.
    certain: bool,
    /// How it gets there.
    chain: Vec<String>,
}

/// A function of the program.
pub struct Function {
    name: String,
    /// `file:line` of the first thing that it does.
    place: String,
    uses: Vec<Use>,
    /// If it gives one.
    errors: Option<Vec<String>>,
}

/// The program, or a package.
pub struct Package {
    name: String,
    uses: Vec<Use>,
    /// It calls functions that come from outside it.
    receives: bool,
    /// Those that nothing calls, with parameters without types: the compiler did not look inside.
    unseen: BTreeSet<String>,
}

/// What `fogu check --effects` shows.
pub struct Report {
    functions: Vec<Function>,
    /// The first one is the program.
    packages: Vec<Package>,
}

/// `written`: the functions of all the files.
pub fn report(p: &TProgram, modules: &[String], written: &[(String, Span)], sources: &Sources, open: bool) -> Report {
    let mut g = Graph::new(p, modules, sources, open);
    // for each file, its project or package; nothing for the standard modules
    let first = g.paths.first().and_then(|p| root(p));
    let mut packages: Vec<(Option<PathBuf>, String)> = vec![(first, "this program".into())];
    let mut owners = Vec::new();
    for file in 0..g.paths.len() {
        if g.standard[file] {
            owners.push(None);
            continue;
        }
        let root = root(g.paths[file]);
        let known = packages.iter().position(|p| p.0 == root);
        let project = root.as_deref().filter(|_| known.is_none() || file == 0).map(crate::driver::project::read);
        // if it cannot be read, nobody knows
        if project.as_ref().is_some_and(|p| !matches!(p, Ok(Some(p)) if p.link.is_empty())) {
            g.link(file);
        }
        owners.push(Some(known.unwrap_or_else(|| {
            let name = match project {
                Some(Ok(Some(project))) => project.name,
                _ => root.as_ref().map_or("without fogu.json".into(), |r| r.display().to_string()),
            };
            packages.push((root, name));
            packages.len() - 1
        })));
    }

    g.values();
    let mut back = vec![Vec::new(); g.nodes.len()];
    for (from, edges) in g.edges.iter().enumerate() {
        edges.iter().for_each(|&(to, certain)| back[to].push((from, certain)));
    }
    let search = |certain| (0..NAMES.len()).map(|c| g.towards(&back, 1 << c, certain)).collect::<Vec<_>>();
    let (sure, may) = (search(true), search(false));
    let errors = g.spread();

    let start = p.functions.len();
    let mut functions = Vec::new();
    let mut shown = HashSet::new();
    for i in (0..start).chain([start]).filter(|&i| owners[g.files[i]] == Some(0)) {
        let mut uses = Vec::new();
        for c in 0..NAMES.len() {
            let certain = sure[c][i].is_some();
            let next = if certain { &sure[c] } else { &may[c] };
            let mut places = vec![i];
            let mut at = i;
            while let Some(to) = next[at].filter(|to| *to != at) {
                at = to;
                places.push(at);
            }
            if next[i].is_some() {
                uses.push(Use { capability: c, certain, chain: g.names(&places, 1 << c) });
            }
        }
        let f = p.functions.get(i);
        let types = |f: &TFunction| f.params.iter().map(|t| demangle(&t.name())).collect::<Vec<_>>().join(", ");
        let name = f.map_or("main".into(), |f| format!("{}({})", g.name(i), types(f)));
        let errors = f.filter(|f| fails(f.ret)).map(|_| errors_of(&g, &errors[i]));
        // a function is checked for each use, and may be there twice
        let one = Function { name, place: if i < start { g.place(i) } else { String::new() }, uses, errors };
        if shown.insert(one.text()) {
            functions.push(one);
        }
    }

    let seen: HashSet<&str> = p.functions.iter().map(|f| &f.name[..]).collect();
    let packages = packages.into_iter().enumerate().map(|(k, (_, name))| {
        let ours = |file: usize| owners.get(file) == Some(&Some(k));
        // what comes from outside a package is of who calls it
        let inside = |i: usize| k == 0 || ours(g.files[i]) || g.standard.get(g.files[i]) == Some(&true);
        let (uses, receives) = reach(&g, (0..start + g.paths.len()).filter(|i| ours(g.files[*i])).collect(), inside);
        let unseen = written.iter().filter(|(n, s)| ours(sources.file(*s)) && !seen.contains(&n[..])).map(|(n, _)| demangle(n)).collect();
        Package { name, uses, receives, unseen }
    });
    let packages = packages.collect();
    Report { functions, packages }
}

/// What is reached from these places, with the shortest chain of each capability. A value that is a function is
/// only one of those that `inside` accepts; also says whether it could be another.
fn reach(g: &Graph, first: Vec<usize>, inside: impl Fn(usize) -> bool) -> (Vec<Use>, bool) {
    let mut found: BTreeMap<usize, Use> = BTreeMap::new();
    let mut receives = false;
    for certain in [true, false] {
        // place -> the one before it
        let mut before = vec![None; g.nodes.len()];
        let mut queue: VecDeque<usize> = first.iter().copied().collect();
        first.iter().for_each(|i| before[*i] = Some(*i));
        while let Some(i) = queue.pop_front() {
            let (sure, may) = g.own(i);
            // a function that a library receives has a line of its own
            let uses = if certain || g.is_value(i) { sure } else { sure | may };
            receives |= g.is_value(i) && g.open;
            for c in (0..NAMES.len()).filter(|c| uses & (1 << c) != 0) {
                found.entry(c).or_insert_with(|| {
                    let mut places = vec![i];
                    while let Some(b) = before[places[0]].filter(|b| *b != places[0]) {
                        places.insert(0, b);
                    }
                    Use { capability: c, certain, chain: g.names(&places, 1 << c) }
                });
            }
            for &(to, sure) in &g.edges[i] {
                if g.is_value(i) && !inside(to) {
                    receives = true;
                } else if (sure || !certain) && before[to].is_none() {
                    before[to] = Some(i);
                    queue.push_back(to);
                }
            }
        }
    }
    (found.into_values().collect(), receives)
}

fn errors_of(g: &Graph, e: &Errors) -> Vec<String> {
    let mut all: BTreeSet<String> = BTreeSet::new();
    for i in &e.made {
        let m = &g.made[*i];
        let code = m.code.as_ref().map_or(String::new(), |c| format!(" [{c}]"));
        all.insert(format!("{:?}{code} at {}", demangle(&m.text), short(&g.sources.place(m.span))));
    }
    if e.any {
        all.insert("any error of the program".into());
    } else if e.received {
        all.insert("those that its parameters bring".into());
    }
    all.into_iter().collect()
}

fn uses_text(uses: &[Use]) -> String {
    if uses.is_empty() {
        return "    nothing\n".into();
    }
    uses.iter().map(|u| format!("    {:<13}{}\n", format!("{}{}", NAMES[u.capability], if u.certain { "" } else { "?" }), u.chain.join(" > "))).collect()
}

fn list(all: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", all.into_iter().collect::<Vec<_>>().join(","))
}

fn uses_json(uses: &[Use]) -> String {
    list(uses.iter().map(|u| {
        let chain = list(u.chain.iter().map(|n| quoted(n)));
        format!("{{\"capability\":\"{}\",\"certain\":{},\"chain\":{chain}}}", NAMES[u.capability], u.certain)
    }))
}

impl Function {
    fn text(&self) -> String {
        let place = if self.place.is_empty() || self.name.starts_with("fn at ") { String::new() } else { format!("  {}", short(&self.place)) };
        let mut out = format!("{}{place}\n{}", self.name, uses_text(&self.uses));
        for (i, e) in self.errors.iter().flatten().enumerate() {
            out.push_str(&format!("    {:<13}{e}\n", if i == 0 { "errors" } else { "" }));
        }
        out
    }
}

impl Report {
    pub fn text(&self) -> String {
        let mut out: String = self.functions.iter().map(Function::text).collect();
        for (i, p) in self.packages.iter().enumerate() {
            let title = if i == 0 { "== all of this program".to_string() } else { format!("== package {}", p.name) };
            out.push_str(&format!("\n{title}\n{}", uses_text(&p.uses)));
            if p.receives {
                out.push_str("    and all that the functions that it receives use\n");
            }
            if !p.unseen.is_empty() {
                let names: Vec<&str> = p.unseen.iter().map(String::as_str).collect();
                out.push_str(&format!("    not looked at (nothing calls them, and they have parameters without types): {}\n", names.join(", ")));
            }
        }
        out
    }

    /// One line.
    pub fn json(&self) -> String {
        let functions = list(self.functions.iter().map(|f| {
            let errors = f.errors.as_ref().map_or("null".into(), |e| list(e.iter().map(|e| quoted(e))));
            format!("{{\"name\":{},\"place\":{},\"uses\":{},\"errors\":{errors}}}", quoted(&f.name), quoted(&f.place), uses_json(&f.uses))
        }));
        let packages = list(self.packages.iter().map(|p| {
            let unseen = list(p.unseen.iter().map(|n| quoted(n)));
            format!("{{\"name\":{},\"uses\":{},\"receives\":{},\"unseen\":{unseen}}}", quoted(&p.name), uses_json(&p.uses), p.receives)
        }));
        format!("{{\"functions\":{functions},\"packages\":{packages}}}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each native function that a module declares has a line that somebody wrote: a new one is not forgotten.
    #[test]
    fn every_native_function_has_a_line() {
        for m in stdlib::MODULES {
            for line in m.source.lines().filter(|l| l.starts_with("extern ")) {
                let name = line.split("fn ").nth(1).and_then(|r| r.split('(').next()).unwrap_or_default();
                assert!(native(name).is_some(), "{}: {name} is not in NATIVE of frontend/effects.rs", m.name);
            }
        }
    }
}
