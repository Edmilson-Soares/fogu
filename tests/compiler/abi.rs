//! The calls to the runtime, against the runtime: the compiler writes the types of each `fogu_*` that it calls, and
//! `crates/fogu-std` those of each one that it has. Nothing else compares them, and a difference may work on one
//! processor and write in the wrong place on another, as on 32-bit ARM, where 64 bits take two registers.

use super::*;
use fogu::driver::{check_once, check_owned, with_llvm_for};
use fogu::ir::{Func, Inst, Module, Value};
use fogu::types::Ty;
use inkwell::types::AnyType;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The types that a function takes, and the one that it gives, as LLVM calls them: `i64 (ptr, i64)`.
fn signature(ret: &str, params: &[String]) -> String {
    format!("{ret} ({})", params.join(", "))
}

/// Is it right to call as `declared` what the runtime has as `has`?
fn agree(declared: &str, has: &str, word: u32) -> bool {
    // with 64 bits a handle may be given as the pointer that it is: it goes in the same register
    let register = |s: &str| if word == 64 { s.replace("ptr", "i64") } else { s.to_string() };
    let (declared, has) = (register(declared), register(has));
    // what it gives, in registers, may be left there: `fogu_list_at` is also what ends the program
    declared == has || declared.strip_prefix("void").is_some_and(|params| has.split_once(' ').is_some_and(|(_, h)| h == params.trim_start()))
}

/// Splits at the commas that are not inside parentheses.
fn split(list: &str) -> Vec<&str> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0, 0);
    for (i, c) in list.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts.into_iter().map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// `(...)` at the start of a text, and what comes after it.
fn parentheses(text: &str) -> (&str, &str) {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return (&text[1..i], &text[i + 1..]);
        }
    }
    panic!("no end: {text}");
}

/// A function of the runtime: the types of Rust, with their aliases replaced.
#[derive(Debug, Clone, PartialEq)]
struct Native {
    params: Vec<String>,
    ret: String,
}

/// The aliases of the runtime that are in the signatures of its functions.
fn plain(t: &str) -> &str {
    match t {
        "Str" | "text::Str" => "*const c_char",
        "Any" => "i64",
        "Free" => "extern \"C\" fn(i64)",
        "Copy" => "extern \"C\" fn(i64) -> i64",
        t => t,
    }
}

/// A type of Rust in the calling rules of C. A type that is not here has to be added, and thought about: the numbers of
/// less than 32 bits need `signext` or `zeroext` in the declaration, and no parameter of the runtime is one.
fn in_llvm(t: &str, word: u32, is_param: bool) -> String {
    match t {
        "" => "void".into(),
        "i64" | "u64" => "i64".into(),
        "i32" | "u32" => "i32".into(),
        "usize" | "isize" => format!("i{word}"),
        "f64" => "double".into(),
        "bool" if !is_param => "i1".into(),
        t if t.starts_with("*const ") || t.starts_with("*mut ") || t.starts_with("extern \"C\" fn(") => "ptr".into(),
        t => panic!("the runtime has a function with the type `{t}` (parameter: {is_param}): which one is it for LLVM?"),
    }
}

impl Native {
    fn in_llvm(&self, word: u32) -> String {
        let params: Vec<String> = self.params.iter().map(|t| in_llvm(t, word, true)).collect();
        signature(&in_llvm(&self.ret, word, false), &params)
    }
}

fn files(folder: &Path, extension: &str, found: &mut Vec<PathBuf>) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display())).map(|f| f.unwrap().path()).collect();
    all.sort();
    for path in all {
        if path.is_dir() {
            files(&path, extension, found);
        } else if path.extension().is_some_and(|e| e == extension) {
            found.push(path);
        }
    }
}

/// Every `extern "C" fn fogu_*` of the runtime, from its source.
fn runtime() -> HashMap<String, Native> {
    let mut sources = Vec::new();
    files(&root().join("crates/fogu-std/src"), "rs", &mut sources);
    let mut all: HashMap<String, Native> = HashMap::new();
    let mut add = |name: &str, f: Native| {
        // one for each system, as in `#[cfg(windows)]`
        let other = all.insert(name.to_string(), f.clone());
        assert!(other.is_none_or(|o| o == f), "`{name}` is in the runtime with two signatures");
    };
    for path in sources {
        let text = std::fs::read_to_string(&path).unwrap();
        let text: String = text.lines().map(|l| l.split("//").next().unwrap()).collect::<Vec<_>>().join("\n");
        for (at, start) in text.match_indices("extern \"C\" fn fogu_") {
            let rest = &text[at + start.len() - "fogu_".len()..];
            let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let (params, rest) = parentheses(&rest[name.len()..]);
            let params = split(params).iter().map(|p| plain(p.split_once(':').unwrap().1.trim()).to_string()).collect();
            let ret = rest[..rest.find('{').unwrap()].trim().trim_start_matches("->").trim();
            add(&name, Native { params, ret: plain(ret).to_string() });
        }
        // `from_c!` and `exact!` make functions of `float`: `fogu_math_pow pow(x, y);` and `fogu_math_floor floor;`
        if path.ends_with("base/math.rs") {
            for line in text.lines().flat_map(|l| l.split(';')).map(|l| l.trim().trim_start_matches("exact! {").trim()) {
                let Some((name, of)) = line.split_once(' ').filter(|(name, _)| name.starts_with("fogu_math_")) else { continue };
                let count = of.split_once('(').map_or(1, |(_, params)| params.split(',').count());
                add(name, Native { params: vec!["f64".into(); count], ret: "f64".into() });
            }
        }
    }
    all
}

/// The functions of the program whose address goes to a number of the runtime, which makes a function of it again:
/// `Function` and `Object` in `any.rs`, `see` in `any/cycles.rs` and `free` in `handle.rs`.
const ADDRESSES: &[(&str, usize, &str)] = &[
    ("fogu_any_function", 2, "extern \"C\" fn(i64, i64) -> i64"),
    ("fogu_any_function", 3, "extern \"C\" fn(i64)"),
    ("fogu_any_function", 4, "extern \"C\" fn(i64)"),
    ("fogu_any_struct", 4, "extern \"C\" fn(i64, i64, i64) -> i64"),
    ("fogu_any_struct", 5, "extern \"C\" fn(i64, i64, i64) -> i64"),
    ("fogu_any_struct", 6, "extern \"C\" fn(i64)"),
    ("fogu_any_struct", 7, "extern \"C\" fn(i64)"),
    ("fogu_any_channel", 2, "extern \"C\" fn(i64)"),
    ("fogu_any_channel", 3, "extern \"C\" fn(i64, i64, i64) -> i64"),
    ("fogu_any_seen_closure", 1, "extern \"C\" fn(i64)"),
    ("fogu_any_lost", 1, "extern \"C\" fn(i64)"),
    ("fogu_task_new", 0, "extern \"C\" fn(i64)"),
];

/// A function of the program that the runtime calls as `wanted`.
fn can_be_called(f: &Func, wanted: &str) -> bool {
    let (params, ret) = parentheses(wanted.strip_prefix("extern \"C\" fn").unwrap());
    let int = |t: &Ty, wanted: &str| *t == Ty::I64 && wanted == "i64";
    let params = split(params);
    // with an error it gives two values; and nobody looks at what is given to one that wants nothing
    let gives = ret.is_empty() || int(&f.ret, ret.trim_start_matches(" -> "));
    !f.fallible && gives && f.params.len() == params.len() && f.params.iter().zip(params).all(|(t, w)| int(t, w))
}

/// The addresses of functions of the program that this module gives to the runtime.
fn addresses(m: &Module, runtime: &HashMap<String, Native>, wrong: &mut BTreeSet<String>) -> usize {
    let mut count = 0;
    for f in &m.funcs {
        let insts = || f.blocks.iter().flat_map(|b| &b.insts);
        let mut target: HashMap<usize, &str> = HashMap::new();
        for i in insts() {
            if let Inst::Call { dst: Some(d), name, .. } = i {
                if let Some(name) = name.strip_prefix("__fogu_fnaddr.") {
                    target.insert(*d, name);
                }
            }
        }
        for i in insts() {
            let Inst::Call { name, args, .. } = i else { continue };
            for (k, a) in args.iter().enumerate() {
                let Value::Temp(t) = a else { continue };
                let Some(function) = target.get(t) else { continue };
                let known = ADDRESSES.iter().find(|(f, at, _)| f == name && *at == k).map(|a| a.2);
                let typed = runtime.get(name).map(|f| f.params[k].as_str()).filter(|t| t.starts_with("extern"));
                let function = m.funcs.iter().find(|f| f.name == *function).unwrap();
                match known.or(typed) {
                    None => drop(wrong.insert(format!("{name} takes the address of a function in argument {k}: add it to ADDRESSES"))),
                    Some(wanted) if !can_be_called(function, wanted) => {
                        wrong.insert(format!("{name} calls argument {k} as `{wanted}`, but `{}` is ({:?}) -> {}", function.name, function.params, function.ret));
                    }
                    Some(_) => count += 1,
                }
            }
        }
    }
    count
}

/// What the programs of `tests` do not reach.
const MORE: &str = r#"
fn half(n: int): (int, error) {
    if n % 2 == 1 {
        return 0, error("odd")
    }
    return n / 2, nil
}

fn send(c: chan<int>) {
    c = chan<int>(1)
    c <- 1
    print(<-c)
}

fn main() {
    const f: any = half
    const n, e = f(3)
    print(n, e, f(4)?)
    const v: any = [1, 2]
    const array: [int; 2] = v
    const letter: any = 'a'
    const c: char = letter
    const x: any = 2.5
    print(array, c, float(x), u64(x + 0.5), u64(2.5))
    const b: any = "ab"
    print(bytes(b))
    for item in v {
        print(item)
    }
    fg send(chan<int>(0))
}
"#;

/// Functions of `symbols!` that neither the compiler nor a module calls.
const NOT_CALLED: [&str; 4] = ["fogu_any_items", "fogu_bytes_len", "fogu_flush", "fogu_list_len"];

/// Programs that together reach the calls that the compiler makes.
fn programs() -> Vec<PathBuf> {
    let mut all = Vec::new();
    for folder in ["tests/m1", "tests/m2", "tests/m3", "tests/m4", "tests/m5", "tests/any", "tests/std", "examples"] {
        files(&root().join(folder), "fg", &mut all);
    }
    all.retain(|p| !p.file_name().unwrap().to_string_lossy().starts_with("cerr_"));
    all
}

#[test]
fn the_calls_to_the_runtime_have_its_types() {
    let runtime = runtime();
    let known: BTreeSet<&str> = fogu::frontend::runtime::symbols().into_iter().map(|(name, _)| name).collect();
    for name in &known {
        assert!(runtime.contains_key(*name), "`{name}` is in symbols! but the source of the runtime does not have it");
    }
    // what the modules declare, also what no program here calls
    let mut wrong = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let extern_type = |t: &str, word: u32| match t {
        "int" | "u64" => "i64".to_string(),
        "float" => "double".into(),
        "str" | "*u8" => "ptr".into(),
        "usize" => format!("i{word}"),
        "bool" => "i1".into(),
        "" => "void".into(),
        t => panic!("a module has an `extern fn` with the type `{t}`: which one is it for LLVM?"),
    };
    for module in fogu::frontend::stdlib::MODULES {
        for line in module.source.lines().map(|l| l.split("//").next().unwrap().trim()) {
            let Some(rest) = line.strip_prefix("extern fn ").or(line.strip_prefix("extern blocking fn ")) else { continue };
            let name: String = rest.chars().take_while(|c| *c != '(').collect();
            // the compiler makes this one
            if !name.starts_with("fogu_") || name == "fogu_embedded_archive" {
                continue;
            }
            let (params, ret) = parentheses(&rest[name.len()..]);
            let ret = ret.trim().trim_start_matches(':').trim();
            for word in [64, 32] {
                let params: Vec<String> = split(params).iter().map(|p| extern_type(p.split_once(':').unwrap().1.trim(), word)).collect();
                let (declared, has) = (signature(&extern_type(ret, word), &params), runtime.get(&name).map(|f| f.in_llvm(word)));
                if has.as_ref() != Some(&declared) {
                    wrong.insert(format!("{}, {word} bits: `{name}` is declared as {declared}, and the runtime has {has:?}", module.name));
                }
            }
            seen.insert(name);
        }
    }
    // what the compiler declares in LLVM, in each program and for both sizes of a pointer
    let targets = ["x86_64-unknown-linux-musl", "armv7-unknown-linux-musleabihf"];
    let dir = Scratch::new("abi");
    let mut programs = programs();
    programs.push(dir.write("more.fg", MORE));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let (mut found, mut wrong, mut count, mut compiled) = (BTreeMap::new(), BTreeSet::new(), 0, 0);
        while let Some(path) = programs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let source = std::fs::read_to_string(path).unwrap();
            let start = fogu::frontend::modules::Start::Main;
            // a module of another program, or an error of the compiler
            let Ok((mut m, _)) = fogu::frontend::compile_file(&source, &path.display().to_string(), start) else { continue };
            compiled += 1;
            let passes = Passes::default();
            fogu::driver::run_passes(&mut m, &passes).unwrap();
            // the same programs say whether the check of ownership refuses one that is right
            check_owned(&m, "the passes").unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            check_once(&mut m, &passes, 2).unwrap();
            check_owned(&m, "once").unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            count += addresses(&m, &runtime, &mut wrong);
            for (triple, word) in targets.iter().zip([64, 32]) {
                with_llvm_for(&m, 0, Some(triple), |m, _| {
                    for f in m.get_functions().filter(|f| f.count_basic_blocks() == 0) {
                        let name = f.get_name().to_string_lossy().into_owned();
                        if name.starts_with("fogu_") {
                            found.entry((name, word)).or_insert_with(BTreeSet::new).insert(f.get_type().print_to_string().to_string());
                        }
                    }
                    Ok(())
                })
                .unwrap_or_else(|e| panic!("{} for {triple}: {e}", path.display()));
            }
        }
        (found, wrong, count, compiled)
    };
    let parts: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..3).map(|_| std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work).unwrap()).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let (mut given, mut compiled) = (0, 0);
    for (found, more, count, programs) in parts {
        wrong.extend(more);
        given += count;
        compiled += programs;
        for ((name, word), declared) in found {
            if !known.contains(name.as_str()) {
                wrong.insert(format!("`{name}` is not in symbols! of src/frontend/runtime.rs"));
            }
            let has = runtime.get(&name).map(|f| f.in_llvm(word));
            for declared in declared {
                if !has.as_ref().is_some_and(|has| agree(&declared, has, word)) {
                    wrong.insert(format!("{word} bits: `{name}` is called as {declared}, and the runtime has {has:?}"));
                }
            }
            seen.insert(name);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.into_iter().collect::<Vec<_>>().join("\n"));
    assert!(compiled > 300 && given > 500, "{compiled} programs, {given} addresses");
    let unseen: Vec<&str> = known.into_iter().filter(|n| !seen.contains(*n)).collect();
    assert_eq!(unseen, NOT_CALLED, "no program here calls the first ones, so nothing compared their types");
}

/// The comparison finds a number, a type, a result and an order that are not the same.
#[test]
fn a_difference_of_types_is_seen() {
    let f = |params: &[&str], ret: &str| Native { params: params.iter().map(|p| p.to_string()).collect(), ret: ret.into() };
    let same = |has: &Native, declared: &str, word| agree(declared, &has.in_llvm(word), word);
    let at = f(&["*const c_char", "i64"], "i64");
    assert!(same(&at, "i64 (ptr, i64)", 64) && same(&at, "i64 (ptr, i64)", 32));
    // a handle as a pointer is only right where both have 64 bits
    assert!(same(&at, "ptr (ptr, ptr)", 64) && !same(&at, "ptr (ptr, ptr)", 32));
    for other in ["i64 (ptr)", "i64 (ptr, i64, i64)", "i64 (ptr, i32)", "i32 (ptr, i64)", "void (ptr)", "i64 (ptr, double)", "i1 (ptr, i64)"] {
        assert!(!same(&at, other, 64) && !same(&at, other, 32), "{other}");
    }
    assert!(!same(&at, "i64 (i64, ptr)", 32));
    // a result may be ignored, and not made up
    assert!(same(&at, "void (ptr, i64)", 32) && !same(&f(&["i64"], ""), "i64 (i64)", 64));
    // the address of a function
    assert!(!same(&f(&["extern \"C\" fn(i64)", "i64"], ""), "void (i64, i64)", 32));
    // `usize` against `int`
    assert!(same(&f(&["usize"], ""), "void (i64)", 64) && !same(&f(&["usize"], ""), "void (i64)", 32));
}
