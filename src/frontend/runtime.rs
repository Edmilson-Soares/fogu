//! Boundary with `crates/fogu-std`, the runtime and the native side of `fogu:*`: its addresses, for the JIT.

use fogu_std as _; // linked for its functions

macro_rules! symbols {
    ($($name:ident),* $(,)?) => {
        extern "C" { $(fn $name();)* }
        /// Name and address of each runtime function (the real signatures are in the IR).
        pub fn symbols() -> Vec<(&'static str, usize)> {
            vec![$((stringify!($name), $name as *const () as usize)),*]
        }
    };
}

symbols!(
    fogu_flush, fogu_panic, fogu_print_int, fogu_print_float, fogu_print_bool, fogu_print_str,
    fogu_print_space, fogu_print_newline, fogu_str_concat, fogu_str_append, fogu_str_cmp, fogu_str_len,
    fogu_int_to_str, fogu_float_to_str, fogu_bool_to_str, fogu_str_to_int, fogu_str_to_float, fogu_str_to_float32, fogu_stack_watch,
    fogu_float_to_int, fogu_ipow, fogu_fpow, fogu_fmod, fogu_print_uint, fogu_print_char, fogu_char_to_str, fogu_print_duration, fogu_duration_to_str,
    fogu_int_to_char, fogu_uint_to_str, fogu_str_to_uint, fogu_float_to_uint, fogu_upow,
    fogu_str_copy, fogu_str_none, fogu_str_drop, fogu_mem_report,
    fogu_opt_copy, fogu_str_maybe_copy, fogu_spawn, fogu_spawn_free, fogu_spawn_worker, fogu_count, fogu_tasks_end, fogu_chan_new, fogu_chan_retain, fogu_chan_release, fogu_chan_drain,
    fogu_chan_free, fogu_chan_send, fogu_chan_receive, fogu_chan_close, fogu_chan_len, fogu_select_new,
    fogu_select_receive, fogu_select_send, fogu_select_timeout, fogu_select_wait, fogu_select_received, fogu_select_free,
    fogu_select_task, fogu_task_new, fogu_task_place, fogu_task_forget, fogu_main_leaves, fogu_callback_ready, fogu_callback_enter, fogu_c_apart, fogu_task_end, fogu_task_wait, fogu_task_free, fogu_task_abandon, fogu_task_discard,
    fogu_chan_send_s, fogu_chan_receive_s, fogu_chan_drain_s, fogu_select_send_s, fogu_select_received_s, fogu_err_set, fogu_err_take, fogu_error_message, fogu_error_new, fogu_error_code, fogu_error_copy, fogu_error_text, fogu_print_error, fogu_print_to_text, fogu_print_text, fogu_die_error, fogu_die_at,
    fogu_cell_new, fogu_cell_drop, fogu_str_from_ptr,
    fogu_struct_new, fogu_struct_drop, fogu_drop_deep, fogu_copy_deep, fogu_copy_later,
    fogu_list_new, fogu_list_grow, fogu_list_at, fogu_text_sort, fogu_list_pop, fogu_list_len, fogu_list_free,
    fogu_map_new, fogu_map_find, fogu_map_at, fogu_map_put, fogu_map_remove, fogu_map_len,
    fogu_map_key_addr, fogu_map_value_addr, fogu_map_free,
    fogu_bytes_zeros, fogu_bytes_from_text, fogu_bytes_from_list, fogu_bytes_copy, fogu_bytes_free, fogu_bytes_len, fogu_bytes_get,
    fogu_bytes_set, fogu_bytes_push, fogu_bytes_append, fogu_bytes_clear, fogu_bytes_fill, fogu_bytes_equal, fogu_bytes_slice,
    fogu_bytes_find, fogu_bytes_starts, fogu_bytes_ends, fogu_print_bytes, fogu_bytes_decode, fogu_bytes_problem, fogu_bytes_text,
    fogu_bytes_read, fogu_bytes_write, fogu_bytes_read_float, fogu_bytes_write_float,
    // any
    fogu_any_binary, fogu_any_bool, fogu_any_bytes, fogu_any_call, fogu_any_compare, fogu_any_convert_bytes,
    fogu_any_convert_float, fogu_any_convert_int, fogu_any_equal, fogu_any_error, fogu_any_field, fogu_any_firsts,
    fogu_any_duration, fogu_any_float, fogu_any_freeze, fogu_any_function, fogu_any_index, fogu_any_int, fogu_any_is_nil,
    fogu_any_items, fogu_any_len, fogu_any_list, fogu_any_map, fogu_any_method,
    fogu_any_negative, fogu_any_pair, fogu_any_print, fogu_any_release, fogu_any_retain, fogu_any_seconds,
    fogu_any_set_field, fogu_any_set_index, fogu_any_split, fogu_any_str, fogu_any_text, fogu_any_to_array,
    fogu_any_to_bool, fogu_any_to_bytes, fogu_any_to_duration, fogu_any_to_char, fogu_any_to_error, fogu_any_to_float, fogu_any_to_float32, fogu_any_list_contains, fogu_any_list_index_of,
    fogu_any_to_function, fogu_any_to_int, fogu_any_to_list, fogu_any_to_map, fogu_any_to_text, fogu_any_truthy,
    fogu_any_typeof, fogu_any_uint, fogu_any_weak,
    fogu_any_struct, fogu_any_channel, fogu_any_copy, fogu_any_borrow, fogu_any_returned, fogu_any_to_channel,
    fogu_any_seen, fogu_any_seen_closure, fogu_any_lost, fogu_any_end, fogu_any_collector, fogu_any_iterable, fogu_any_next, fogu_any_ended, fogu_any_options, fogu_any_is_struct, fogu_any_option, fogu_any_has,
    // fogu:test
    fogu_test_fail, fogu_test_setting, fogu_test_event, fogu_test_owner, fogu_test_quote,
    // fogu:math
    fogu_math_acos, fogu_math_acosh, fogu_math_asin, fogu_math_asinh, fogu_math_atan, fogu_math_atan2,
    fogu_math_atanh, fogu_math_band, fogu_math_bor, fogu_math_bxor, fogu_math_cbrt, fogu_math_ceil,
    fogu_math_clz, fogu_math_cos, fogu_math_cosh, fogu_math_ctz, fogu_math_exp, fogu_math_exp2,
    fogu_math_expm1, fogu_math_fail, fogu_math_floor, fogu_math_hypot, fogu_math_log, fogu_math_log10,
    fogu_math_log1p, fogu_math_log2, fogu_math_popcount, fogu_math_pow, fogu_math_random, fogu_math_random_int,
    fogu_math_round, fogu_math_seed, fogu_math_shl, fogu_math_shr, fogu_math_sin, fogu_math_sinh,
    fogu_math_sqrt, fogu_math_tan, fogu_math_tanh, fogu_math_trunc, fogu_math_ushr,
    // fogu:io
    fogu_io_arch, fogu_io_args, fogu_io_basename, fogu_io_chdir, fogu_io_command, fogu_io_command_argument, fogu_io_command_env, fogu_io_command_cwd, fogu_io_command_input,
    fogu_io_command_timeout, fogu_io_command_start, fogu_io_child_done, fogu_io_child_wait, fogu_io_child_result, fogu_io_output_is_text, fogu_io_stderr_data, fogu_io_child_timed_out, fogu_io_child_pid,
    fogu_io_child_kill, fogu_io_environment, fogu_io_unset_env, fogu_io_exec_path, fogu_io_copy,
    fogu_io_cores, fogu_io_cwd, fogu_io_dirname, fogu_io_env, fogu_io_exit, fogu_io_extname, fogu_io_fsync,
    fogu_io_glob, fogu_io_is_absolute, fogu_io_is_inside, fogu_io_windows_name, fogu_io_item, fogu_io_item_count, fogu_io_kind, fogu_io_list, fogu_io_mkdir, fogu_io_modified,
    fogu_io_move, fogu_io_normalize, fogu_io_os, fogu_io_pid, fogu_io_print, fogu_io_problem, fogu_io_code, fogu_io_read, fogu_io_stdin_take, fogu_io_is_terminal,
    fogu_io_real, fogu_io_remove, fogu_io_remove_all, fogu_io_set_env, fogu_io_size, fogu_io_split_lines, fogu_io_stem,
    fogu_io_stderr, fogu_io_temp_dir, fogu_io_text, fogu_io_write, fogu_io_write_atomic, fogu_io_read_bytes, fogu_io_data,
    // fogu:cli
    fogu_cli_float, fogu_cli_int, fogu_cli_integer, fogu_cli_number, fogu_cli_stop,
    // fogu:crypto, fogu:password
    fogu_crypto_decrypt, fogu_crypto_encrypt, fogu_crypto_equal, fogu_crypto_from_jwk, fogu_crypto_generate,
    fogu_crypto_hash, fogu_crypto_hmac, fogu_crypto_is_public, fogu_crypto_job_done, fogu_crypto_job_take, fogu_crypto_jwk,
    fogu_crypto_key_algorithm, fogu_crypto_open, fogu_crypto_password_generate, fogu_crypto_password_hash,
    fogu_crypto_password_info, fogu_crypto_password_memory, fogu_crypto_password_number, fogu_crypto_password_old, fogu_crypto_password_phrase,
    fogu_crypto_password_verify, fogu_crypto_password_version, fogu_crypto_problem, fogu_crypto_public,
    fogu_crypto_random, fogu_crypto_random_int, fogu_crypto_seal, fogu_crypto_shown, fogu_crypto_sign, fogu_crypto_stop,
    fogu_crypto_uuid_info, fogu_crypto_uuid_named, fogu_crypto_uuid_ordered, fogu_crypto_uuid_part,
    fogu_crypto_uuid_random, fogu_crypto_verify,
    // fogu:json
    fogu_json_fail, fogu_json_integer, fogu_json_next, fogu_json_number, fogu_json_out, fogu_json_out_line,
    fogu_json_out_raw, fogu_json_out_start, fogu_json_out_text, fogu_json_path, fogu_json_problem, fogu_json_start,
    fogu_json_step_index, fogu_json_step_is_index, fogu_json_step_name, fogu_json_stop, fogu_json_token,
    // fogu:json5, fogu:yaml, fogu:xml
    fogu_json_tree_integer, fogu_json_tree_next, fogu_json_tree_number, fogu_json_tree_problem, fogu_json_tree_text,
    fogu_json5_out, fogu_json5_out_key, fogu_json5_out_line, fogu_json5_out_raw, fogu_json5_out_start, fogu_json5_out_text, fogu_json5_read,
    fogu_yaml_out, fogu_yaml_out_line, fogu_yaml_out_raw, fogu_yaml_out_start, fogu_yaml_out_text, fogu_yaml_read,
    fogu_security_base32, fogu_security_from_base32, fogu_security_host, fogu_security_inside, fogu_security_private, fogu_security_range, fogu_security_strength,
    fogu_excel_make, fogu_excel_read, fogu_excel_sheets,
    fogu_image_change, fogu_image_clear, fogu_image_color, fogu_image_create, fogu_image_data, fogu_image_decode, fogu_image_draw, fogu_image_encode, fogu_image_frame, fogu_image_frames, fogu_image_gif, fogu_image_height, fogu_image_info, fogu_image_measure, fogu_image_next, fogu_image_paste, fogu_image_pixels, fogu_image_point, fogu_image_svg, fogu_image_text, fogu_image_width,
    fogu_plot_svg, fogu_plot_tick,
    fogu_webrtc_accept, fogu_webrtc_answer, fogu_webrtc_candidate, fogu_webrtc_candidates, fogu_webrtc_channel, fogu_webrtc_client, fogu_webrtc_close, fogu_webrtc_code, fogu_webrtc_data, fogu_webrtc_end, fogu_webrtc_is_open, fogu_webrtc_next, fogu_webrtc_offer, fogu_webrtc_open, fogu_webrtc_problem, fogu_webrtc_ready, fogu_webrtc_send, fogu_webrtc_state, fogu_webrtc_take, fogu_webrtc_text, fogu_webrtc_wait, fogu_webrtc_why,
    fogu_zip_data, fogu_zip_file, fogu_zip_gunzip, fogu_zip_gzip, fogu_zip_list, fogu_zip_name, fogu_zip_put, fogu_zip_read, fogu_zip_tar, fogu_zip_untar, fogu_zip_unzip, fogu_zip_write,
    fogu_shell_code, fogu_shell_env, fogu_shell_quote, fogu_shell_run, fogu_shell_text, fogu_shell_which,
    fogu_ssh_code, fogu_ssh_ended, fogu_ssh_log, fogu_ssh_problem, fogu_ssh_start, fogu_ssh_stop, fogu_ssh_word,
    fogu_embedded_count, fogu_embedded_data, fogu_embedded_extract, fogu_embedded_find, fogu_embedded_from, fogu_embedded_is_text, fogu_embedded_name, fogu_embedded_out, fogu_embedded_problem, fogu_embedded_size,
    fogu_html_check, fogu_html_children, fogu_html_element, fogu_html_escape, fogu_html_found, fogu_html_out, fogu_html_parent, fogu_html_part, fogu_html_problem, fogu_html_render,
    fogu_html_sanitize, fogu_html_select, fogu_html_unescape,
    fogu_markdown_front, fogu_markdown_headings, fogu_markdown_html, fogu_markdown_nodes, fogu_markdown_part, fogu_markdown_slug, fogu_markdown_text, fogu_markdown_toc,
    fogu_xml_out, fogu_xml_out_line, fogu_xml_out_name, fogu_xml_out_raw, fogu_xml_out_start, fogu_xml_out_text, fogu_xml_read,
    // fogu:regex
    fogu_regex_compile, fogu_regex_escape, fogu_regex_find, fogu_regex_item, fogu_regex_name, fogu_regex_named, fogu_regex_part,
    fogu_regex_position, fogu_regex_problem, fogu_regex_replace, fogu_regex_split, fogu_regex_test,
    // fogu:csv
    fogu_csv_add, fogu_csv_cell, fogu_csv_forget, fogu_csv_line, fogu_csv_out, fogu_csv_parse, fogu_csv_problem, fogu_csv_size, fogu_csv_start,
    // fogu:log
    fogu_log_field, fogu_log_format, fogu_log_level, fogu_log_output, fogu_log_problem, fogu_log_set_level, fogu_log_time,
    fogu_log_write,
    fogu_json_any_problem, fogu_json_parse, fogu_json_text,
    // fogu:net
    fogu_net_accept, fogu_net_address, fogu_net_bind, fogu_net_close, fogu_net_connect, fogu_net_finish, fogu_net_is_open,
    fogu_net_listen, fogu_net_next_line, fogu_net_problem, fogu_net_code, fogu_net_read, fogu_net_read_all, fogu_net_read_bytes,
    fogu_net_read_line, fogu_net_receive, fogu_net_resolve, fogu_net_send, fogu_net_sender, fogu_net_set_timeout,
    fogu_net_read_some, fogu_net_data, fogu_net_text, fogu_net_udp_connect, fogu_net_write,
    // fogu:http
    // fogu:websocket and fogu:protobuf
    fogu_ws_start, fogu_ws_send, fogu_ws_close, fogu_ws_next, fogu_ws_text, fogu_ws_data, fogu_ws_code, fogu_ws_accept, fogu_ws_ask,
    fogu_pb_text, fogu_pb_schema, fogu_pb_names, fogu_pb_encode, fogu_pb_data, fogu_pb_decode, fogu_pb_method,
    fogu_grpc_start, fogu_grpc_until, fogu_grpc_open, fogu_grpc_send, fogu_grpc_finish, fogu_grpc_leave, fogu_grpc_next, fogu_grpc_text,
    fogu_grpc_data, fogu_grpc_code, fogu_grpc_accept, fogu_grpc_answer, fogu_grpc_end,
    fogu_http_events_start, fogu_http_events_send, fogu_http_events_open, fogu_http_events_end,
    fogu_http_switch, fogu_http_h2_answer, fogu_http_h2_ask, fogu_http_h2_end, fogu_http_h2_is_quiet, fogu_http_h2_next, fogu_http_h2_start,
    fogu_http_busy, fogu_http_seal, fogu_http_verifies, fogu_http_logged, fogu_http_close, fogu_http_is_closed, fogu_http_server, fogu_http_encode, fogu_http_form, fogu_http_header, fogu_http_is_quiet, fogu_http_item, fogu_http_item_count, fogu_http_join, fogu_http_persistent,
    fogu_http_problem, fogu_http_read, fogu_http_body, fogu_http_send, fogu_http_start, fogu_http_status, fogu_http_target, fogu_http_url,
    // fogu:tls
    fogu_tls_accept, fogu_tls_close, fogu_tls_connect, fogu_tls_describe, fogu_tls_failed, fogu_tls_item, fogu_tls_item_count, fogu_tls_number,
    fogu_tls_peer, fogu_tls_problem, fogu_tls_self_signed, fogu_tls_server, fogu_tls_upgrade, fogu_tls_warm,
    // fogu:signal
    fogu_signal_name, fogu_signal_next, fogu_signal_watch,
    // fogu:sync
    fogu_sync_add, fogu_sync_change, fogu_sync_count, fogu_sync_fail, fogu_sync_give, fogu_sync_size, fogu_sync_start, fogu_sync_take, fogu_sync_wait,
    fogu_sync_worker_begin, fogu_sync_worker_close, fogu_sync_worker_waiting,
    // the methods of text
    fogu_text_out, fogu_text_case, fogu_text_trim, fogu_text_split, fogu_text_walk, fogu_text_next, fogu_text_this, fogu_text_lines,
    fogu_text_chars, fogu_text_find, fogu_text_find_last, fogu_text_starts, fogu_text_ends, fogu_text_replace,
    fogu_text_repeat, fogu_text_slice, fogu_text_pad, fogu_text_begin, fogu_text_add,
    fogu_text_parse_int, fogu_text_parse_float, fogu_text_failed,
    // fogu:time
    fogu_time_days, fogu_time_format, fogu_time_local_offset, fogu_time_monotonic, fogu_time_now, fogu_time_parse, fogu_time_parse_format, fogu_time_parsed_ms, fogu_time_parsed_offset, fogu_time_part, fogu_time_week,
    // fogu:toml
    fogu_toml_integer, fogu_toml_key, fogu_toml_next, fogu_toml_number, fogu_toml_out, fogu_toml_out_header, fogu_toml_out_key,
    fogu_toml_out_raw, fogu_toml_out_start, fogu_toml_out_text, fogu_toml_problem, fogu_toml_start, fogu_toml_token,
);

/// Runs `f`, a program in this process: these are the arguments that `fogu:io` gives it.
pub fn with_program_args<R>(args: &[String], f: impl FnOnce() -> R) -> R {
    fogu_std::system::io::set_program_args(Some(as_given(args)));
    let result = f();
    fogu_std::system::io::set_program_args(None);
    result
}

#[cfg(test)]
mod tests {
    /// `fogu run` finds the native functions of the standard modules here: one that is missing is a null
    /// address in the JIT, and the program crashes when it calls it.
    #[test]
    fn every_native_function_of_the_modules_has_an_address() {
        let known: std::collections::HashSet<_> = super::symbols().into_iter().map(|(name, _)| name).collect();
        let mut missing = Vec::new();
        for module in crate::frontend::stdlib::MODULES {
            for line in module.source.lines() {
                let Some(rest) = line.trim_start().strip_prefix("extern fn ") else { continue };
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                // the compiler makes this one: it is where the files are
                let made = name == "fogu_embedded_archive";
                if name.starts_with("fogu_") && !made && !known.contains(name.as_str()) {
                    missing.push(format!("{} in {}", name, module.name));
                }
            }
        }
        assert!(missing.is_empty(), "not in symbols! of src/frontend/runtime.rs: {missing:?}");
    }
}

/// The arguments of a program, which are the last ones of this process, with their bytes: they may not be UTF-8.
pub fn as_given(args: &[String]) -> Vec<std::ffi::OsString> {
    let all: Vec<_> = std::env::args_os().collect();
    let last = &all[all.len().saturating_sub(args.len())..];
    let same = last.len() == args.len() && last.iter().zip(args).all(|(a, b)| a.to_string_lossy() == *b);
    if same { last.to_vec() } else { args.iter().map(Into::into).collect() }
}
