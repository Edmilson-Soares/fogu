//! The standard modules, `fogu:*`. Each one is a Fogu file in `std/`, inside the compiler; what it needs
//! from the system is in `crates/fogu-std`, and is only linked into the programs that use it.

pub struct Module {
    /// As in the `import`.
    pub name: &'static str,
    pub source: &'static str,
    /// The native functions start with one of these; no other name with `fogu_` can be declared.
    pub prefix: &'static str,
}

pub const MODULES: &[Module] = &[
    Module { name: "fogu:math", source: include_str!("../../std/math.fg"), prefix: "fogu_math_" },
    Module { name: "fogu:crypto", source: include_str!("../../std/crypto.fg"), prefix: "fogu_crypto_" },
    Module { name: "fogu:io", source: include_str!("../../std/io.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:fs", source: include_str!("../../std/fs.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:grpc", source: include_str!("../../std/grpc.fg"), prefix: "fogu_grpc_" },
    Module { name: "fogu:path", source: include_str!("../../std/path.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:process", source: include_str!("../../std/process.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:process/io", source: include_str!("../../std/process/io.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:process/stdin", source: include_str!("../../std/process/stdin.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:process/stdout", source: include_str!("../../std/process/stdout.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:process/stderr", source: include_str!("../../std/process/stderr.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:system", source: include_str!("../../std/system.fg"), prefix: "fogu_io_" },
    Module { name: "fogu:cli", source: include_str!("../../std/cli.fg"), prefix: "fogu_cli_" },
    Module { name: "fogu:regex", source: include_str!("../../std/regex.fg"), prefix: "fogu_regex_" },
    Module { name: "fogu:crypto/job", source: include_str!("../../std/crypto/job.fg"), prefix: "fogu_crypto_" },
    Module { name: "fogu:password", source: include_str!("../../std/password.fg"), prefix: "fogu_crypto_" },
    Module { name: "fogu:protobuf", source: include_str!("../../std/protobuf.fg"), prefix: "fogu_pb_" },
    Module { name: "fogu:json", source: include_str!("../../std/json.fg"), prefix: "fogu_json_" },
    Module { name: "fogu:json/tree", source: include_str!("../../std/json/tree.fg"), prefix: "fogu_json_" },
    Module { name: "fogu:json5", source: include_str!("../../std/json5.fg"), prefix: "fogu_json5_" },
    Module { name: "fogu:yaml", source: include_str!("../../std/yaml.fg"), prefix: "fogu_yaml_" },
    Module { name: "fogu:excel", source: include_str!("../../std/excel.fg"), prefix: "fogu_excel_" },
    Module { name: "fogu:image", source: include_str!("../../std/image.fg"), prefix: "fogu_image_" },
    Module { name: "fogu:plot", source: include_str!("../../std/plot.fg"), prefix: "fogu_plot_" },
    Module { name: "fogu:types", source: include_str!("../../std/types.fg"), prefix: "fogu_types_" },
    Module { name: "fogu:socketio", source: include_str!("../../std/socketio.fg"), prefix: "fogu_socketio_" },
    Module { name: "fogu:webview", source: include_str!("../../std/webview.fg"), prefix: "fogu_webview_" },
    Module { name: "fogu:webrtc", source: include_str!("../../std/webrtc.fg"), prefix: "fogu_webrtc_" },
    Module { name: "fogu:zip", source: include_str!("../../std/zip.fg"), prefix: "fogu_zip_" },
    Module { name: "fogu:cron", source: include_str!("../../std/cron.fg"), prefix: "fogu_cron_" },
    Module { name: "fogu:security", source: include_str!("../../std/security.fg"), prefix: "fogu_security_" },
    Module { name: "fogu:shell", source: include_str!("../../std/shell.fg"), prefix: "fogu_shell_" },
    Module { name: "fogu:ssh", source: include_str!("../../std/ssh.fg"), prefix: "fogu_ssh_" },
    Module { name: EMBEDDED, source: include_str!("../../std/embedded.fg"), prefix: "fogu_embedded_" },
    Module { name: "fogu:html", source: include_str!("../../std/html.fg"), prefix: "fogu_html_" },
    Module { name: "fogu:markdown", source: include_str!("../../std/markdown.fg"), prefix: "fogu_markdown_" },
    Module { name: "fogu:xml", source: include_str!("../../std/xml.fg"), prefix: "fogu_xml_" },
    Module { name: "fogu:jwt", source: include_str!("../../std/jwt.fg"), prefix: "fogu_crypto_" },
    Module { name: "fogu:log", source: include_str!("../../std/log.fg"), prefix: "fogu_log_" },
    Module { name: "fogu:csv", source: include_str!("../../std/csv.fg"), prefix: "fogu_csv_" },
    Module { name: "fogu:http", source: include_str!("../../std/http.fg"), prefix: "fogu_http_" },
    Module { name: "fogu:net", source: include_str!("../../std/net.fg"), prefix: "fogu_net_" },
    Module { name: "fogu:net/tcp", source: include_str!("../../std/net/tcp.fg"), prefix: "fogu_net_" },
    Module { name: "fogu:net/udp", source: include_str!("../../std/net/udp.fg"), prefix: "fogu_net_" },
    Module { name: "fogu:tls", source: include_str!("../../std/tls.fg"), prefix: "fogu_tls_" },
    Module { name: "fogu:events", source: include_str!("../../std/events.fg"), prefix: "fogu_events_" },
    Module { name: "fogu:signal", source: include_str!("../../std/signal.fg"), prefix: "fogu_signal_" },
    Module { name: "fogu:sync", source: include_str!("../../std/sync.fg"), prefix: "fogu_sync_" },
    Module { name: "fogu:std", source: include_str!("../../std/std.fg"), prefix: "fogu_std_" },
    Module { name: "fogu:time", source: include_str!("../../std/time.fg"), prefix: "fogu_time_" },
    Module { name: "fogu:toml", source: include_str!("../../std/toml.fg"), prefix: "fogu_toml_" },
    Module { name: "fogu:websocket", source: include_str!("../../std/websocket.fg"), prefix: "fogu_ws_" },
    Module { name: PRELUDE, source: include_str!("../../std/prelude.fg"), prefix: "fogu_text_" },
    Module { name: TEST, source: include_str!("../../std/test.fg"), prefix: "fogu_test_" },
];

/// `modules` reads the files that its calls name.
pub const EMBEDDED: &str = "fogu:embedded";

/// The methods of text and lists that are written in Fogu: the checker looks there for `text_upper`.
pub const PRELUDE: &str = "fogu:prelude";

/// Their names: only the programs with one of them load the module.
pub const METHODS: &[&str] = &[
    "upper", "lower", "trim", "trim_start", "trim_end", "split", "lines", "chars", "contains", "starts_with", "ends_with",
    "index_of", "last_index_of", "replace", "repeat", "slice", "pad_start", "pad_end", "join", "first", "last",
    "map", "filter", "find", "find_index", "any", "all", "each", "reduce", "sort", "reverse", "concat",
    "text", "hex", "base64", "to_list", "append", "fill", "clear",
    "read_u8", "read_i8", "read_u16", "read_i16", "read_u32", "read_i32", "read_i64", "read_f32", "read_f64",
    "write_u8", "write_i8", "write_u16", "write_i16", "write_u32", "write_i32", "write_i64", "write_f32", "write_f64",
];

/// The methods with two words are written in either way: `startsWith` is `starts_with`.
pub fn method(name: &str) -> &str {
    let same = |m: &&&str| {
        let mut upper = false;
        let camel = m.chars().filter_map(|c| {
            let c = if std::mem::take(&mut upper) { c.to_ascii_uppercase() } else { c };
            upper = c == '_';
            (!upper).then_some(c)
        });
        m.contains('_') && camel.eq(name.chars())
    };
    METHODS.iter().find(same).copied().unwrap_or(name)
}

/// The last parameter of its functions is the place of the call, which `modules` adds.
pub const TEST: &str = "fogu:test";

pub fn find(name: &str) -> Option<&'static Module> {
    MODULES.iter().find(|m| m.name == name)
}
