use super::*;
pub(crate) const LLVM_PREDECLARED_EXTERNS: &[&str] = &["exit", "close", "malloc", "free"];
/// Symbols implemented by the LLVM backend for `stdlib/os/env.loi`.
pub(crate) fn loi_file_io_helpers(sz: &str, lg: &str) -> String {
    let mut s = String::from(include_str!("runtime/file_io_helpers.ll"));
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "icmp ugt i32 %cur_cap, 9223372036854775807",
            "icmp ugt i32 %cur_cap, 2147483647",
        );
    }
    s
}
