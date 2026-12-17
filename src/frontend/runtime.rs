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
    fogu_print_space, fogu_print_newline, fogu_str_concat, fogu_str_cmp, fogu_str_len,
    fogu_int_to_str, fogu_float_to_str, fogu_bool_to_str, fogu_str_to_int, fogu_str_to_float,
    fogu_float_to_int, fogu_ipow, fogu_fpow, fogu_fmod, fogu_print_uint, fogu_print_char, fogu_char_to_str,
    fogu_int_to_char, fogu_uint_to_str, fogu_str_to_uint, fogu_float_to_uint, fogu_upow,
    fogu_str_copy, fogu_str_none, fogu_str_drop, fogu_mem_report,
    fogu_opt_copy, fogu_str_maybe_copy, fogu_spawn, fogu_spawn_free, fogu_count, fogu_tasks_end, fogu_chan_new, fogu_chan_retain, fogu_chan_release, fogu_chan_drain,
    fogu_chan_free, fogu_chan_send, fogu_chan_receive, fogu_chan_close, fogu_chan_len, fogu_select_new,
    fogu_select_receive, fogu_select_send, fogu_select_timeout, fogu_select_wait, fogu_select_received, fogu_select_free,
    fogu_chan_send_s, fogu_chan_receive_s, fogu_chan_drain_s, fogu_select_send_s, fogu_select_received_s, fogu_err_set, fogu_err_take, fogu_error_message, fogu_error_text, fogu_print_error, fogu_die_error,
    fogu_cell_new, fogu_cell_drop, fogu_str_from_ptr,
    fogu_struct_new, fogu_struct_drop,
    fogu_list_new, fogu_list_grow, fogu_list_at, fogu_list_pop, fogu_list_len, fogu_list_free,
    fogu_map_new, fogu_map_find, fogu_map_at, fogu_map_put, fogu_map_remove, fogu_map_len,
    fogu_map_key_addr, fogu_map_value_addr, fogu_map_free,
    fogu_bytes_zeros, fogu_bytes_from_text, fogu_bytes_from_list, fogu_bytes_copy, fogu_bytes_free, fogu_bytes_len, fogu_bytes_get,
    fogu_bytes_set, fogu_bytes_push, fogu_bytes_append, fogu_bytes_clear, fogu_bytes_fill, fogu_bytes_equal, fogu_bytes_slice,
    fogu_bytes_find, fogu_bytes_starts, fogu_bytes_ends, fogu_print_bytes, fogu_bytes_decode, fogu_bytes_problem, fogu_bytes_text,
    fogu_bytes_read, fogu_bytes_write, fogu_bytes_read_float, fogu_bytes_write_float,
    // fogu:test
    fogu_test_fail,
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
    fogu_io_command_timeout, fogu_io_command_start, fogu_io_child_done, fogu_io_child_result, fogu_io_child_timed_out, fogu_io_child_pid,
    fogu_io_child_kill, fogu_io_environment, fogu_io_unset_env, fogu_io_exec_path, fogu_io_copy,
    fogu_io_cores, fogu_io_cwd, fogu_io_dirname, fogu_io_env, fogu_io_exit, fogu_io_extname, fogu_io_fsync,
    fogu_io_glob, fogu_io_is_absolute, fogu_io_is_inside, fogu_io_item, fogu_io_item_count, fogu_io_kind, fogu_io_list, fogu_io_mkdir, fogu_io_modified,
    fogu_io_move, fogu_io_normalize, fogu_io_os, fogu_io_pid, fogu_io_print, fogu_io_problem, fogu_io_read, fogu_io_stdin_take, fogu_io_is_terminal,
    fogu_io_real, fogu_io_remove, fogu_io_remove_all, fogu_io_set_env, fogu_io_size, fogu_io_split_lines, fogu_io_stem,
    fogu_io_stderr, fogu_io_temp_dir, fogu_io_text, fogu_io_write, fogu_io_write_atomic, fogu_io_read_bytes, fogu_io_data,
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
    // fogu:csv
    fogu_csv_add, fogu_csv_cell, fogu_csv_forget, fogu_csv_line, fogu_csv_out, fogu_csv_parse, fogu_csv_problem, fogu_csv_size, fogu_csv_start,
    // fogu:log
    fogu_log_field, fogu_log_format, fogu_log_level, fogu_log_output, fogu_log_problem, fogu_log_set_level, fogu_log_time,
    fogu_log_write,
    // fogu:net
    fogu_net_accept, fogu_net_address, fogu_net_bind, fogu_net_close, fogu_net_connect, fogu_net_finish, fogu_net_is_open,
    fogu_net_listen, fogu_net_next_line, fogu_net_problem, fogu_net_read, fogu_net_read_all, fogu_net_read_bytes,
    fogu_net_read_line, fogu_net_receive, fogu_net_resolve, fogu_net_send, fogu_net_sender, fogu_net_set_timeout,
    fogu_net_read_some, fogu_net_data, fogu_net_text, fogu_net_udp_connect, fogu_net_write,
    // fogu:http
    fogu_http_busy, fogu_http_close, fogu_http_is_closed, fogu_http_server, fogu_http_encode, fogu_http_form, fogu_http_header, fogu_http_is_quiet, fogu_http_item, fogu_http_item_count, fogu_http_join, fogu_http_persistent,
    fogu_http_problem, fogu_http_read, fogu_http_body, fogu_http_send, fogu_http_start, fogu_http_status, fogu_http_target, fogu_http_url,
    // fogu:signal
    fogu_signal_name, fogu_signal_next, fogu_signal_watch,
    // the methods of text
    fogu_text_out, fogu_text_item, fogu_text_case, fogu_text_trim, fogu_text_split, fogu_text_lines,
    fogu_text_chars, fogu_text_find, fogu_text_find_last, fogu_text_starts, fogu_text_ends, fogu_text_replace,
    fogu_text_repeat, fogu_text_slice, fogu_text_pad, fogu_text_begin, fogu_text_add,
    // fogu:time
    fogu_time_days, fogu_time_format, fogu_time_local_offset, fogu_time_monotonic, fogu_time_now, fogu_time_parse, fogu_time_parse_format, fogu_time_parsed_ms, fogu_time_parsed_offset, fogu_time_part, fogu_time_week,
);

/// Runs `f`, a program in this process: these are the arguments that `fogu:io` gives it.
pub fn with_program_args<R>(args: &[String], f: impl FnOnce() -> R) -> R {
    fogu_std::system::io::set_program_args(Some(args.iter().map(Into::into).collect()));
    let result = f();
    fogu_std::system::io::set_program_args(None);
    result
}
