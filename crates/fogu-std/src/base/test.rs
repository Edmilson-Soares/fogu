//! `fogu:test`.

use crate::runtime::output::die;
use crate::runtime::text::{bytes, Str};

#[no_mangle]
pub unsafe extern "C" fn fogu_test_fail(message: Str) {
    die(bytes(message))
}
